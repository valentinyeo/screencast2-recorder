use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, DEFAULT_GUI_FONT, GetStockObject, GetSysColorBrush, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, HICON, HMENU, ICON_BIG, ICON_SMALL,
    IDC_ARROW, KillTimer, LoadCursorW, MENU_ITEM_FLAGS, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SW_HIDE,
    SW_SHOW, SendMessageW, SetForegroundWindow, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    WM_SETFONT, WM_SETICON, WM_SETTEXT, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR, w};

use super::audio::WasapiAudioSource;
use super::capture::DesktopCapturer;
use super::display::{self, DisplayInfo};
use super::encoder::MfEncoder;
use super::icons::{self, TrayVisual};
use super::screenshot::{self, CapturedImage};
use super::{sound, upload};
use crate::config::AppConfig;
use crate::domain::{
    self, AudioConfig, CaptureConfig, DeliveryMode, HotkeyAction, HotkeySpec, RecordTarget,
    ScreenshotKind,
};
use crate::pipeline::{self, AudioSource, FrameSource, MediaSink, RecordingHandle};
use crate::upload_proto::{self, VideoUploadMetadata};

const WINDOW_WIDTH: i32 = 410;
const WINDOW_HEIGHT: i32 = 154;
const CLASS_NAME: &str = "Screencast2RecorderControlBar";
const TRAY_ICON_ID: u32 = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_THEME_CHANGED: u32 = WM_APP + 2;
const WM_EXIT_REQUEST: u32 = WM_APP + 3;
const WM_UPLOAD_DONE: u32 = WM_APP + 4;
const TIMER_ID: usize = 1;
const ID_DISPLAY: usize = 1001;
const ID_RECORD_LOCAL: usize = 1002;
const ID_RECORD_UPLOAD: usize = 1003;
const ID_SYSTEM: usize = 1004;
const ID_MIC: usize = 1005;
const ID_FOLDER: usize = 1006;
const ID_STATUS: usize = 1007;

const MENU_SHOT_UPLOAD_FULL: u32 = 2101;
const MENU_SHOT_UPLOAD_WORKAREA: u32 = 2102;
const MENU_SHOT_UPLOAD_REGION: u32 = 2103;
const MENU_SHOT_UPLOAD_WINDOW: u32 = 2104;
const MENU_SHOT_LOCAL_FULL: u32 = 2111;
const MENU_SHOT_LOCAL_WORKAREA: u32 = 2112;
const MENU_SHOT_LOCAL_REGION: u32 = 2113;
const MENU_SHOT_LOCAL_WINDOW: u32 = 2114;
const MENU_REC_UPLOAD_FULL: u32 = 2121;
const MENU_REC_UPLOAD_WINDOW: u32 = 2122;
const MENU_REC_LOCAL_FULL: u32 = 2123;
const MENU_REC_LOCAL_WINDOW: u32 = 2124;
const MENU_DISCARD: u32 = 2131;
const MENU_RESTART: u32 = 2132;
const MENU_TOGGLE_SYSTEM: u32 = 2141;
const MENU_TOGGLE_MIC: u32 = 2142;
const MENU_TOGGLE_BAR: u32 = 2151;
const MENU_OPEN_VIDEOS: u32 = 2152;
const MENU_OPEN_SCREENSHOTS: u32 = 2153;
const MENU_OPEN_ADMIN: u32 = 2154;
const MENU_OPEN_SETTINGS: u32 = 2155;
const MENU_QUIT: u32 = 2156;

const READY_TIP: &str = "Screencast2 Recorder - Ready";
const UPLOADING_TIP: &str = "Screencast2 Recorder - Uploading...";
const READY_HINT: &str = "Ready  |  Ctrl+Shift+Alt+R local  |  Ctrl+Alt+R upload";
const HOTKEYS_BUSY_HINT: &str = "Hotkeys busy (retrying every 2s): close Screencast2-Go";

static NEXT_UPLOAD_PNG: AtomicU64 = AtomicU64::new(0);

struct ActiveRecording {
    handle: RecordingHandle,
    output_path: PathBuf,
    target: RecordTarget,
    delivery: DeliveryMode,
    display_index: Option<usize>,
    window_hwnd: Option<HWND>,
}

#[derive(Debug, Clone, Copy)]
enum UploadKind {
    Screenshot,
    Video,
}

struct UploadOutcome {
    kind: UploadKind,
    url: Option<String>,
    error: Option<String>,
    path: PathBuf,
}

struct UiState {
    hwnd: HWND,
    config: AppConfig,
    displays: Vec<DisplayInfo>,
    combo: HWND,
    record_local_button: HWND,
    record_upload_button: HWND,
    system_check: HWND,
    mic_check: HWND,
    status_label: HWND,
    icon: HICON,
    tray_added: bool,
    tray_visual: TrayVisual,
    tray_tip: &'static str,
    bar_visible: bool,
    recording: Option<ActiveRecording>,
    registered_hotkeys: Vec<i32>,
    hotkey_conflicts: Vec<&'static str>,
    hotkey_retry_ticks: u8,
}

pub fn run_gui() -> Result<(), String> {
    let instance_mutex = unsafe {
        CreateMutexW(
            None,
            false,
            w!("Global\\Screencast2Recorder_SingleInstance"),
        )
    }
    .map_err(|error| format!("CreateMutexW: {error}"))?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(());
    }
    let _instance_mutex_guard = instance_mutex;

    let displays = display::enumerate_displays();
    let config = AppConfig::load_or_default();
    let light_taskbar = icons::is_light_taskbar();
    let icon = icons::tray_icon_for(TrayVisual::Idle, light_taskbar)
        .map_err(|error| format!("tray icon: {error}"))?;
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
    let title = super::to_wide_null("Screencast2 Recorder");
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

    let state = match UiState::new(hwnd, hinstance, displays, icon, config) {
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
    update_window_icon(hwnd, state);
    register_hotkeys(state);
    icons::spawn_theme_watcher(hwnd.0 as isize, WM_THEME_CHANGED);
    let _ = unsafe { SetTimer(Some(hwnd), TIMER_ID, 250, None) };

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
        config: AppConfig,
    ) -> Result<Self, String> {
        let combo = create_control(
            hwnd,
            hinstance,
            "COMBOBOX",
            "",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32),
            [10, 8, 150, 160],
            ID_DISPLAY,
        )?;
        let record_local_button = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Record Local",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            [168, 8, 104, 26],
            ID_RECORD_LOCAL,
        )?;
        let record_upload_button = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Record Upload",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            [278, 8, 110, 26],
            ID_RECORD_UPLOAD,
        )?;
        let system_check = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Computer audio",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
            [10, 40, 120, 20],
            ID_SYSTEM,
        )?;
        let mic_check = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Microphone",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
            [136, 40, 100, 20],
            ID_MIC,
        )?;
        let folder_button = create_control(
            hwnd,
            hinstance,
            "BUTTON",
            "Folder",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            [300, 40, 90, 22],
            ID_FOLDER,
        )?;
        let status_label = create_control(
            hwnd,
            hinstance,
            "STATIC",
            READY_HINT,
            WS_CHILD | WS_VISIBLE,
            [10, 78, 390, 20],
            ID_STATUS,
        )?;

        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
        for control in [
            combo,
            record_local_button,
            record_upload_button,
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
        set_checkbox(system_check, config.system_audio);
        set_checkbox(mic_check, config.mic_audio);

        Ok(Self {
            hwnd,
            config,
            displays,
            combo,
            record_local_button,
            record_upload_button,
            system_check,
            mic_check,
            status_label,
            icon,
            tray_added: false,
            tray_visual: TrayVisual::Idle,
            tray_tip: READY_TIP,
            bar_visible: false,
            recording: None,
            registered_hotkeys: Vec::new(),
            hotkey_conflicts: Vec::new(),
            hotkey_retry_ticks: 0,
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

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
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

fn set_checkbox(hwnd: HWND, checked: bool) {
    let value = if checked { 1 } else { 0 };
    let _ = unsafe { SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(value)), None) };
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
    let data = tray_data(state.hwnd, state.icon, state.tray_tip);
    if unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        state.tray_added = true;
    }
}

fn remove_tray_icon(state: &mut UiState) {
    if state.tray_added {
        let data = tray_data(state.hwnd, state.icon, state.tray_tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
        state.tray_added = false;
    }
}

fn refresh_tray_icon(state: &mut UiState) {
    let light = icons::is_light_taskbar();
    if let Ok(icon) = icons::tray_icon_for(state.tray_visual, light) {
        state.icon = icon;
    }
    if state.tray_added {
        let data = tray_data(state.hwnd, state.icon, state.tray_tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

fn set_tray_visual(state: &mut UiState, visual: TrayVisual, tip: &'static str) {
    state.tray_visual = visual;
    state.tray_tip = tip;
    refresh_tray_icon(state);
}

fn update_window_icon(hwnd: HWND, state: &UiState) {
    let _ = unsafe {
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(state.icon.0 as isize)),
        )
    };
    let _ = unsafe {
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(state.icon.0 as isize)),
        )
    };
}

fn hotkey_modifiers(spec: &HotkeySpec) -> HOT_KEY_MODIFIERS {
    let mut modifiers = MOD_NOREPEAT;
    if spec.ctrl {
        modifiers |= MOD_CONTROL;
    }
    if spec.shift {
        modifiers |= MOD_SHIFT;
    }
    if spec.alt {
        modifiers |= MOD_ALT;
    }
    modifiers
}

fn register_hotkeys(state: &mut UiState) {
    state.hotkey_conflicts.clear();
    for spec in domain::unregistered_hotkeys(&state.registered_hotkeys) {
        let modifiers = hotkey_modifiers(spec);
        match unsafe { RegisterHotKey(Some(state.hwnd), spec.id, modifiers, spec.vk) } {
            Ok(()) => state.registered_hotkeys.push(spec.id),
            Err(_) => state.hotkey_conflicts.push(spec.label),
        }
    }
    if !state.hotkey_conflicts.is_empty() && state.recording.is_none() {
        set_text(state.status_label, HOTKEYS_BUSY_HINT);
    }
}

fn recording_tip(delivery: DeliveryMode) -> &'static str {
    match delivery {
        DeliveryMode::LocalOnly => "Screencast2 Recorder - Recording (Local)",
        DeliveryMode::UploadToScreencast2 => "Screencast2 Recorder - Recording (Upload)",
    }
}

fn mode_label(delivery: DeliveryMode) -> &'static str {
    match delivery {
        DeliveryMode::LocalOnly => "Local",
        DeliveryMode::UploadToScreencast2 => "Upload",
    }
}

fn selected_display_index(state: &UiState) -> usize {
    let selected = unsafe { SendMessageW(state.combo, CB_GETCURSEL, None, None) };
    usize::try_from(selected.0).unwrap_or(0)
}

fn set_recording_controls(state: &UiState, recording: bool) {
    for control in [state.combo, state.system_check, state.mic_check] {
        let _ = unsafe { EnableWindow(control, !recording) };
    }
    let _ = unsafe { EnableWindow(state.record_upload_button, !recording) };
    set_text(
        state.record_local_button,
        if recording { "Stop" } else { "Record Local" },
    );
}

fn save_config_status(state: &mut UiState) {
    if let Err(error) = state.config.save() {
        set_text(state.status_label, &format!("Config error: {error}"));
    }
}

fn toggle_system_audio(state: &mut UiState) {
    state.config.system_audio = !state.config.system_audio;
    set_checkbox(state.system_check, state.config.system_audio);
    save_config_status(state);
}

fn toggle_mic_audio(state: &mut UiState) {
    state.config.mic_audio = !state.config.mic_audio;
    set_checkbox(state.mic_check, state.config.mic_audio);
    save_config_status(state);
}

fn toggle_bar_state(state: &mut UiState) {
    if state.bar_visible {
        state.bar_visible = false;
        let _ = unsafe { ShowWindow(state.hwnd, SW_HIDE) };
    } else {
        state.bar_visible = true;
        let _ = unsafe { ShowWindow(state.hwnd, SW_SHOW) };
        let _ = unsafe { SetForegroundWindow(state.hwnd) };
    }
}

fn toggle_bar(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    toggle_bar_state(unsafe { &mut *state });
}

fn temp_png_path(now: u64) -> PathBuf {
    let unique = NEXT_UPLOAD_PNG.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "SC2-upload-{now}-{}-{unique}.png",
        std::process::id()
    ))
}

fn capture_screenshot(kind: ScreenshotKind) -> Result<Option<CapturedImage>, String> {
    match kind {
        ScreenshotKind::FullScreen => screenshot::capture_fullscreen_at_cursor().map(Some),
        ScreenshotKind::WorkArea => screenshot::capture_workarea_at_cursor().map(Some),
        ScreenshotKind::ActiveWindow => screenshot::capture_active_window().map(Some),
        ScreenshotKind::Region => {
            let Some((left, top, width, height)) = screenshot::select_region_overlay()? else {
                return Ok(None);
            };
            screenshot::capture_rect(left, top, width, height).map(Some)
        }
    }
}

fn handle_screenshot(state: &mut UiState, kind: ScreenshotKind, delivery: DeliveryMode) {
    let image = match capture_screenshot(kind) {
        Ok(Some(image)) => image,
        Ok(None) => return,
        Err(error) => {
            set_text(state.status_label, &format!("Screenshot error: {error}"));
            return;
        }
    };
    let now = now_unix_secs();
    match delivery {
        DeliveryMode::LocalOnly => {
            let dir = state.config.resolved_screenshots_dir();
            let filename = upload_proto::sc2_filename("SC2", now, "png");
            let stem = filename.trim_end_matches(".png");
            let path = domain::next_unique_path(&dir, stem, "png");
            if let Err(error) = screenshot::save_png_wic(&image, &path) {
                set_text(state.status_label, &format!("Screenshot error: {error}"));
                return;
            }
            let name = file_name_string(&path);
            match screenshot::copy_image_to_clipboard(&image) {
                Ok(()) => set_text(
                    state.status_label,
                    &format!("Saved: {name} (copied to clipboard)"),
                ),
                Err(error) => set_text(
                    state.status_label,
                    &format!("Saved: {name} (clipboard error: {error})"),
                ),
            }
        }
        DeliveryMode::UploadToScreencast2 => {
            if !state.config.has_upload_secret() {
                set_text(
                    state.status_label,
                    "Upload failed: upload_secret is not configured in Settings (config.toml)",
                );
                return;
            }
            let temp_path = temp_png_path(now);
            if let Err(error) = screenshot::save_png_wic(&image, &temp_path) {
                set_text(state.status_label, &format!("Screenshot error: {error}"));
                return;
            }
            let config = state.config.clone();
            let hwnd_raw = state.hwnd.0 as isize;
            set_text(state.status_label, "Uploading...");
            set_tray_visual(state, TrayVisual::Uploading, UPLOADING_TIP);
            std::thread::spawn(move || {
                let id = upload_proto::generate_id();
                let result = upload::upload_screenshot(&temp_path, &id, &config);
                let _ = std::fs::remove_file(&temp_path);
                let outcome = match result {
                    Ok(response) if response.success && !response.url.is_empty() => UploadOutcome {
                        kind: UploadKind::Screenshot,
                        url: Some(response.url),
                        error: None,
                        path: temp_path,
                    },
                    Ok(response) => UploadOutcome {
                        kind: UploadKind::Screenshot,
                        url: None,
                        error: Some(
                            response
                                .error
                                .unwrap_or_else(|| "upload rejected".to_string()),
                        ),
                        path: temp_path,
                    },
                    Err(error) => UploadOutcome {
                        kind: UploadKind::Screenshot,
                        url: None,
                        error: Some(error),
                        path: temp_path,
                    },
                };
                post_upload_outcome(hwnd_raw, outcome);
            });
        }
    }
}

fn post_upload_outcome(hwnd_raw: isize, outcome: UploadOutcome) {
    let boxed = Box::into_raw(Box::new(outcome));
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let _ = unsafe {
        PostMessageW(
            Some(hwnd),
            WM_UPLOAD_DONE,
            WPARAM(0),
            LPARAM(boxed as isize),
        )
    };
}

fn begin_video_upload(state: &mut UiState, path: PathBuf) {
    let config = state.config.clone();
    let hwnd_raw = state.hwnd.0 as isize;
    let filename = file_name_string(&path);
    let metadata = VideoUploadMetadata {
        filename,
        date_rfc3339: upload_proto::format_rfc3339_utc(now_unix_secs()),
    };
    set_text(state.status_label, "Uploading...");
    set_tray_visual(state, TrayVisual::Uploading, UPLOADING_TIP);
    std::thread::spawn(move || {
        let id = upload_proto::generate_id();
        let result = upload::upload_video(&path, &id, &metadata, &config);
        let outcome = match result {
            Ok(response) if response.success && !response.url.is_empty() => {
                let _ = std::fs::remove_file(&path);
                UploadOutcome {
                    kind: UploadKind::Video,
                    url: Some(response.url),
                    error: None,
                    path,
                }
            }
            Ok(response) => UploadOutcome {
                kind: UploadKind::Video,
                url: None,
                error: Some(
                    response
                        .error
                        .unwrap_or_else(|| "upload rejected".to_string()),
                ),
                path,
            },
            Err(error) => UploadOutcome {
                kind: UploadKind::Video,
                url: None,
                error: Some(error),
                path,
            },
        };
        post_upload_outcome(hwnd_raw, outcome);
    });
}

fn handle_upload_done(state: &mut UiState, lparam: LPARAM) {
    if lparam.0 == 0 {
        return;
    }
    let outcome = unsafe { Box::from_raw(lparam.0 as *mut UploadOutcome) };
    match &outcome.url {
        Some(url) => {
            let _ = screenshot::copy_text_to_clipboard(url);
            let open_target = match outcome.kind {
                UploadKind::Screenshot => upload_proto::screenshot_edit_url(url),
                UploadKind::Video => url.clone(),
            };
            let _ = upload::open_url_in_browser(&open_target);
            set_text(state.status_label, &format!("Uploaded: {url}"));
        }
        None => {
            let error = outcome
                .error
                .clone()
                .unwrap_or_else(|| "upload failed".to_string());
            let message = match outcome.kind {
                UploadKind::Screenshot => format!("Upload failed: {error}"),
                UploadKind::Video => format!(
                    "Upload failed (kept {}): {error}",
                    file_name_string(&outcome.path)
                ),
            };
            set_text(state.status_label, &message);
        }
    }
    let tip = state
        .recording
        .as_ref()
        .map(|active| (TrayVisual::Recording, recording_tip(active.delivery)));
    match tip {
        Some((visual, tip)) => set_tray_visual(state, visual, tip),
        None => set_tray_visual(state, TrayVisual::Idle, READY_TIP),
    }
}

fn start_recording(
    state: &mut UiState,
    target: RecordTarget,
    delivery: DeliveryMode,
    display_index: Option<usize>,
    window_hwnd: Option<HWND>,
) -> Result<(), String> {
    if state.recording.is_some() {
        return Err("already recording".into());
    }
    let audio = AudioConfig::from_flags(state.config.system_audio, state.config.mic_audio);
    let now = now_unix_secs();
    let filename = upload_proto::sc2_filename("SC2", now, "mp4");
    let stem = filename.trim_end_matches(".mp4");
    let output_path = match delivery {
        DeliveryMode::LocalOnly => {
            let dir = state.config.resolved_videos_dir();
            std::fs::create_dir_all(&dir)
                .map_err(|error| format!("create videos folder: {error}"))?;
            domain::next_unique_path(&dir, stem, "mp4")
        }
        DeliveryMode::UploadToScreencast2 => {
            let dir = std::env::temp_dir();
            domain::next_unique_path(&dir, stem, "mp4")
        }
    };

    let (frame_source, config_display_index, captured_window): (
        Box<dyn FrameSource>,
        usize,
        Option<HWND>,
    ) = match target {
        RecordTarget::FullScreen => {
            let capturer = match display_index {
                Some(index) => {
                    let display = state
                        .displays
                        .get(index)
                        .or_else(|| state.displays.first())
                        .cloned()
                        .ok_or_else(|| "no display available".to_string())?;
                    DesktopCapturer::open(&display)?
                }
                None => DesktopCapturer::open_at_cursor()?,
            };
            let source: Box<dyn FrameSource> = Box::new(capturer);
            (source, display_index.unwrap_or(0), None)
        }
        RecordTarget::ActiveWindow => {
            let target_hwnd = match window_hwnd {
                Some(hwnd) => hwnd,
                None => {
                    let foreground = unsafe { GetForegroundWindow() };
                    if foreground.0.is_null() || foreground == state.hwnd {
                        return Err(
                            "no active window to record (focus a target window first)".into()
                        );
                    }
                    foreground
                }
            };
            if target_hwnd.0.is_null() || target_hwnd == state.hwnd {
                return Err("no active window to record (focus a target window first)".into());
            }
            let capturer = DesktopCapturer::open_window(target_hwnd)?;
            let source: Box<dyn FrameSource> = Box::new(capturer);
            (source, 0, Some(target_hwnd))
        }
    };
    let dimensions = frame_source.dimensions();
    let audio_source: Option<Box<dyn AudioSource>> = if audio.has_any() {
        Some(Box::new(WasapiAudioSource::open(audio)?) as Box<dyn AudioSource>)
    } else {
        None
    };
    let fps = state.config.fps;
    let config = CaptureConfig {
        display_index: config_display_index,
        fps,
        video_bitrate: domain::recommended_bitrate(dimensions, fps),
        audio,
        output_path: output_path.clone(),
    };
    let sink: Box<dyn MediaSink> = Box::new(MfEncoder::new());
    let handle = pipeline::start_recording(config, frame_source, audio_source, sink)?;

    state.recording = Some(ActiveRecording {
        handle,
        output_path,
        target,
        delivery,
        display_index,
        window_hwnd: captured_window,
    });
    sound::play_start_chime();
    set_recording_controls(state, true);
    set_text(
        state.status_label,
        &format!("REC ({}) 00:00:00  0.0 MB", mode_label(delivery)),
    );
    set_tray_visual(state, TrayVisual::Recording, recording_tip(delivery));
    Ok(())
}

fn stop_recording(state: &mut UiState) {
    let Some(active) = state.recording.take() else {
        return;
    };
    set_recording_controls(state, false);
    sound::play_stop_chime();
    if let Err(error) = active.handle.stop() {
        set_text(state.status_label, &format!("Error: {error}"));
        set_tray_visual(state, TrayVisual::Idle, READY_TIP);
        return;
    }
    match active.delivery {
        DeliveryMode::LocalOnly => {
            let name = file_name_string(&active.output_path);
            set_text(state.status_label, &format!("Saved: {name}"));
            set_tray_visual(state, TrayVisual::Idle, READY_TIP);
            super::open_folder_selecting(&active.output_path);
        }
        DeliveryMode::UploadToScreencast2 => {
            begin_video_upload(state, active.output_path);
        }
    }
}

fn discard_recording(state: &mut UiState) {
    let Some(active) = state.recording.take() else {
        return;
    };
    set_recording_controls(state, false);
    let _ = active.handle.stop();
    let name = file_name_string(&active.output_path);
    let _ = std::fs::remove_file(&active.output_path);
    sound::play_stop_chime();
    set_text(state.status_label, &format!("Discarded: {name}"));
    set_tray_visual(state, TrayVisual::Idle, READY_TIP);
}

fn restart_recording(state: &mut UiState) {
    let Some(active) = state.recording.take() else {
        return;
    };
    let ActiveRecording {
        handle,
        output_path,
        target,
        delivery,
        display_index,
        window_hwnd,
    } = active;
    set_recording_controls(state, false);
    let _ = handle.stop();
    let _ = std::fs::remove_file(&output_path);
    if let Err(error) = start_recording(state, target, delivery, display_index, window_hwnd) {
        set_text(state.status_label, &format!("Error: {error}"));
        set_tray_visual(state, TrayVisual::Idle, READY_TIP);
    }
}

fn handle_record(
    state: &mut UiState,
    target: RecordTarget,
    delivery: DeliveryMode,
    display_index: Option<usize>,
) {
    if state.recording.is_some() {
        stop_recording(state);
        return;
    }
    if let Err(error) = start_recording(state, target, delivery, display_index, None) {
        set_text(state.status_label, &format!("Error: {error}"));
        set_tray_visual(state, TrayVisual::Idle, READY_TIP);
    }
}

fn update_live_status(state: &mut UiState) {
    if !state.hotkey_conflicts.is_empty() {
        state.hotkey_retry_ticks = state.hotkey_retry_ticks.wrapping_add(1);
        if state.hotkey_retry_ticks >= 8 {
            state.hotkey_retry_ticks = 0;
            register_hotkeys(state);
            if state.hotkey_conflicts.is_empty() && state.recording.is_none() {
                set_text(state.status_label, READY_HINT);
            }
        }
    }
    let (label, status) = {
        let Some(active) = state.recording.as_ref() else {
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
        (
            state.status_label,
            format!(
                "REC ({}) {hours:02}:{minutes:02}:{seconds:02}  {megabytes:.1} MB",
                mode_label(active.delivery)
            ),
        )
    };
    set_text(label, &status);
}

fn dispatch_menu_command(state: &mut UiState, command: u32) {
    match command {
        MENU_SHOT_UPLOAD_FULL => handle_screenshot(
            state,
            ScreenshotKind::FullScreen,
            DeliveryMode::UploadToScreencast2,
        ),
        MENU_SHOT_UPLOAD_WORKAREA => handle_screenshot(
            state,
            ScreenshotKind::WorkArea,
            DeliveryMode::UploadToScreencast2,
        ),
        MENU_SHOT_UPLOAD_REGION => handle_screenshot(
            state,
            ScreenshotKind::Region,
            DeliveryMode::UploadToScreencast2,
        ),
        MENU_SHOT_UPLOAD_WINDOW => handle_screenshot(
            state,
            ScreenshotKind::ActiveWindow,
            DeliveryMode::UploadToScreencast2,
        ),
        MENU_SHOT_LOCAL_FULL => {
            handle_screenshot(state, ScreenshotKind::FullScreen, DeliveryMode::LocalOnly)
        }
        MENU_SHOT_LOCAL_WORKAREA => {
            handle_screenshot(state, ScreenshotKind::WorkArea, DeliveryMode::LocalOnly)
        }
        MENU_SHOT_LOCAL_REGION => {
            handle_screenshot(state, ScreenshotKind::Region, DeliveryMode::LocalOnly)
        }
        MENU_SHOT_LOCAL_WINDOW => {
            handle_screenshot(state, ScreenshotKind::ActiveWindow, DeliveryMode::LocalOnly)
        }
        MENU_REC_UPLOAD_FULL => handle_record(
            state,
            RecordTarget::FullScreen,
            DeliveryMode::UploadToScreencast2,
            None,
        ),
        MENU_REC_UPLOAD_WINDOW => handle_record(
            state,
            RecordTarget::ActiveWindow,
            DeliveryMode::UploadToScreencast2,
            None,
        ),
        MENU_REC_LOCAL_FULL => handle_record(
            state,
            RecordTarget::FullScreen,
            DeliveryMode::LocalOnly,
            None,
        ),
        MENU_REC_LOCAL_WINDOW => handle_record(
            state,
            RecordTarget::ActiveWindow,
            DeliveryMode::LocalOnly,
            None,
        ),
        MENU_DISCARD => discard_recording(state),
        MENU_RESTART => restart_recording(state),
        MENU_TOGGLE_SYSTEM => toggle_system_audio(state),
        MENU_TOGGLE_MIC => toggle_mic_audio(state),
        MENU_TOGGLE_BAR => toggle_bar_state(state),
        MENU_OPEN_VIDEOS => super::open_folder_selecting(&state.config.resolved_videos_dir()),
        MENU_OPEN_SCREENSHOTS => {
            super::open_folder_selecting(&state.config.resolved_screenshots_dir())
        }
        MENU_OPEN_ADMIN => {
            let _ = upload::open_url_in_browser("https://screencast2.com/admin");
        }
        MENU_OPEN_SETTINGS => super::open_in_notepad(&AppConfig::config_path()),
        MENU_QUIT => {
            let _ =
                unsafe { PostMessageW(Some(state.hwnd), WM_EXIT_REQUEST, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

fn append_item(menu: HMENU, flags: MENU_ITEM_FLAGS, id: u32, label: &str) {
    let wide = super::to_wide_null(label);
    let _ = unsafe { AppendMenuW(menu, flags, id as usize, PCWSTR(wide.as_ptr())) };
}

fn append_separator(menu: HMENU) {
    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
}

fn show_tray_menu(hwnd: HWND) {
    let state_pointer = state_ptr(hwnd);
    if state_pointer.is_null() {
        return;
    }
    let (recording, system_audio, mic_audio, conflicts) = {
        let state = unsafe { &*state_pointer };
        (
            state.recording.is_some(),
            state.config.system_audio,
            state.config.mic_audio,
            state.hotkey_conflicts.clone(),
        )
    };
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };

    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_UPLOAD_FULL,
        "Screenshot Full -> Upload (Ctrl+Alt+S)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_UPLOAD_WORKAREA,
        "Screenshot No Taskbar -> Upload (Ctrl+Alt+D)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_UPLOAD_REGION,
        "Screenshot Region -> Upload (Ctrl+Alt+A)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_UPLOAD_WINDOW,
        "Screenshot Window -> Upload (Ctrl+Alt+W)",
    );
    append_separator(menu);

    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_LOCAL_FULL,
        "Screenshot Full -> Local + Clipboard (Ctrl+Shift+Alt+S)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_LOCAL_WORKAREA,
        "Screenshot No Taskbar -> Local + Clipboard (Ctrl+Shift+Alt+D)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_LOCAL_REGION,
        "Screenshot Region -> Local + Clipboard (Ctrl+Shift+Alt+A)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_SHOT_LOCAL_WINDOW,
        "Screenshot Window -> Local + Clipboard (Ctrl+Shift+Alt+W)",
    );
    append_separator(menu);

    append_item(
        menu,
        MF_STRING,
        MENU_REC_UPLOAD_FULL,
        "Start/Stop Recording Full -> Upload (Ctrl+Alt+R)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_REC_UPLOAD_WINDOW,
        "Start/Stop Recording Window -> Upload (Ctrl+Alt+T)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_REC_LOCAL_FULL,
        "Start/Stop Recording Full -> Private Local (Ctrl+Shift+Alt+R)",
    );
    append_item(
        menu,
        MF_STRING,
        MENU_REC_LOCAL_WINDOW,
        "Start/Stop Recording Window -> Private Local (Ctrl+Shift+Alt+Y)",
    );
    if recording {
        append_item(menu, MF_STRING, MENU_DISCARD, "Discard Recording (Delete)");
        append_item(menu, MF_STRING, MENU_RESTART, "Restart Recording");
    }
    append_separator(menu);

    let system_flags = if system_audio {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let mic_flags = if mic_audio {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    append_item(menu, system_flags, MENU_TOGGLE_SYSTEM, "Computer Audio");
    append_item(menu, mic_flags, MENU_TOGGLE_MIC, "Microphone");
    append_separator(menu);

    append_item(menu, MF_STRING, MENU_TOGGLE_BAR, "Show/Hide Control Bar");
    append_item(menu, MF_STRING, MENU_OPEN_VIDEOS, "Open Recordings Folder");
    append_item(
        menu,
        MF_STRING,
        MENU_OPEN_SCREENSHOTS,
        "Open Screenshots Folder",
    );
    append_item(menu, MF_STRING, MENU_OPEN_ADMIN, "Screencast2 Admin");
    append_item(
        menu,
        MF_STRING,
        MENU_OPEN_SETTINGS,
        "Settings (config.toml)",
    );
    for label in &conflicts {
        append_item(
            menu,
            MF_STRING | MF_GRAYED | MF_DISABLED,
            0,
            &format!("! Hotkey busy: {label}"),
        );
    }
    append_separator(menu);
    append_item(menu, MF_STRING, MENU_QUIT, "Quit");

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

    dispatch_menu_command(unsafe { &mut *state_pointer }, command.0 as u32);
}

fn handle_hotkey(state: &mut UiState, id: i32) {
    let Some(spec) = domain::HOTKEY_SPECS.iter().find(|spec| spec.id == id) else {
        return;
    };
    match spec.action {
        HotkeyAction::Screenshot { kind, delivery } => {
            handle_screenshot(state, kind, delivery);
        }
        HotkeyAction::Record { target, delivery } => {
            handle_record(state, target, delivery, None);
        }
    }
}

fn handle_command(state: &mut UiState, id: usize) {
    match id {
        ID_RECORD_LOCAL => {
            let display_index = selected_display_index(state);
            handle_record(
                state,
                RecordTarget::FullScreen,
                DeliveryMode::LocalOnly,
                Some(display_index),
            );
        }
        ID_RECORD_UPLOAD => {
            let display_index = selected_display_index(state);
            handle_record(
                state,
                RecordTarget::FullScreen,
                DeliveryMode::UploadToScreencast2,
                Some(display_index),
            );
        }
        ID_SYSTEM => {
            let checked =
                unsafe { SendMessageW(state.system_check, BM_GETCHECK, None, None) }.0 != 0;
            state.config.system_audio = checked;
            save_config_status(state);
        }
        ID_MIC => {
            let checked = unsafe { SendMessageW(state.mic_check, BM_GETCHECK, None, None) }.0 != 0;
            state.config.mic_audio = checked;
            save_config_status(state);
        }
        ID_FOLDER => super::open_folder_selecting(&state.config.resolved_videos_dir()),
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
            let id = wparam.0 & 0xFFFF;
            let state = state_ptr(hwnd);
            if !state.is_null() {
                handle_command(unsafe { &mut *state }, id);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                handle_hotkey(unsafe { &mut *state }, wparam.0 as i32);
            }
            LRESULT(0)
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
            if event == WM_LBUTTONUP {
                toggle_bar(hwnd);
            } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_THEME_CHANGED => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let state = unsafe { &mut *state };
                refresh_tray_icon(state);
                update_window_icon(hwnd, state);
            }
            LRESULT(0)
        }
        WM_UPLOAD_DONE => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                handle_upload_done(unsafe { &mut *state }, lparam);
            }
            LRESULT(0)
        }
        WM_EXIT_REQUEST => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let state = unsafe { &mut *state };
                if state.recording.is_some() {
                    stop_recording(state);
                }
            }
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_CLOSE => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let state = unsafe { &mut *state };
                state.bar_visible = false;
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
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
                remove_tray_icon(&mut state);
                for id in &state.registered_hotkeys {
                    let _ = unsafe { UnregisterHotKey(Some(hwnd), *id) };
                }
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
