//! Window capture helpers (P1: PrintWindow(PW_RENDERFULLCONTENT), DIB copy, BMP dump).
#![allow(dead_code)]

use lumen_protocol::{RectI32, MAX_SNAPSHOT_PIXELS};
use std::fs::File;
use std::io::Write;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
    pub rect: RectI32,
    pub raw_rect: RectI32,
    pub alpha_forced_opaque: bool,
    pub capture_ms: f64,
    pub success: bool,
}

fn create_dib(
    hdc: HDC,
    w: i32,
    h: i32,
) -> Result<
    (
        windows_sys::Win32::Graphics::Gdi::HBITMAP,
        *mut core::ffi::c_void,
    ),
    String,
> {
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize =
        std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // Safety: `hdc` must be a valid DC handle; `bmi` is fully initialized before
    // the call and `bits` is null-checked afterwards.
    let hbmp = unsafe {
        CreateDIBSection(
            hdc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if hbmp.is_null() || bits.is_null() {
        return Err(format!(
            "CreateDIBSection({}x{}) failed: {}",
            w,
            h,
            std::io::Error::last_os_error()
        ));
    }
    Ok((hbmp, bits))
}

/// Captures a window using PrintWindow(PW_RENDERFULLCONTENT) into a snapshot aligned to
/// the DWM extended-frame rect (same behavioral model as the MIT reference mod).
pub fn capture_window(
    hwnd: HWND,
    ext_rect: RectI32,
    raw_rect: RectI32,
) -> Result<Snapshot, String> {
    let t0 = std::time::Instant::now();
    let w = ext_rect.width();
    let h = ext_rect.height();
    let raw_w = raw_rect.width();
    let raw_h = raw_rect.height();
    if w <= 0 || h <= 0 || raw_w <= 0 || raw_h <= 0 {
        return Err(format!("invalid rects ext={ext_rect:?} raw={raw_rect:?}"));
    }
    let pixels = (w as i64) * (h as i64);
    if pixels > MAX_SNAPSHOT_PIXELS as i64
        || (raw_w as i64) * (raw_h as i64) > MAX_SNAPSHOT_PIXELS as i64
    {
        return Err(format!("snapshot too large: {w}x{h} raw {raw_w}x{raw_h}"));
    }

    // Safety: `hwnd` is validated by the caller; all DC/bitmap handles are
    // null-checked and released on every exit path below.
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return Err("GetDC(NULL) failed".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let (hbmp, bits) = match create_dib(screen_dc, raw_w, raw_h) {
            Ok(v) => v,
            Err(e) => {
                DeleteDC(mem_dc);
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(e);
            }
        };
        let old = SelectObject(mem_dc, hbmp as _);
        let pw_ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT as _);
        GdiFlush();
        let ok = pw_ok != 0;
        let raw_src =
            std::slice::from_raw_parts(bits as *const u8, (raw_w as usize) * (raw_h as usize) * 4);
        // Copy rawW x rawH into ext-rect snapshot, preserving premultiplied alpha as in reference.
        let offset_x = ext_rect.left - raw_rect.left;
        let offset_y = ext_rect.top - raw_rect.top;
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut in_bounds = 0u32;
        let mut zero_alpha = 0u32;
        for y in 0..h {
            let sy = y + offset_y;
            if sy < 0 || sy >= raw_h {
                continue;
            }
            for x in 0..w {
                let sx = x + offset_x;
                if sx < 0 || sx >= raw_w {
                    continue;
                }
                let si = ((sy as usize) * (raw_w as usize) + sx as usize) * 4;
                let di = ((y as usize) * (w as usize) + x as usize) * 4;
                let p = u32::from_le_bytes([
                    raw_src[si],
                    raw_src[si + 1],
                    raw_src[si + 2],
                    raw_src[si + 3],
                ]);
                let a = (p >> 24) & 0xff;
                in_bounds += 1;
                if a == 0 {
                    zero_alpha += 1;
                    // keep zero (transparent) for now; fallback below may force opaque.
                } else {
                    out[di..di + 4].copy_from_slice(&p.to_le_bytes());
                }
            }
        }
        let mut forced = false;
        if in_bounds > 0 && zero_alpha * 2 > in_bounds {
            forced = true;
            for y in 0..h {
                let sy = y + offset_y;
                if sy < 0 || sy >= raw_h {
                    continue;
                }
                for x in 0..w {
                    let sx = x + offset_x;
                    if sx < 0 || sx >= raw_w {
                        continue;
                    }
                    let si = ((sy as usize) * (raw_w as usize) + sx as usize) * 4;
                    let di = ((y as usize) * (w as usize) + x as usize) * 4;
                    let p = u32::from_le_bytes([
                        raw_src[si],
                        raw_src[si + 1],
                        raw_src[si + 2],
                        raw_src[si + 3],
                    ]);
                    if ((p >> 24) & 0xff) == 0 {
                        let opaque = 0xFF00_0000u32 | (p & 0x00FF_FFFF);
                        out[di..di + 4].copy_from_slice(&opaque.to_le_bytes());
                    }
                }
            }
        }
        SelectObject(mem_dc, old);
        DeleteObject(hbmp as _);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);

        Ok(Snapshot {
            width: w as u32,
            height: h as u32,
            stride: (w as u32) * 4,
            pixels: out,
            rect: ext_rect,
            raw_rect,
            alpha_forced_opaque: forced,
            capture_ms: t0.elapsed().as_secs_f64() * 1000.0,
            success: ok,
        })
    }
}

/// Captures whatever a PrintWindow call produces for a window, deriving rects from Win32/DWM.
pub fn capture_window_auto(hwnd: HWND) -> Result<Snapshot, String> {
    let raw =
        crate::win::get_window_rect(hwnd).ok_or_else(|| "GetWindowRect failed".to_string())?;
    let ext = crate::win::get_extended_frame_rect(hwnd).unwrap_or(raw);
    capture_window(hwnd, ext, raw)
}

pub fn save_bmp(snap: &Snapshot, path: &str) -> std::io::Result<()> {
    let header_size = 14 + 40;
    let pixel_size = (snap.stride as usize) * (snap.height as usize);
    let file_size = header_size + pixel_size;
    let mut f = File::create(path)?;
    // BITMAPFILEHEADER (14 bytes)
    f.write_all(b"BM")?;
    f.write_all(&(file_size as u32).to_le_bytes())?;
    f.write_all(&[0u8; 4])?;
    f.write_all(&(header_size as u32).to_le_bytes())?;
    // BITMAPINFOHEADER (40 bytes); negative height = top-down
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(snap.width as i32).to_le_bytes())?;
    f.write_all(&(-(snap.height as i32)).to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?; // BI_RGB
    f.write_all(&(pixel_size as u32).to_le_bytes())?;
    f.write_all(&[0u8; 16])?;
    f.write_all(&snap.pixels)?;
    Ok(())
}
