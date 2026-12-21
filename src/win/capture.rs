use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetCursorPos,
};
use windows::core::Interface;

use super::display::DisplayInfo;
use super::ensure_thread_mta;
use crate::domain::Dimensions;
use crate::pipeline::{FrameSource, FrameStatus};

const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

pub struct DesktopCapturer {
    dimensions: Dimensions,
    display: Option<DisplayInfo>,
    backend: Backend,
    bgra: Vec<u8>,
}

enum Backend {
    Dxgi(DxgiCapturer),
    Gdi(GdiFallback),
    Window(WindowCapturer),
}

impl DesktopCapturer {
    pub fn open(display: &DisplayInfo) -> Result<Self, String> {
        let dimensions = Dimensions::even_from(display.width, display.height)
            .ok_or_else(|| format!("display {} is too small to capture", display.index))?;
        ensure_thread_mta()?;

        let backend = match DxgiCapturer::open(display, dimensions) {
            Ok(dxgi) => Backend::Dxgi(dxgi),
            Err(_) => Backend::Gdi(GdiFallback::open(display, dimensions)?),
        };

        Ok(Self {
            dimensions,
            display: Some(display.clone()),
            backend,
            bgra: vec![0; (dimensions.width as usize) * (dimensions.height as usize) * 4],
        })
    }

    pub fn open_at_cursor() -> Result<Self, String> {
        let mut point = POINT::default();
        let _ = unsafe { GetCursorPos(&mut point) };
        let displays = super::display::enumerate_displays();
        let chosen = displays
            .iter()
            .find(|display| {
                point.x >= display.left
                    && point.x < display.left + display.width as i32
                    && point.y >= display.top
                    && point.y < display.top + display.height as i32
            })
            .or_else(|| displays.first())
            .ok_or_else(|| "no displays available to capture".to_string())?;
        Self::open(chosen)
    }

    pub fn open_window(hwnd: HWND) -> Result<Self, String> {
        if hwnd.0.is_null() {
            return Err("window handle is null".into());
        }
        ensure_thread_mta()?;
        let rect = super::screenshot::extended_window_rect(hwnd);
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        let dimensions = Dimensions::even_from(width, height)
            .ok_or_else(|| "window is too small to capture".to_string())?;
        let backend = Backend::Window(WindowCapturer::open(hwnd, dimensions)?);
        Ok(Self {
            dimensions,
            display: None,
            backend,
            bgra: vec![0; (dimensions.width as usize) * (dimensions.height as usize) * 4],
        })
    }
}

impl FrameSource for DesktopCapturer {
    fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    fn next_frame(&mut self) -> Result<FrameStatus, String> {
        ensure_thread_mta()?;
        if let Backend::Dxgi(dxgi) = &mut self.backend {
            match dxgi.next_frame(&mut self.bgra, self.dimensions) {
                Ok(status) => return Ok(status),
                Err(_) => {
                    let Some(display) = self.display.clone() else {
                        return Err("DXGI capture failed without display".into());
                    };
                    let fallback = GdiFallback::open(&display, self.dimensions)?;
                    self.backend = Backend::Gdi(fallback);
                }
            }
        }
        match &mut self.backend {
            Backend::Gdi(gdi) => gdi.capture(&mut self.bgra),
            Backend::Window(window) => window.capture(&mut self.bgra),
            Backend::Dxgi(_) => unreachable!(),
        }
    }

    fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    fn backend_name(&self) -> &'static str {
        match self.backend {
            Backend::Dxgi(_) => "dxgi",
            Backend::Gdi(_) => "gdi",
            Backend::Window(_) => "window",
        }
    }
}

// SAFETY: the captured COM/GDI handles are only ever used by the single video thread.
unsafe impl Send for DesktopCapturer {}

struct DxgiCapturer {
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    _device: ID3D11Device,
}

impl DxgiCapturer {
    fn open(display: &DisplayInfo, dimensions: Dimensions) -> Result<Self, String> {
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|error| format!("DXGI 1.1: {error}"))?;

        let mut found = None;
        let mut adapter_index = 0u32;
        'adapters: loop {
            let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
                Ok(adapter) => adapter,
                Err(_) => break,
            };
            let mut output_index = 0u32;
            loop {
                let output = match unsafe { adapter.EnumOutputs(output_index) } {
                    Ok(output) => output,
                    Err(_) => break,
                };
                let desc = unsafe { output.GetDesc() }
                    .map_err(|error| format!("DXGI output description: {error}"))?;
                if desc.AttachedToDesktop.as_bool()
                    && desc.DesktopCoordinates.left == display.left
                    && desc.DesktopCoordinates.top == display.top
                {
                    found = Some((adapter, output));
                    break 'adapters;
                }
                output_index += 1;
            }
            adapter_index += 1;
        }

        let (adapter, output) =
            found.ok_or_else(|| "matching DXGI output not found".to_string())?;
        let adapter_base: IDXGIAdapter = adapter
            .cast()
            .map_err(|error| format!("DXGI adapter cast: {error}"))?;

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                Some(&adapter_base),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device as *mut Option<ID3D11Device>),
                None,
                Some(&mut context as *mut Option<ID3D11DeviceContext>),
            )
        }
        .map_err(|error| format!("D3D11 device: {error}"))?;
        let device = device.ok_or_else(|| "D3D11 device was not created".to_string())?;
        let context =
            context.ok_or_else(|| "D3D11 immediate context was not created".to_string())?;

        let output1: IDXGIOutput1 = output
            .cast()
            .map_err(|error| format!("DXGI output1 cast: {error}"))?;
        let duplication = unsafe { output1.DuplicateOutput(&device) }
            .map_err(|error| format!("desktop duplication: {error}"))?;

        let desc = D3D11_TEXTURE2D_DESC {
            Width: dimensions.width,
            Height: dimensions.height,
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
        unsafe {
            device.CreateTexture2D(
                &desc,
                None,
                Some(&mut staging as *mut Option<ID3D11Texture2D>),
            )
        }
        .map_err(|error| format!("D3D11 staging texture: {error}"))?;
        let staging = staging.ok_or_else(|| "D3D11 staging texture was not created".to_string())?;

        Ok(Self {
            context,
            duplication,
            staging,
            _device: device,
        })
    }

    fn next_frame(
        &mut self,
        bgra: &mut [u8],
        dimensions: Dimensions,
    ) -> Result<FrameStatus, String> {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let acquired = unsafe {
            self.duplication
                .AcquireNextFrame(16, &mut frame_info, &mut resource)
        };
        if let Err(error) = acquired {
            if error.code() == DXGI_ERROR_WAIT_TIMEOUT {
                return Ok(FrameStatus::Unchanged);
            }
            return Err(format!("DXGI frame acquisition: {error}"));
        }

        let result = (|| -> Result<(), String> {
            let resource = resource.ok_or_else(|| "DXGI frame had no resource".to_string())?;
            let texture: ID3D11Texture2D = resource
                .cast()
                .map_err(|error| format!("DXGI resource cast: {error}"))?;
            unsafe {
                self.context.CopyResource(&*self.staging, &*texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&*self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|error| format!("D3D11 map: {error}"))?;
                let source = mapped.pData as *const u8;
                let pitch = mapped.RowPitch as usize;
                let row_bytes = dimensions.width as usize * 4;
                for y in 0..dimensions.height as usize {
                    let src = source.add(y * pitch);
                    let dst = bgra.as_mut_ptr().add(y * row_bytes);
                    std::ptr::copy_nonoverlapping(src, dst, row_bytes);
                }
                self.context.Unmap(&*self.staging, 0);
            }
            Ok(())
        })();

        let release = unsafe { self.duplication.ReleaseFrame() }
            .map_err(|error| format!("DXGI release frame: {error}"));
        result?;
        release?;
        Ok(FrameStatus::NewFrame)
    }
}

struct GdiFallback {
    display: DisplayInfo,
    dimensions: Dimensions,
    screen_dc: HDC,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
}

impl GdiFallback {
    fn open(display: &DisplayInfo, dimensions: Dimensions) -> Result<Self, String> {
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
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dimensions.width as i32,
                biHeight: -(dimensions.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: dimensions.width * dimensions.height * 4,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: Default::default(),
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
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
        let old_bitmap = unsafe { SelectObject(memory_dc, bitmap.into()) };

        Ok(Self {
            display: display.clone(),
            dimensions,
            screen_dc,
            memory_dc,
            bitmap,
            old_bitmap,
            bits: bits.cast(),
        })
    }

    fn capture(&self, bgra: &mut [u8]) -> Result<FrameStatus, String> {
        unsafe {
            BitBlt(
                self.memory_dc,
                0,
                0,
                self.dimensions.width as i32,
                self.dimensions.height as i32,
                Some(self.screen_dc),
                self.display.left,
                self.display.top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(|error| format!("BitBlt failed: {error}"))?;

        let mut cursor = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut cursor) }.is_ok() && (cursor.flags.0 & CURSOR_SHOWING.0) != 0
        {
            let x = cursor.ptScreenPos.x - self.display.left;
            let y = cursor.ptScreenPos.y - self.display.top;
            let _ = unsafe {
                DrawIconEx(
                    self.memory_dc,
                    x,
                    y,
                    cursor.hCursor.into(),
                    0,
                    0,
                    0,
                    None,
                    DI_NORMAL,
                )
            };
        }

        let row_bytes = self.dimensions.width as usize * 4;
        for y in 0..self.dimensions.height as usize {
            unsafe {
                let src = self.bits.add(y * row_bytes);
                let dst = bgra.as_mut_ptr().add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst, row_bytes);
            }
        }
        Ok(FrameStatus::NewFrame)
    }
}

impl Drop for GdiFallback {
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

struct WindowCapturer {
    hwnd: HWND,
    dimensions: Dimensions,
    screen_dc: HDC,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
}

impl WindowCapturer {
    fn open(hwnd: HWND, dimensions: Dimensions) -> Result<Self, String> {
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
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dimensions.width as i32,
                biHeight: -(dimensions.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: dimensions.width * dimensions.height * 4,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: Default::default(),
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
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
            hwnd,
            dimensions,
            screen_dc,
            memory_dc,
            bitmap,
            old_bitmap,
            bits: bits.cast(),
        })
    }

    fn capture(&self, bgra: &mut [u8]) -> Result<FrameStatus, String> {
        let rect = super::screenshot::extended_window_rect(self.hwnd);
        let row_bytes = self.dimensions.width as usize * 4;
        let byte_len = row_bytes * self.dimensions.height as usize;

        // Clear the DIB first so a shrunken or moved window never leaves stale pixels.
        unsafe {
            std::ptr::write_bytes(self.bits, 0, byte_len);
        }

        let printed = unsafe {
            PrintWindow(self.hwnd, self.memory_dc, PW_RENDERFULLCONTENT).as_bool()
        };
        if !printed {
            unsafe {
                BitBlt(
                    self.memory_dc,
                    0,
                    0,
                    self.dimensions.width as i32,
                    self.dimensions.height as i32,
                    Some(self.screen_dc),
                    rect.left,
                    rect.top,
                    SRCCOPY | CAPTUREBLT,
                )
            }
            .map_err(|error| format!("BitBlt window fallback failed: {error}"))?;
        }

        let mut cursor = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut cursor) }.is_ok()
            && (cursor.flags.0 & CURSOR_SHOWING.0) != 0
            && cursor.ptScreenPos.x >= rect.left
            && cursor.ptScreenPos.x < rect.right
            && cursor.ptScreenPos.y >= rect.top
            && cursor.ptScreenPos.y < rect.bottom
        {
            let x = cursor.ptScreenPos.x - rect.left;
            let y = cursor.ptScreenPos.y - rect.top;
            let _ = unsafe {
                DrawIconEx(
                    self.memory_dc,
                    x,
                    y,
                    cursor.hCursor.into(),
                    0,
                    0,
                    0,
                    None,
                    DI_NORMAL,
                )
            };
        }

        for y in 0..self.dimensions.height as usize {
            unsafe {
                let src = self.bits.add(y * row_bytes);
                let dst = bgra.as_mut_ptr().add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst, row_bytes);
            }
        }
        Ok(FrameStatus::NewFrame)
    }
}

impl Drop for WindowCapturer {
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
