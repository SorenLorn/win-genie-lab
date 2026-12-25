//! Capture backends for E3: PrintWindow and WGC.
//! Each backend produces a CaptureResult with timing and quality metrics.

use std::time::Instant;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;

// ---- Result types ----

#[derive(Clone, Debug)]
pub struct CaptureResult {
    pub success: bool,
    pub capture_ms: f64,
    pub width: u32,
    pub height: u32,
    pub is_black: bool,
    pub is_transparent: bool,
    pub is_incomplete: bool,
    pub error: String,
    pub pixel_count: u32,
}

impl CaptureResult {
    pub fn failed(ms: f64, error: &str) -> Self {
        Self {
            success: false,
            capture_ms: ms,
            width: 0,
            height: 0,
            is_black: false,
            is_transparent: false,
            is_incomplete: false,
            error: error.to_string(),
            pixel_count: 0,
        }
    }
}

// ---- PrintWindow ----

pub fn print_window_capture(hwnd: HWND) -> CaptureResult {
    let t0 = Instant::now();
    let result = unsafe { do_print_window(hwnd) };
    let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
    match result {
        Ok((w, h, pixels, ok)) => {
            let is_black = check_all_zero(&pixels);
            let is_transparent = check_all_alpha_zero(&pixels);
            let pixel_count = (w * h) as u32;
            CaptureResult {
                success: ok,
                capture_ms: elapsed,
                width: w,
                height: h,
                is_black,
                is_transparent,
                is_incomplete: !ok,
                error: if ok { String::new() } else { "PrintWindow returned false".into() },
                pixel_count,
            }
        }
        Err(e) => CaptureResult::failed(elapsed, &e),
    }
}

unsafe fn do_print_window(
    hwnd: HWND,
) -> Result<(u32, u32, Vec<u8>, bool), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let mut win_rc = windows_sys::Win32::Foundation::RECT {
        left: 0, top: 0, right: 0, bottom: 0,
    };
    if GetWindowRect(hwnd, &mut win_rc) == 0 {
        return Err("GetWindowRect failed".into());
    }
    let w = win_rc.right - win_rc.left;
    let h = win_rc.bottom - win_rc.top;
    if w <= 0 || h <= 0 {
        return Err("zero-size window rect".into());
    }

    let screen_dc = GetDC(std::ptr::null_mut());
    if screen_dc.is_null() {
        return Err("GetDC(NULL) failed".into());
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return Err("CreateCompatibleDC failed".into());
    }

    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(
        screen_dc,
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if hbmp.is_null() || bits.is_null() {
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return Err("CreateDIBSection failed".into());
    }

    let old = SelectObject(mem_dc, hbmp as _);
    let pw_ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT as _);
    GdiFlush();
    let ok = pw_ok != 0;

    let pixel_count = (w as usize) * (h as usize) * 4;
    let pixels = std::slice::from_raw_parts(bits as *const u8, pixel_count).to_vec();

    SelectObject(mem_dc, old);
    DeleteObject(hbmp as _);
    DeleteDC(mem_dc);
    ReleaseDC(std::ptr::null_mut(), screen_dc);

    Ok((w as u32, h as u32, pixels, ok))
}

// ---- WGC ----

pub fn wgc_capture(hwnd: HWND) -> CaptureResult {
    let t0 = Instant::now();
    let result = unsafe { do_wgc_capture(hwnd) };
    let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
    match result {
        Ok((w, h, ok)) => {
            CaptureResult {
                success: ok,
                capture_ms: elapsed,
                width: w,
                height: h,
                is_black: false, // pixel readback not implemented in this iteration
                is_transparent: false,
                is_incomplete: !ok,
                error: if ok { String::new() } else { "WGC frame not available".into() },
                pixel_count: (w * h) as u32,
            }
        }
        Err(e) => CaptureResult::failed(elapsed, &e),
    }
}

/// WGC capture pipeline verification.
/// Creates GraphicsCaptureItem, Direct3D11CaptureFramePool, GraphicsCaptureSession,
/// starts capture, and retrieves a frame. Reports frame dimensions and success.
/// Pixel readback via D3D11 texture Map is not implemented in this iteration.
unsafe fn do_wgc_capture(
    hwnd: HWND,
) -> Result<(u32, u32, bool), String> {
    use windows::core::Interface;
    use windows::Graphics::Capture::{
        Direct3D11CaptureFramePool, GraphicsCaptureItem,
    };
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Graphics::SizeInt32;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Direct3D11::{ID3D11Device, D3D11_CREATE_DEVICE_FLAG};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_FEATURE_LEVEL};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;

    // Initialize COM
    let _ = windows::Win32::System::Com::CoInitializeEx(
        None,
        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
    );

    // 1. Create GraphicsCaptureItem via IGraphicsCaptureItemInterop::CreateForWindow
    let interop: IGraphicsCaptureItemInterop =
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("Factory::new: {e}"))?;

    let item: GraphicsCaptureItem = interop
        .CreateForWindow(windows::Win32::Foundation::HWND(hwnd))
        .map_err(|e| format!("CreateForWindow: {e}"))?;

    // 2. Create D3D11 device via direct FFI to d3d11.dll
    // (windows crate wrapper returns E_INVALIDARG; use raw FFI with correct signature)
    let mut device_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut context_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let feature_level: i32 = 0xb000; // D3D11_FEATURE_LEVEL_11_0

    let hmod = windows_sys::Win32::System::LibraryLoader::LoadLibraryW(wide("d3d11.dll").as_ptr());
    if hmod.is_null() {
        let _ = windows::Win32::System::Com::CoUninitialize();
        return Err("LoadLibraryW(d3d11.dll) failed".into());
    }
    let proc = windows_sys::Win32::System::LibraryLoader::GetProcAddress(hmod, b"D3D11CreateDevice\0".as_ptr());
    if proc.is_none() {
        let _ = windows::Win32::System::Com::CoUninitialize();
        return Err("GetProcAddress(D3D11CreateDevice) failed".into());
    }
    type D3D11CreateDeviceFn = unsafe extern "system" fn(
        *mut core::ffi::c_void,     // pAdapter
        i32,                         // DriverType
        *mut core::ffi::c_void,     // pSoftware
        u32,                         // Flags
        *const i32,                  // pFeatureLevels
        u32,                         // FeatureLevels
        u32,                         // sdkVersion
        *mut *mut core::ffi::c_void, // ppDevice
        *mut core::ffi::c_void,      // pFeatureData
        *mut *mut core::ffi::c_void, // ppImmediateContext
    ) -> i32;
    let func: D3D11CreateDeviceFn = std::mem::transmute(proc.unwrap());

    let feature_level: i32 = 0xb000; // D3D11_FEATURE_LEVEL_11_0
    let hr = func(
        std::ptr::null_mut(),          // pAdapter = NULL (default adapter)
        1,                             // D3D11_DRIVER_TYPE_HARDWARE
        std::ptr::null_mut(),          // pSoftware = NULL
        32,                            // D3D11_CREATE_DEVICE_BGRA_SUPPORT
        &feature_level,                // pFeatureLevels
        1,                             // FeatureLevels = 1
        0,                             // sdkVersion = D3D11_SDK_VERSION
        &mut device_ptr,               // ppDevice
        std::ptr::null_mut(),          // pFeatureData = NULL
        &mut context_ptr,              // ppImmediateContext
    );
    if hr < 0 || device_ptr.is_null() {
        return Err(format!("D3D11CreateDevice (FFI) failed: 0x{:08X}", hr as u32));
    }
    let d3d11_device = ID3D11Device::from_raw(device_ptr);

    // 3. Get IDXGIDevice from ID3D11Device via QueryInterface (native cast)
    let dxgi_device: IDXGIDevice = d3d11_device
        .cast()
        .map_err(|e| format!("cast to IDXGIDevice: {e}"))?;

    // 4. Create WinRT IDirect3DDevice from DXGI device
    let inspectable: windows::core::IInspectable =
        CreateDirect3D11DeviceFromDXGIDevice(Some(&dxgi_device))
            .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
    let winrt_device: IDirect3DDevice = inspectable
        .cast()
        .map_err(|e| format!("cast to IDirect3DDevice: {e}"))?;

    // 5. Get item size
    let item_size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
    let width = item_size.Width as i32;
    let height = item_size.Height as i32;

    // 6. Create frame pool (free-threaded, 2 frames, BGRA8)
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        SizeInt32 { Width: width, Height: height },
    )
    .map_err(|e| format!("FramePool::CreateFreeThreaded: {e}"))?;

    // 7. Create session
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("CreateCaptureSession: {e}"))?;

    // 8. Start capture
    session
        .StartCapture()
        .map_err(|e| format!("StartCapture: {e}"))?;

    // 9. Get a frame
    let frame = pool
        .TryGetNextFrame()
        .map_err(|e| format!("TryGetNextFrame: {e}"))?;

    // 10. Get frame dimensions
    let frame_size = frame.ContentSize().map_err(|e| format!("ContentSize: {e}"))?;
    let frame_width = frame_size.Width as u32;
    let frame_height = frame_size.Height as u32;

    // 11. Cleanup
    let _ = frame.Close();
    let _ = session.Close();
    let _ = pool.Close();
    let _ = windows::Win32::System::Com::CoUninitialize();

    Ok((frame_width, frame_height, frame_width > 0 && frame_height > 0))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---- Image analysis helpers ----

fn check_all_zero(pixels: &[u8]) -> bool {
    if pixels.is_empty() {
        return true;
    }
    pixels.iter().all(|&v| v == 0)
}

fn check_all_alpha_zero(pixels: &[u8]) -> bool {
    if pixels.len() < 4 {
        return false;
    }
    let mut all_zero = true;
    for i in (0..pixels.len()).step_by(4) {
        if pixels[i + 3] != 0 {
            all_zero = false;
            break;
        }
    }
    all_zero
}

// ---- BMP save (for manual inspection) ----

pub fn save_bmp(path: &str, result: &CaptureResult, pixels: &[u8]) -> std::io::Result<()> {
    use std::io::Write;

    let w = result.width as usize;
    let h = result.height as usize;
    if w == 0 || h == 0 {
        return Ok(());
    }

    let header_size = 14 + 40;
    let stride = w * 4;
    let pixel_size = stride * h;
    let file_size = (header_size + pixel_size) as u32;

    let mut f = std::fs::File::create(path)?;
    f.write_all(b"BM")?;
    f.write_all(&file_size.to_le_bytes())?;
    f.write_all(&[0u8; 4])?;
    f.write_all(&(header_size as u32).to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(w as i32).to_le_bytes())?;
    f.write_all(&(-(h as i32)).to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&(pixel_size as u32).to_le_bytes())?;
    f.write_all(&[0u8; 16])?;
    let actual = pixels.len().min(pixel_size);
    f.write_all(&pixels[..actual])?;

    Ok(())
}
