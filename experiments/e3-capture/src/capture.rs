//! Capture backends for E3.1: PrintWindow and WGC (Windows Graphics Capture).
//!
//! P1-E3.1 fixes:
//! - PrintWindow: DIB buffer is pre-filled with a sentinel byte pattern so an
//!   unwritten buffer cannot be mistaken for a valid black image; image quality is
//!   verified against the test window's deterministic 12-band color pattern, and
//!   capture size is compared with GetWindowRect. BI_RGB alpha is NOT used as a
//!   transparency signal (alpha_meaningful=false).
//! - WGC: D3D11CreateDevice is called with D3D11_SDK_VERSION = 7 (was 0/1 which caused
//!   E_INVALIDARG), BGRA support and real feature levels; WinRT is initialised with
//!   RoInitialize/RoUninitialize in a paired way; frames are waited for (up to 500 ms)
//!   and read back through an ID3D11Texture2D staging copy + Map so that only a real
//!   captured frame reports success.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;

use crate::test_window::{band_color, BAND_COUNT};

/// Value written into the DIB before PrintWindow so that "nothing was rendered"
/// is detectable (0xA5 is not a color present in the test pattern).
const DIB_SENTINEL: u8 = 0xA5;
const BAND_TOLERANCE: i32 = 10;
/// A band counts as "present" if at least this many sampled pixels match its color.
const BAND_MIN_PIXELS: u64 = 30;

#[derive(Clone, Debug)]
pub struct CaptureResult {
    pub method: &'static str,
    pub api_ok: bool,
    pub success: bool,
    pub capture_ms: f64,
    pub analysis_ms: f64,
    pub width: u32,
    pub height: u32,
    pub window_rect_w: u32,
    pub window_rect_h: u32,
    pub size_matches_rect: bool,
    pub is_black: bool,
    pub is_transparent: bool,
    pub alpha_meaningful: bool,
    pub is_incomplete: bool,
    pub band_present_ratio: f64,
    pub band_sample_match_ratio: f64,
    pub non_black_ratio: f64,
    pub alpha_zero_ratio: f64,
    pub distinct_colors: u32,
    pub error: String,
    pub pixels: Vec<u8>, // BGRA, top-down, width*height*4; empty on failure
}

impl CaptureResult {
    fn failed(method: &'static str, ms: f64, error: &str, rect: (u32, u32)) -> Self {
        Self {
            method,
            api_ok: false,
            success: false,
            capture_ms: ms,
            analysis_ms: 0.0,
            width: 0,
            height: 0,
            window_rect_w: rect.0,
            window_rect_h: rect.1,
            size_matches_rect: false,
            is_black: false,
            is_transparent: false,
            alpha_meaningful: method == "WGC",
            is_incomplete: true,
            band_present_ratio: 0.0,
            band_sample_match_ratio: 0.0,
            non_black_ratio: 0.0,
            alpha_zero_ratio: 0.0,
            distinct_colors: 0,
            error: error.to_string(),
            pixels: Vec::new(),
        }
    }
}

struct Geometry {
    rect_w: u32,
    rect_h: u32,
    client_x: i32,
    client_y: i32,
    client_w: i32,
    client_h: i32,
}

fn geometry(hwnd: HWND) -> Result<Geometry, String> {
    let rc = crate::test_window::get_window_rect(hwnd).ok_or("GetWindowRect failed")?;
    let (cw, ch) = crate::test_window::get_client_rect(hwnd).ok_or("GetClientRect failed")?;
    let (cx, cy) = crate::test_window::client_to_screen(hwnd).ok_or("ClientToScreen failed")?;
    Ok(Geometry {
        rect_w: (rc.right - rc.left).max(0) as u32,
        rect_h: (rc.bottom - rc.top).max(0) as u32,
        client_x: cx - rc.left,
        client_y: cy - rc.top,
        client_w: cw,
        client_h: ch,
    })
}

// ---- Image quality analysis ----

struct Quality {
    is_black: bool,
    is_transparent: bool,
    is_incomplete: bool,
    band_present_ratio: f64,
    band_sample_match_ratio: f64,
    non_black_ratio: f64,
    alpha_zero_ratio: f64,
    distinct_colors: u32,
}

fn analyze_pixels(
    pixels: &[u8],
    w: u32,
    h: u32,
    client_x: i32,
    client_y: i32,
    client_w: i32,
    client_h: i32,
    alpha_meaningful: bool,
) -> Quality {
    let n = (w as usize) * (h as usize);
    let len = pixels.len();
    if n == 0 || len < n * 4 {
        return Quality {
            is_black: true,
            is_transparent: false,
            is_incomplete: true,
            band_present_ratio: 0.0,
            band_sample_match_ratio: 0.0,
            non_black_ratio: 0.0,
            alpha_zero_ratio: 0.0,
            distinct_colors: 0,
        };
    }

    // Precompute expected band colors.
    let mut expected: Vec<(i32, i32, i32)> = Vec::with_capacity(BAND_COUNT as usize);
    for i in 0..BAND_COUNT {
        let (r, g, b) = band_color(i);
        expected.push((r as i32, g as i32, b as i32));
    }

    let mut non_black: u64 = 0;
    let mut alpha_zero: u64 = 0;
    // Quantized color buckets (4 bits per channel = 4096 buckets) for distinct_colors.
    let mut buckets = vec![false; 4096];
    let mut distinct: u32 = 0;

    let mut band_counts = vec![0u64; BAND_COUNT as usize];

    for y in 0..h as usize {
        let row = y * (w as usize) * 4;
        // Stride the band-color scan to 1/9 of pixels (every 3rd row & column); the
        // non-black / alpha scan still covers every pixel.
        let band_row = y % 3 == 0;
        for x in 0..w as usize {
            let p = row + x * 4;
            let b = pixels[p] as i32;
            let g = pixels[p + 1] as i32;
            let r = pixels[p + 2] as i32;
            let a = pixels[p + 3];
            if (r | g | b) != 0 {
                non_black += 1;
            }
            if a == 0 {
                alpha_zero += 1;
            }
            if x % 7 == 0 && y % 7 == 0 {
                let idx = (((r as u32 >> 4) << 8) | ((g as u32 >> 4) << 4) | (b as u32 >> 4)) as usize;
                if !buckets[idx] {
                    buckets[idx] = true;
                    distinct += 1;
                }
            }
            if band_row && x % 3 == 0 {
                for (i, &(er, eg, eb)) in expected.iter().enumerate() {
                    if (r - er).abs() <= BAND_TOLERANCE
                        && (g - eg).abs() <= BAND_TOLERANCE
                        && (b - eb).abs() <= BAND_TOLERANCE
                    {
                        band_counts[i] += 1;
                        break;
                    }
                }
            }
        }
    }

    let non_black_ratio = non_black as f64 / n as f64;
    let alpha_zero_ratio = alpha_zero as f64 / n as f64;

    // 1) Offset-based precision sampling: 3x3 samples per band inside the client area.
    let mut sampled_total: u64 = 0;
    let mut sampled_match: u64 = 0;
    if client_w > 0 && client_h > 0 {
        for i in 0..BAND_COUNT {
            let y0 = client_y + i * client_h / BAND_COUNT;
            let y1 = client_y + (i + 1) * client_h / BAND_COUNT;
            let (er, eg, eb) = expected[i as usize];
            for &fy in &[1, 2, 3] {
                let y = y0 + (y1 - y0) * fy / 4;
                for &fx in &[1, 4, 7] {
                    let x = client_x + client_w * fx / 8;
                    sampled_total += 1;
                    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                        continue;
                    }
                    let p = (y as usize * w as usize + x as usize) * 4;
                    let b = pixels[p] as i32;
                    let g = pixels[p + 1] as i32;
                    let r = pixels[p + 2] as i32;
                    if (r - er).abs() <= BAND_TOLERANCE
                        && (g - eg).abs() <= BAND_TOLERANCE
                        && (b - eb).abs() <= BAND_TOLERANCE
                    {
                        sampled_match += 1;
                    }
                }
            }
        }
    }
    let band_sample_match_ratio = if sampled_total > 0 {
        sampled_match as f64 / sampled_total as f64
    } else {
        0.0
    };

    // 2) Offset-independent presence check: how many of the 12 known band colors
    //    appear with at least BAND_MIN_PIXELS sampled pixels somewhere in the image.
    let present = band_counts.iter().filter(|&&c| c >= BAND_MIN_PIXELS).count();
    let band_present_ratio = present as f64 / BAND_COUNT as f64;

    let is_black = non_black_ratio < 0.005;
    let is_transparent = if alpha_meaningful {
        alpha_zero_ratio > 0.5
    } else {
        false
    };
    // Content is considered complete only when all 12 bands are found.
    let is_incomplete = band_present_ratio < 1.0;

    Quality {
        is_black,
        is_transparent,
        is_incomplete,
        band_present_ratio,
        band_sample_match_ratio,
        non_black_ratio,
        alpha_zero_ratio,
        distinct_colors: distinct,
    }
}

fn finish_result(
    method: &'static str,
    capture_ms: f64,
    geometry: &Geometry,
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    api_ok: bool,
    api_error: String,
) -> CaptureResult {
    let ta = Instant::now();
    let alpha_meaningful = method == "WGC";
    let q = analyze_pixels(
        &pixels,
        w,
        h,
        geometry.client_x,
        geometry.client_y,
        geometry.client_w,
        geometry.client_h,
        alpha_meaningful,
    );
    let analysis_ms = ta.elapsed().as_secs_f64() * 1000.0;
    let size_matches_rect = w == geometry.rect_w && h == geometry.rect_h;
    let success = api_ok && !q.is_black && !q.is_incomplete;
    let mut error = api_error;
    if api_ok {
        if q.is_black {
            error = "image is black".into();
        } else if q.is_incomplete {
            error = format!(
                "incomplete: only {:.0}% of expected color bands present",
                q.band_present_ratio * 100.0
            );
        }
    }
    CaptureResult {
        method,
        api_ok,
        success,
        capture_ms,
        analysis_ms,
        width: w,
        height: h,
        window_rect_w: geometry.rect_w,
        window_rect_h: geometry.rect_h,
        size_matches_rect,
        is_black: q.is_black,
        is_transparent: q.is_transparent,
        alpha_meaningful,
        is_incomplete: q.is_incomplete,
        band_present_ratio: q.band_present_ratio,
        band_sample_match_ratio: q.band_sample_match_ratio,
        non_black_ratio: q.non_black_ratio,
        alpha_zero_ratio: q.alpha_zero_ratio,
        distinct_colors: q.distinct_colors,
        error,
        pixels,
    }
}

// ---- PrintWindow ----

pub fn print_window_capture(hwnd: HWND) -> CaptureResult {
    let t0 = Instant::now();
    let geo = match geometry(hwnd) {
        Ok(g) => g,
        Err(e) => return CaptureResult::failed("PrintWindow", t0.elapsed().as_secs_f64() * 1000.0, &e, (0, 0)),
    };
    if geo.rect_w == 0 || geo.rect_h == 0 {
        return CaptureResult::failed(
            "PrintWindow",
            t0.elapsed().as_secs_f64() * 1000.0,
            "zero-size window rect",
            (geo.rect_w, geo.rect_h),
        );
    }

    match unsafe { do_print_window(hwnd, geo.rect_w as i32, geo.rect_h as i32) } {
        Ok((w, h, pixels, pw_ok)) => {
            let err = if pw_ok {
                String::new()
            } else {
                "PrintWindow returned FALSE".to_string()
            };
            let capture_ms = t0.elapsed().as_secs_f64() * 1000.0;
            finish_result("PrintWindow", capture_ms, &geo, w, h, pixels, pw_ok, err)
        }
        Err(e) => CaptureResult::failed(
            "PrintWindow",
            t0.elapsed().as_secs_f64() * 1000.0,
            &e,
            (geo.rect_w, geo.rect_h),
        ),
    }
}

unsafe fn do_print_window(
    hwnd: HWND,
    w: i32,
    h: i32,
) -> Result<(u32, u32, Vec<u8>, bool), String> {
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

    let byte_len = (w as usize) * (h as usize) * 4;
    // Deterministic sentinel fill: if PrintWindow does not render into the DIB the
    // buffer stays 0xA5 and the band verification below will flag it as incomplete.
    std::ptr::write_bytes(bits as *mut u8, DIB_SENTINEL, byte_len);

    let old = SelectObject(mem_dc, hbmp as _);
    let pw_ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT as _);
    GdiFlush();
    let ok = pw_ok != 0;

    let pixels = std::slice::from_raw_parts(bits as *const u8, byte_len).to_vec();

    SelectObject(mem_dc, old);
    DeleteObject(hbmp as _);
    DeleteDC(mem_dc);
    ReleaseDC(std::ptr::null_mut(), screen_dc);

    Ok((w as u32, h as u32, pixels, ok))
}

// ---- WGC (Windows Graphics Capture) ----

pub fn wgc_capture(hwnd: HWND) -> CaptureResult {
    let t0 = Instant::now();
    let geo = match geometry(hwnd) {
        Ok(g) => g,
        Err(e) => {
            return CaptureResult::failed("WGC", t0.elapsed().as_secs_f64() * 1000.0, &e, (0, 0));
        }
    };
    match unsafe { do_wgc_capture(hwnd) } {
        Ok((w, h, pixels)) => {
            let capture_ms = t0.elapsed().as_secs_f64() * 1000.0;
            finish_result("WGC", capture_ms, &geo, w, h, pixels, true, String::new())
        }
        Err(e) => CaptureResult::failed(
            "WGC",
            t0.elapsed().as_secs_f64() * 1000.0,
            &e,
            (geo.rect_w, geo.rect_h),
        ),
    }
}

/// D3D11_SDK_VERSION constant (d3d11.h). Passing 0/1 caused E_INVALIDARG.
const D3D11_SDK_VERSION: u32 = 7;

unsafe fn do_wgc_capture(hwnd: HWND) -> Result<(u32, u32, Vec<u8>), String> {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    // WinRT init / uninit must be paired. RPC_E_CHANGED_MODE (0x80010106) means the
    // thread is already initialised in another apartment; in that case it is valid to
    // proceed (COM/WinRT objects can still be created) but we must NOT call RoUninitialize.
    let ro = RoInitialize(RO_INIT_MULTITHREADED);
    let mut should_uninit = false;
    match &ro {
        Ok(()) => should_uninit = true,
        Err(e) if (e.code().0 as u32) == 0x8001_0106 => {}
        Err(e) => return Err(format!("RoInitialize failed: {e}")),
    }

    let r = do_wgc_capture_inner(hwnd);

    if should_uninit {
        RoUninitialize();
    }
    r
}

unsafe fn do_wgc_capture_inner(hwnd: HWND) -> Result<(u32, u32, Vec<u8>), String> {
    use windows::core::{IInspectable, Interface};
    use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Graphics::SizeInt32;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11_MAPPED_SUBRESOURCE, ID3D11Device,
        ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

    // 1. GraphicsCaptureItem for the window.
    let interop: IGraphicsCaptureItemInterop =
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("factory(GraphicsCaptureItem): {e}"))?;
    let item: GraphicsCaptureItem = interop
        .CreateForWindow(windows::Win32::Foundation::HWND(hwnd))
        .map_err(|e| format!("CreateForWindow: {e}"))?;

    // 2. D3D11 device with the correct SDK version (7), BGRA support and real
    //    feature levels. pAdapter = NULL (default adapter).
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let levels = [
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    D3D11CreateDevice(
        None::<&IDXGIAdapter>,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE(std::ptr::null_mut()),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )
    .map_err(|e| format!("D3D11CreateDevice(sdk=7): {e}"))?;
    let device = device.ok_or("D3D11CreateDevice returned null device")?;
    let context = match context {
        Some(c) => c,
        None => device
            .GetImmediateContext()
            .map_err(|e| format!("GetImmediateContext: {e}"))?,
    };

    // 3. Wrap the D3D11 device as a WinRT IDirect3DDevice.
    let dxgi_device: IDXGIDevice = device
        .cast()
        .map_err(|e| format!("cast IDXGIDevice: {e}"))?;
    let inspectable: IInspectable = CreateDirect3D11DeviceFromDXGIDevice(Some(&dxgi_device))
        .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
    let winrt_device: IDirect3DDevice = inspectable
        .cast()
        .map_err(|e| format!("cast IDirect3DDevice: {e}"))?;

    // 4. Frame pool + session.
    let item_size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
    if item_size.Width <= 0 || item_size.Height <= 0 {
        return Err(format!(
            "item size is zero ({}x{})",
            item_size.Width, item_size.Height
        ));
    }
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        SizeInt32 {
            Width: item_size.Width,
            Height: item_size.Height,
        },
    )
    .map_err(|e| format!("FramePool::CreateFreeThreaded: {e}"))?;

    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("CreateCaptureSession: {e}"))?;
    // Best effort: disable cursor capture and capture border (Win11); failures are
    // non-fatal because these properties are optional.
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);

    session
        .StartCapture()
        .map_err(|e| format!("StartCapture: {e}"))?;

    // 5. Wait for a real frame (up to 500 ms). TryGetNextFrame may initially return
    //    no frame or a zero-sized frame; only a frame with non-zero content counts.
    let deadline = Instant::now() + Duration::from_millis(500);
    let frame = loop {
        match pool.TryGetNextFrame() {
            Ok(f) => {
                let sz = f.ContentSize().map_err(|e| format!("ContentSize: {e}"))?;
                if sz.Width > 0 && sz.Height > 0 {
                    break Some(f);
                }
                let _ = f.Close();
            }
            Err(_) => {}
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let frame = match frame {
        Some(f) => f,
        None => {
            let _ = session.Close();
            let _ = pool.Close();
            return Err("no frame available within 500ms".into());
        }
    };

    let readback = (|| -> Result<(u32, u32, Vec<u8>), String> {
        let frame_size = frame.ContentSize().map_err(|e| format!("ContentSize: {e}"))?;
        let fw = frame_size.Width as u32;
        let fh = frame_size.Height as u32;

        // Surface -> ID3D11Texture2D via IDirect3DDxgiInterfaceAccess.
        let surface = frame.Surface().map_err(|e| format!("frame.Surface: {e}"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|e| format!("cast IDirect3DDxgiInterfaceAccess: {e}"))?;
        let texture: ID3D11Texture2D = access
            .GetInterface()
            .map_err(|e| format!("GetInterface(ID3D11Texture2D): {e}"))?;

        // Staging texture for CPU readback.
        let desc = D3D11_TEXTURE2D_DESC {
            Width: fw,
            Height: fh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .map_err(|e| format!("CreateTexture2D(staging): {e}"))?;
        let staging = staging.ok_or("CreateTexture2D returned null")?;

        let staging_res: ID3D11Resource = staging
            .cast()
            .map_err(|e| format!("cast staging ID3D11Resource: {e}"))?;
        let texture_res: ID3D11Resource = texture
            .cast()
            .map_err(|e| format!("cast texture ID3D11Resource: {e}"))?;
        context.CopyResource(&staging_res, &texture_res);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(
                &staging_res,
                0,
                D3D11_MAP_READ,
                0,
                Some(&mut mapped as *mut D3D11_MAPPED_SUBRESOURCE),
            )
            .map_err(|e| format!("Map(staging): {e}"))?;

        let row_pitch = mapped.RowPitch as usize;
        let row_bytes = fw as usize * 4;
        let mut pixels = vec![0u8; row_bytes * fh as usize];
        let src = mapped.pData as *const u8;
        for y in 0..fh as usize {
            std::ptr::copy_nonoverlapping(
                src.add(y * row_pitch),
                pixels.as_mut_ptr().add(y * row_bytes),
                row_bytes,
            );
        }
        context.Unmap(&staging_res, 0);
        Ok((fw, fh, pixels))
    })();

    let _ = frame.Close();
    let _ = session.Close();
    let _ = pool.Close();

    readback
}

// ---- BMP save (for independent inspection) ----

pub fn save_bmp(path: &std::path::Path, result: &CaptureResult) -> std::io::Result<()> {
    use std::io::Write;

    let w = result.width as usize;
    let h = result.height as usize;
    if w == 0 || h == 0 || result.pixels.is_empty() {
        return Ok(());
    }

    let header_size = 14 + 40;
    let stride = w * 4;
    let pixel_size = stride * h;
    let file_size = (header_size + pixel_size) as u32;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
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
    let actual = result.pixels.len().min(pixel_size);
    f.write_all(&result.pixels[..actual])?;
    Ok(())
}
