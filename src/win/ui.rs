use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, DEFAULT_GUI_FONT, GetStockObject, GetSysColorBrush, HGDIOBJ, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, HICON, HMENU, IDC_ARROW, IDI_APPLICATION, KillTimer,
    LoadCursorW, LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_SHOW, SW_SHOWNORMAL, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowDisplayAffinity, SetWindowLongPtrW, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY, WM_NULL, WM_RBUTTONUP,
    WM_SETFONT, WM_SETTEXT, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR};

use super::audio::WasapiAudioSource;
use super::capture::DesktopCapturer;
use super::display::{self, DisplayInfo};
use super::encoder::MfEncoder;
use crate::domain::{self, AudioConfig, CaptureConfig, Dimensions};
use crate::pipeline::{self, AudioSource, FrameSource, MediaSink, RecordingHandle};

const WINDOW_WIDTH: i32 = 396;
const WINDOW_HEIGHT: i32 = 144;
const CLASS_NAME: &str = "VideoRecorderControlBar";
const TRAY_ICON_ID: u32 = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const HOTKEY_ID: i32 = 1;
const TIMER_ID: usize = 1;
const ID_DISPLAY: usize = 1001;
const ID_RECORD: usize = 1002;
const ID_SYSTEM: usize = 1003;
const ID_MIC: usize = 1004;
const ID_FOLDER: usize = 1005;
const ID_STATUS: usize = 1006;
const MENU_TOGGLE: u32 = 2001;
const MENU_OPEN_FOLDER: u32 = 2002;
const MENU_SHOW: u32 = 2003;
const MENU_EXIT: u32 = 2004;

struct ActiveRecording {
    handle: RecordingHandle,
    output_path: PathBuf,
}

struct UiState {
    hwnd: HWND,
    displays: Vec<DisplayInfo>,
    combo: HWND,
    record_button: HWND,
    system_check: HWND,
    mic_check: HWND,
    status_label: HWND,
    icon: HICON,
    tray_added: bool,
    hotkey_registered: bool,
    recording: Option<ActiveRecording>,
}

pub fn run_gui() -> Result<(), String> {
    let displays = display::enumerate_displays();
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .map_err(|error| format!("LoadIconW: {error}"))?;
    let cursor =
        unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(|error| format!("LoadCursorW: {error}"))?;
    let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map_err(|error| format!("GetModuleHandleW: {error}"))?
        .into();

    let class_name = super::to_wide_null(CLASS_NAME);
    let window_class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: unsafe { GetSysColorBrush(COLOR_BTNFACE) },
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hIconSm: icon,
    };
    let class_atom = unsafe { RegisterClassExW(&window_class) };
    if class_atom == 0 {
        return Err("RegisterClassExW failed".into());
    }

    let (x, y) = initial_position(&displays);
    let title = super::to_wide_null("Video Recorder");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            x,
            y,
            WINDOW_WIDTH,
            WINDOW_HEIGHT,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|error| format!("CreateWindowExW: {error}"))?;

    let _ = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
    let dark: BOOL = BOOL(1);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        )
    };

    let state = match UiState::new(hwnd, hinstance, displays, icon) {
        Ok(state) => Box::new(state),
        Err(error) => {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(error);
        }
    };
    let state_ptr = Box::into_raw(state);
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

    let state = unsafe { &mut *state_ptr };
    add_tray_icon(state);
    let hotkey_result = unsafe {
        RegisterHotKey(
            Some(hwnd),
            HOTKEY_ID,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            b'R' as u32,
        )
    };
    if hotkey_result.is_ok() {
        state.hotkey_registered = true;
    }
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
    let _ = unsafe { UpdateWindow(hwnd) };

    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        let _ = unsafe { TranslateMessage(&message) };
        let _ = unsafe { DispatchMessageW(&message) };
    }
    Ok(())
}

impl UiState {
    fn new(
        hwnd: HWND,
        hinstance: HINSTANCE,
        displays: Vec<DisplayInfo>,
        icon: HICON,
    ) -> Result<Self, String> {
        let combo = create_control(
            hwnd,
            hinstance,
            "COMBOBOX",
            "",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32),
            [12, 10, 232, 180],
            ID_DISPLAY,
        )?;
        let record_button = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Record",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            [252, 8, 116, 26],
            ID_RECORD,
        )?;
        let system_check = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Computer audio",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
            [12, 42, 136, 20],
            ID_SYSTEM,
        )?;
        let mic_check = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Microphone",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
            [152, 42, 112, 20],
            ID_MIC,
        )?;
        let folder_button = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Folder",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            [272, 40, 100, 24],
            ID_FOLDER,
        )?;
        let status_label = create_control(
            hwnd,
            hinstance,
            "STATIC",
            "Ready  (Ctrl+Shift+R)",
            WS_CHILD | WS_VISIBLE,
            [12, 78, 360, 20],
            ID_STATUS,
        )?;

        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
        for control in [
            combo,
            record_button,
            system_check,
            mic_check,
            folder_button,
            status_label,
        ] {
            set_font(control, font);
        }

        for display in &displays {
            let primary = if display.primary { " (primary)" } else { "" };
            let label = format!(
                "Display {}: {}x{}{}",
                display.index + 1,
                display.width,
                display.height,
                primary
            );
            let wide = super::to_wide_null(&label);
            let _ = unsafe {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(wide.as_ptr() as isize)),
                )
            };
        }
        let _ = unsafe { SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None) };
        let _ = unsafe { SendMessageW(system_check, BM_SETCHECK, Some(WPARAM(1)), None) };

        Ok(Self {
            hwnd,
            displays,
            combo,
            record_button,
            system_check,
            mic_check,
            status_label,
            icon,
            tray_added: false,
            hotkey_registered: false,
            recording: None,
        })
    }
}

fn create_control(
    parent: HWND,
    hinstance: HINSTANCE,
    class: &str,
    text: &str,
    style: WINDOW_STYLE,
    rect: [i32; 4],
    id: usize,
) -> Result<HWND, String> {
    let class_wide = super::to_wide_null(class);
    let text_wide = super::to_wide_null(text);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(text_wide.as_ptr()),
            style,
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            Some(parent),
            Some(HMENU(id as *mut c_void)),
            Some(hinstance),
            None,
        )
    }
    .map_err(|error| format!("create {class} control: {error}"))
}

fn initial_position(displays: &[DisplayInfo]) -> (i32, i32) {
    let primary = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| displays.first());
    match primary {
        Some(display) => {
            let width = i32::try_from(display.width).unwrap_or(i32::MAX);
            let x = display.left + width - WINDOW_WIDTH - 16;
            (x.max(display.left), display.top + 16)
        }
        None => (16, 16),
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn state_ptr(hwnd: HWND) -> *mut UiState {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UiState }
}

fn set_font(hwnd: HWND, font: HGDIOBJ) {
    let _ = unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        )
    };
}

fn set_text(hwnd: HWND, text: &str) {
    let wide = super::to_wide_null(text);
    let _ = unsafe { SendMessageW(hwnd, WM_SETTEXT, None, Some(LPARAM(wide.as_ptr() as isize))) };
}

fn set_enabled(state: &UiState, enabled: bool) {
    for control in [state.combo, state.system_check, state.mic_check] {
        let _ = unsafe { EnableWindow(control, enabled) };
    }
}

fn tray_data(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *slot = unit;
    }
    data
}

fn add_tray_icon(state: &mut UiState) {
    let data = tray_data(state.hwnd, state.icon, "Video Recorder");
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    if added.as_bool() {
        state.tray_added = true;
    }
}

fn remove_tray_icon(state: &mut UiState) {
    if state.tray_added {
        let data = tray_data(state.hwnd, state.icon, "");
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
        state.tray_added = false;
    }
}

fn update_tray_tip(state: &UiState, tip: &str) {
    if state.tray_added {
        let data = tray_data(state.hwnd, state.icon, tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

fn open_recordings_folder() {
    let path = domain::default_output_path(now_unix_secs());
    if let Some(folder) = path.parent() {
        super::open_folder_selecting(folder);
    }
}

fn start_recording(state: &mut UiState) -> Result<(), String> {
    let selected = unsafe { SendMessageW(state.combo, CB_GETCURSEL, None, None) };
    let selected = usize::try_from(selected.0).unwrap_or(0);
    let display = state
        .displays
        .get(selected)
        .or_else(|| state.displays.first())
        .cloned()
        .ok_or_else(|| "no display available".to_string())?;
    let dimensions = Dimensions::even_from(display.width, display.height)
        .ok_or_else(|| format!("display {} is too small to capture", display.index))?;
    let system_result = unsafe { SendMessageW(state.system_check, BM_GETCHECK, None, None) };
    let system = system_result.0 != 0;
    let mic_result = unsafe { SendMessageW(state.mic_check, BM_GETCHECK, None, None) };
    let mic = mic_result.0 != 0;
    let audio = AudioConfig::from_flags(system, mic);
    let output_path = domain::default_output_path(now_unix_secs());
    let config = CaptureConfig {
        display_index: display.index,
        fps: 30,
        video_bitrate: domain::recommended_bitrate(dimensions, 30),
        audio,
        output_path: output_path.clone(),
    };

    let frame_source: Box<dyn FrameSource> = Box::new(DesktopCapturer::open(&display)?);
    let audio_source: Option<Box<dyn AudioSource>> = if audio.has_any() {
        Some(Box::new(WasapiAudioSource::open(audio)?) as Box<dyn AudioSource>)
    } else {
        None
    };
    let sink: Box<dyn MediaSink> = Box::new(MfEncoder::new());
    let handle = pipeline::start_recording(config, frame_source, audio_source, sink)?;

    state.recording = Some(ActiveRecording {
        handle,
        output_path,
    });
    set_enabled(state, false);
    set_text(state.record_button, "Stop");
    set_text(state.status_label, "REC 00:00:00  0.0 MB");
    update_tray_tip(state, "Recording  (Ctrl+Shift+R to stop)");
    let _ = unsafe { SetTimer(Some(state.hwnd), TIMER_ID, 250, None) };
    Ok(())
}

fn stop_recording(state: &mut UiState) {
    let _ = unsafe { KillTimer(Some(state.hwnd), TIMER_ID) };
    let Some(active) = state.recording.take() else {
        return;
    };
    let status = match active.handle.stop() {
        Ok(_) => {
            let name = active
                .output_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| active.output_path.display().to_string());
            format!("Saved: {name}")
        }
        Err(error) => format!("Error: {error}"),
    };
    set_enabled(state, true);
    set_text(state.record_button, "Record");
    set_text(state.status_label, &status);
    update_tray_tip(state, "Video Recorder");
}

fn toggle_recording(state: &mut UiState) {
    if state.recording.is_some() {
        stop_recording(state);
    } else if let Err(error) = start_recording(state) {
        set_text(state.status_label, &format!("Error: {error}"));
    }
}

fn update_live_status(state: &mut UiState) {
    let status = {
        let Some(active) = state.recording.as_ref() else {
            let _ = unsafe { KillTimer(Some(state.hwnd), TIMER_ID) };
            return;
        };
        let stats = active.handle.live_stats();
        let total_secs = stats.elapsed_ms / 1000;
        let hours = total_secs / 3600;
        let minutes = (total_secs % 3600) / 60;
        let seconds = total_secs % 60;
        let bytes = std::fs::metadata(&active.output_path)
            .map(|meta| meta.len())
            .unwrap_or(stats.bytes_written);
        let megabytes = bytes as f64 / (1024.0 * 1024.0);
        format!("REC {hours:02}:{minutes:02}:{seconds:02}  {megabytes:.1} MB")
    };
    set_text(state.status_label, &status);
}

fn show_tray_menu(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    let recording = unsafe { (*state).recording.is_some() };
    let menu_result = unsafe { CreatePopupMenu() };
    let Ok(menu) = menu_result else {
        return;
    };
    let toggle_label = if recording {
        "Stop Recording"
    } else {
        "Start Recording"
    };
    let toggle_wide = super::to_wide_null(toggle_label);
    let open_wide = super::to_wide_null("Open Recordings Folder");
    let show_wide = super::to_wide_null("Show");
    let exit_wide = super::to_wide_null("Exit");
    let _ = unsafe {
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE as usize,
            PCWSTR(toggle_wide.as_ptr()),
        )
    };
    let _ = unsafe {
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_OPEN_FOLDER as usize,
            PCWSTR(open_wide.as_ptr()),
        )
    };
    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    let _ = unsafe {
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_SHOW as usize,
            PCWSTR(show_wide.as_ptr()),
        )
    };
    let _ = unsafe {
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_EXIT as usize,
            PCWSTR(exit_wide.as_ptr()),
        )
    };
    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let command = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            point.x,
            point.y,
            Some(0),
            hwnd,
            None,
        )
    };
    let _ = unsafe { DestroyMenu(menu) };
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };

    match command.0 as u32 {
        MENU_TOGGLE => toggle_recording(unsafe { &mut *state }),
        MENU_OPEN_FOLDER => open_recordings_folder(),
        MENU_SHOW => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
            let _ = unsafe { SetForegroundWindow(hwnd) };
        }
        MENU_EXIT => {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let state = state_ptr(hwnd);
            if !state.is_null() {
                match id {
                    ID_RECORD => toggle_recording(unsafe { &mut *state }),
                    ID_FOLDER => open_recordings_folder(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 == HOTKEY_ID as usize {
                let state = state_ptr(hwnd);
                if !state.is_null() {
                    toggle_recording(unsafe { &mut *state });
                }
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ID {
                let state = state_ptr(hwnd);
                if !state.is_null() {
                    update_live_status(unsafe { &mut *state });
                }
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        TRAY_CALLBACK => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let state = unsafe { &mut *state };
                if state.recording.is_some() {
                    stop_recording(state);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DESTROY => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                let mut state = unsafe { Box::from_raw(state) };
                if let Some(active) = state.recording.take() {
                    let _ = active.handle.stop();
                }
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID) };
                remove_tray_icon(&mut *state);
                if state.hotkey_registered {
                    let _ = unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_ID) };
                }
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
