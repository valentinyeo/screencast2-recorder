use windows::Win32::Foundation::{ERROR_SUCCESS, HKEY, HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET,
    REG_VALUE_TYPE, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, LoadIconW, PostMessageW,
};
use windows::core::PCWSTR;

const IDLE_DARK: &[u8] = include_bytes!("../../assets/tray-idle-dark.png");
const IDLE_WHITE: &[u8] = include_bytes!("../../assets/tray-idle-white.png");
const RECORDING_DARK: &[u8] = include_bytes!("../../assets/tray-recording-dark.png");
const RECORDING_WHITE: &[u8] = include_bytes!("../../assets/tray-recording-white.png");
const UPLOADING_DARK: &[u8] = include_bytes!("../../assets/tray-uploading-dark.png");
const UPLOADING_WHITE: &[u8] = include_bytes!("../../assets/tray-uploading-white.png");

const PERSONALIZE_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const LIGHT_THEME_VALUE: &str = "SystemUsesLightTheme";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVisual {
    Idle,
    Recording,
    Uploading,
}

pub fn tray_icon_for(visual: TrayVisual, light_taskbar: bool) -> Result<HICON, String> {
    let bytes = match (visual, light_taskbar) {
        (TrayVisual::Idle, true) => IDLE_DARK,
        (TrayVisual::Idle, false) => IDLE_WHITE,
        (TrayVisual::Recording, true) => RECORDING_DARK,
        (TrayVisual::Recording, false) => RECORDING_WHITE,
        (TrayVisual::Uploading, true) => UPLOADING_DARK,
        (TrayVisual::Uploading, false) => UPLOADING_WHITE,
    };

    match unsafe { CreateIconFromResourceEx(bytes, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR) } {
        Ok(icon) => Ok(icon),
        Err(_) => unsafe { LoadIconW(None, IDI_APPLICATION) }
            .map_err(|error| format!("LoadIconW fallback failed: {error}")),
    }
}

pub fn is_light_taskbar() -> bool {
    let subkey = super::to_wide_null(PERSONALIZE_SUBKEY);
    let value_name = super::to_wide_null(LIGHT_THEME_VALUE);
    unsafe {
        let mut hkey = HKEY::default();
        let open = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut hkey,
        );
        if open != ERROR_SUCCESS {
            return false;
        }

        let mut value_type = REG_VALUE_TYPE::default();
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let query = RegQueryValueExW(
            hkey,
            PCWSTR(value_name.as_ptr()),
            None,
            Some(&mut value_type),
            Some((&mut value as *mut u32).cast::<u8>()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);

        query == ERROR_SUCCESS
            && value_type == REG_DWORD
            && size == std::mem::size_of::<u32>() as u32
            && value == 1
    }
}

pub fn spawn_theme_watcher(hwnd_raw: isize, wm_theme_changed: u32) {
    std::thread::spawn(move || {
        let subkey = super::to_wide_null(PERSONALIZE_SUBKEY);
        loop {
            unsafe {
                let mut hkey = HKEY::default();
                let open = RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey.as_ptr()),
                    None,
                    KEY_NOTIFY,
                    &mut hkey,
                );
                if open != ERROR_SUCCESS {
                    return;
                }
                let notify = RegNotifyChangeKeyValue(
                    hkey,
                    false,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    None,
                    false,
                );
                let _ = RegCloseKey(hkey);
                if notify != ERROR_SUCCESS {
                    return;
                }
                let posted = PostMessageW(
                    Some(HWND(hwnd_raw as *mut core::ffi::c_void)),
                    wm_theme_changed,
                    WPARAM(0),
                    LPARAM(0),
                );
                if posted.is_err() {
                    return;
                }
            }
        }
    });
}
