#![allow(unsafe_code)]

pub mod audio;
pub mod capture;
pub mod display;
pub mod encoder;
pub mod icons;
pub mod screenshot;
pub mod sound;
pub mod ui;
pub mod upload;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

pub struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    pub fn init_mta() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self { uninitialize: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                uninitialize: false,
            })
        } else {
            Err(format!("CoInitializeEx failed: {hr:?}"))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    static THREAD_COM: RefCell<Option<ComGuard>> = const { RefCell::new(None) };
}

pub(crate) fn ensure_thread_mta() -> Result<(), String> {
    THREAD_COM.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(ComGuard::init_mta()?);
        }
        Ok(())
    })
}

pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn attach_parent_console() {
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn open_in_notepad(path: &Path) {
    let _ = Command::new("notepad.exe").arg(path).spawn();
}

pub fn open_folder_selecting(path: &Path) {
    if path.is_file() {
        let argument = format!("/select,\"{}\"", path.display());
        let _ = Command::new("explorer.exe").arg(argument).spawn();
        return;
    }

    let folder = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let _ = std::fs::create_dir_all(&folder);
    let _ = Command::new("explorer.exe").arg(&folder).spawn();
}
