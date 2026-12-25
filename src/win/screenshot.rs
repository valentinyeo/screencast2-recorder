use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{
    COLORREF, GENERIC_WRITE, GlobalFree, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, FillRect,
    GetDC, GetMonitorInfoW, HBITMAP, HBRUSH, HDC, HGDIOBJ, HMONITOR, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow, PAINTSTRUCT,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, HICON, IDC_CROSS, LWA_ALPHA, LoadCursorW, MSG,
    PostQuitMessage, RegisterClassExW, SW_SHOW, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{GUID, Interface, PCWSTR};

const CF_DIB_FORMAT: u32 = 8;
const CF_UNICODETEXT_FORMAT: u32 = 13;

static NEXT_TEMP_PNG: AtomicU64 = AtomicU64::new(0);

pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn capture_rect(left: i32, top: i32, width: u32, height: u32) -> Result<CapturedImage, String> {
    if width == 0 || height == 0 {
        return Err("capture rectangle has zero size".into());
    }
    let surface = DibSurface::new(width, height)?;
    surface.capture_screen_rect(left, top)?;
    Ok(CapturedImage {
        width,
        height,
        bgra: surface.into_bgra(),
    })
}

pub fn capture_fullscreen_at_cursor() -> Result<CapturedImage, String> {
    let point = cursor_point();
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let info = monitor_info(monitor).ok_or_else(|| "monitor under cursor not found".to_string())?;
    let rect = info.rcMonitor;
    capture_rect(
        rect.left,
        rect.top,
        (rect.right - rect.left).max(0) as u32,
        (rect.bottom - rect.top).max(0) as u32,
    )
}

pub fn capture_workarea_at_cursor() -> Result<CapturedImage, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    let mut monitor = if hwnd.0.is_null() {
        HMONITOR(std::ptr::null_mut())
    } else {
        unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
    };
    if monitor.0.is_null() {
        let point = cursor_point();
        monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    }
    let info = monitor_info(monitor).ok_or_else(|| "active monitor not found".to_string())?;
    let rect = info.rcWork;
    capture_rect(
        rect.left,
        rect.top,
        (rect.right - rect.left).max(0) as u32,
        (rect.bottom - rect.top).max(0) as u32,
    )
}

pub fn capture_active_window() -> Result<CapturedImage, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return Err("no active window".into());
    }
    let rect = extended_window_rect(hwnd);
    capture_rect(
        rect.left,
        rect.top,
        (rect.right - rect.left).max(0) as u32,
        (rect.bottom - rect.top).max(0) as u32,
    )
}

pub(crate) fn extended_window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    let valid = ok && rect.right > rect.left && rect.bottom > rect.top;
    if !valid {
        rect = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    }
    rect
}

pub fn select_region_overlay() -> Result<Option<(i32, i32, u32, u32)>, String> {
    super::ensure_thread_mta()?;
    let point = cursor_point();
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let info = monitor_info(monitor).ok_or_else(|| "monitor under cursor not found".to_string())?;
    let rect = info.rcMonitor;
    let origin_x = rect.left;
    let origin_y = rect.top;
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);

    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map_err(|error| format!("GetModuleHandleW failed: {error}"))?
        .into();
    let cursor = unsafe { LoadCursorW(None, IDC_CROSS) }
        .map_err(|error| format!("LoadCursorW crosshair failed: {error}"))?;
    let class_name = super::to_wide_null("Screencast2RecorderRegionOverlay");
    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overlay_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: HICON(std::ptr::null_mut()),
        hCursor: cursor,
        hbrBackground: HBRUSH(std::ptr::null_mut()),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hIconSm: HICON(std::ptr::null_mut()),
    };
    let _ = unsafe { RegisterClassExW(&window_class) };

    let title = super::to_wide_null("Select region");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            origin_x,
            origin_y,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|error| format!("CreateWindowExW overlay failed: {error}"))?;
    let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 140, LWA_ALPHA) };

    let mut state = OverlayState {
        origin_x,
        origin_y,
        dragging: false,
        start_x: 0,
        start_y: 0,
        current_x: 0,
        current_y: 0,
        result: None,
    };
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (&mut state as *mut OverlayState) as isize,
        );
    }
    let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
    let _ = unsafe { SetForegroundWindow(hwnd) };

    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        let _ = unsafe { TranslateMessage(&message) };
        let _ = unsafe { DispatchMessageW(&message) };
    }
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(state.result.flatten())
}

pub fn save_png_wic(image: &CapturedImage, path: &Path) -> Result<(), String> {
    super::ensure_thread_mta()?;
    let expected = image.width as usize * image.height as usize * 4;
    if image.width == 0 || image.height == 0 || image.bgra.len() < expected {
        return Err("invalid captured image for PNG encoding".into());
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| format!("create PNG folder: {error}"))?;
    }
    let path_wide = super::to_wide_null(&path.to_string_lossy());
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
        .map_err(|error| format!("WIC factory: {error}"))?;
        let stream = factory
            .CreateStream()
            .map_err(|error| format!("WIC stream: {error}"))?;
        stream
            .InitializeFromFilename(PCWSTR(path_wide.as_ptr()), GENERIC_WRITE.0)
            .map_err(|error| format!("WIC stream initialize: {error}"))?;
        let istream: IStream = stream
            .cast()
            .map_err(|error| format!("WIC stream cast: {error}"))?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .map_err(|error| format!("WIC PNG encoder: {error}"))?;
        encoder
            .Initialize(&istream, WICBitmapEncoderNoCache)
            .map_err(|error| format!("WIC encoder initialize: {error}"))?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder
            .CreateNewFrame(
                &mut frame as *mut Option<IWICBitmapFrameEncode>,
                &mut options as *mut Option<IPropertyBag2>,
            )
            .map_err(|error| format!("WIC create frame: {error}"))?;
        let frame = frame.ok_or_else(|| "WIC frame was not created".to_string())?;
        frame
            .Initialize(options.as_ref())
            .map_err(|error| format!("WIC frame initialize: {error}"))?;
        frame
            .SetSize(image.width, image.height)
            .map_err(|error| format!("WIC frame size: {error}"))?;
        frame
            .SetResolution(96.0, 96.0)
            .map_err(|error| format!("WIC frame resolution: {error}"))?;
        let mut pixel_format: GUID = GUID_WICPixelFormat32bppBGRA;
        frame
            .SetPixelFormat(&mut pixel_format as *mut GUID)
            .map_err(|error| format!("WIC frame pixel format: {error}"))?;
        let stride = image.width * 4;
        frame
            .WritePixels(image.height, stride, &image.bgra[..expected])
            .map_err(|error| format!("WIC write pixels: {error}"))?;
        frame
            .Commit()
            .map_err(|error| format!("WIC frame commit: {error}"))?;
        encoder
            .Commit()
            .map_err(|error| format!("WIC encoder commit: {error}"))?;
    }
    Ok(())
}

pub fn encode_png_wic(image: &CapturedImage) -> Result<Vec<u8>, String> {
    let unique = NEXT_TEMP_PNG.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "sc2-screenshot-{}-{unique}.png",
        std::process::id()
    ));
    let result = (|| -> Result<Vec<u8>, String> {
        save_png_wic(image, &path)?;
        std::fs::read(&path).map_err(|error| format!("read encoded PNG: {error}"))
    })();
    let _ = std::fs::remove_file(&path);
    result
}

pub fn copy_image_to_clipboard(image: &CapturedImage) -> Result<(), String> {
    let width = image.width as usize;
    let height = image.height as usize;
    if width == 0 || height == 0 {
        return Err("captured image has zero size".into());
    }
    let row_bytes = width * 4;
    let pixel_bytes = row_bytes * height;
    if image.bgra.len() < pixel_bytes {
        return Err("captured image buffer is too small".into());
    }

    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: image.width as i32,
        biHeight: image.height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let mut buffer = Vec::with_capacity(size_of::<BITMAPINFOHEADER>() + pixel_bytes);
    unsafe {
        let header_bytes = std::slice::from_raw_parts(
            (&header as *const BITMAPINFOHEADER).cast::<u8>(),
            size_of::<BITMAPINFOHEADER>(),
        );
        buffer.extend_from_slice(header_bytes);
    }
    for y in (0..height).rev() {
        let start = y * row_bytes;
        buffer.extend_from_slice(&image.bgra[start..start + row_bytes]);
    }
    set_clipboard_bytes(CF_DIB_FORMAT, &buffer)
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    set_clipboard_bytes(CF_UNICODETEXT_FORMAT, &bytes)
}

fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> Result<(), String> {
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
        .map_err(|error| format!("GlobalAlloc clipboard: {error}"))?;
    let pointer = unsafe { GlobalLock(hglobal) };
    if pointer.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }
        return Err("GlobalLock clipboard failed".into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
    }
    let _ = unsafe { GlobalUnlock(hglobal) };

    if let Err(error) = unsafe { OpenClipboard(None) } {
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }
        return Err(format!("OpenClipboard failed: {error}"));
    }

    let result = (|| -> Result<(), String> {
        unsafe { EmptyClipboard() }.map_err(|error| format!("EmptyClipboard failed: {error}"))?;
        unsafe { SetClipboardData(format, Some(HANDLE(hglobal.0))) }
            .map_err(|error| format!("SetClipboardData failed: {error}"))?;
        Ok(())
    })();
    let close_result =
        unsafe { CloseClipboard() }.map_err(|error| format!("CloseClipboard failed: {error}"));
    match result {
        Ok(()) => close_result,
        Err(error) => {
            unsafe {
                let _ = GlobalFree(Some(hglobal));
            }
            let _ = close_result;
            Err(error)
        }
    }
}

fn cursor_point() -> POINT {
    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    point
}

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    if monitor.0.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        Some(info)
    } else {
        None
    }
}

struct DibSurface {
    screen_dc: HDC,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl DibSurface {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.0.is_null() {
            return Err("GetDC failed".into());
        }
        let memory_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if memory_dc.0.is_null() {
            unsafe {
                ReleaseDC(None, screen_dc);
            }
            return Err("CreateCompatibleDC failed".into());
        }

        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: width * height * 4,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: Default::default(),
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = match unsafe {
            CreateDIBSection(
                Some(memory_dc),
                &bitmap_info,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )
        } {
            Ok(bitmap) => bitmap,
            Err(error) => {
                unsafe {
                    let _ = DeleteDC(memory_dc);
                    ReleaseDC(None, screen_dc);
                }
                return Err(format!("CreateDIBSection failed: {error}"));
            }
        };
        if bits.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(memory_dc);
                ReleaseDC(None, screen_dc);
            }
            return Err("CreateDIBSection returned null bits".into());
        }
        let old_bitmap = unsafe { SelectObject(memory_dc, bitmap.into()) };
        Ok(Self {
            screen_dc,
            memory_dc,
            bitmap,
            old_bitmap,
            bits: bits.cast(),
            width,
            height,
        })
    }

    fn capture_screen_rect(&self, left: i32, top: i32) -> Result<(), String> {
        unsafe {
            BitBlt(
                self.memory_dc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.screen_dc),
                left,
                top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(|error| format!("BitBlt failed: {error}"))
    }

    fn into_bgra(self) -> Vec<u8> {
        let row_bytes = self.width as usize * 4;
        let total = row_bytes * self.height as usize;
        let mut bgra = vec![0u8; total];
        for y in 0..self.height as usize {
            unsafe {
                let src = self.bits.add(y * row_bytes);
                let dst = bgra.as_mut_ptr().add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst, row_bytes);
            }
        }
        bgra
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.old_bitmap.0.is_null() {
                SelectObject(self.memory_dc, self.old_bitmap);
            }
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory_dc);
            ReleaseDC(None, self.screen_dc);
        }
    }
}

struct OverlayState {
    origin_x: i32,
    origin_y: i32,
    dragging: bool,
    start_x: i32,
    start_y: i32,
    current_x: i32,
    current_y: i32,
    result: Option<Option<(i32, i32, u32, u32)>>,
}

fn lparam_point(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as usize;
    let x = (raw & 0xFFFF) as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if raw == 0 {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *(raw as *mut OverlayState);
        match msg {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let black = CreateSolidBrush(COLORREF(0));
                let red = CreateSolidBrush(COLORREF(0x0000_00FF));
                FillRect(hdc, &client, black);
                if state.dragging {
                    let left = state.start_x.min(state.current_x);
                    let top = state.start_y.min(state.current_y);
                    let right = state.start_x.max(state.current_x);
                    let bottom = state.start_y.max(state.current_y);
                    let thickness = 3;
                    if right - left > 0 && bottom - top > 0 {
                        let strips = [
                            RECT {
                                left,
                                top,
                                right,
                                bottom: top + thickness,
                            },
                            RECT {
                                left,
                                top: bottom - thickness,
                                right,
                                bottom,
                            },
                            RECT {
                                left,
                                top,
                                right: left + thickness,
                                bottom,
                            },
                            RECT {
                                left: right - thickness,
                                top,
                                right,
                                bottom,
                            },
                        ];
                        for strip in strips {
                            if strip.right > strip.left && strip.bottom > strip.top {
                                FillRect(hdc, &strip, red);
                            }
                        }
                    }
                }
                let _ = DeleteObject(black.into());
                let _ = DeleteObject(red.into());
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_point(lparam);
                state.dragging = true;
                state.start_x = x;
                state.start_y = y;
                state.current_x = x;
                state.current_y = y;
                let _ = SetCapture(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if state.dragging {
                    let (x, y) = lparam_point(lparam);
                    state.current_x = x;
                    state.current_y = y;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if state.dragging {
                    let (x, y) = lparam_point(lparam);
                    state.current_x = x;
                    state.current_y = y;
                    state.dragging = false;
                    let dx = (x - state.start_x).abs();
                    let dy = (y - state.start_y).abs();
                    let selection = if dx >= 10 && dy >= 10 {
                        let left = state.origin_x + state.start_x.min(x);
                        let top = state.origin_y + state.start_y.min(y);
                        Some((left, top, dx as u32, dy as u32))
                    } else {
                        None
                    };
                    if state.result.is_none() {
                        state.result = Some(selection);
                        let _ = ReleaseCapture();
                        PostQuitMessage(0);
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_CLOSE => {
                if state.result.is_none() {
                    state.result = Some(None);
                    state.dragging = false;
                    let _ = ReleaseCapture();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wparam.0 == usize::from(VK_ESCAPE.0) && state.result.is_none() {
                    state.result = Some(None);
                    state.dragging = false;
                    let _ = ReleaseCapture();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                if state.result.is_none() {
                    state.result = Some(None);
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
