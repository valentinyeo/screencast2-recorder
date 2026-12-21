use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let icon_path = manifest_dir.join("assets").join("app.ico");
    if !icon_path.is_file() {
        return;
    }

    let rc_path = out_dir.join("app.rc");
    let res_path = out_dir.join("app.res");
    let icon_for_rc = icon_path.to_string_lossy().replace('\\', "/");
    let rc_text = format!("1 ICON \"{icon_for_rc}\"\n");
    if std::fs::write(&rc_path, rc_text).is_err() {
        return;
    }

    if compile_resource(&rc_path, &res_path) {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}

fn compile_resource(rc_path: &Path, res_path: &Path) -> bool {
    let mut attempts: Vec<(OsString, Vec<OsString>)> = vec![
        (
            OsString::from("rc.exe"),
            vec![
                OsString::from("/nologo"),
                OsString::from("/fo"),
                res_path.as_os_str().to_os_string(),
                rc_path.as_os_str().to_os_string(),
            ],
        ),
        (
            OsString::from("llvm-rc"),
            vec![
                OsString::from("/fo"),
                res_path.as_os_str().to_os_string(),
                rc_path.as_os_str().to_os_string(),
            ],
        ),
        (
            OsString::from("windres"),
            vec![
                OsString::from("-O"),
                OsString::from("coff"),
                OsString::from("-o"),
                res_path.as_os_str().to_os_string(),
                rc_path.as_os_str().to_os_string(),
            ],
        ),
    ];

    if let Some(kit_rc) = find_windows_kit_rc() {
        attempts.insert(
            0,
            (
                kit_rc.into_os_string(),
                vec![
                    OsString::from("/nologo"),
                    OsString::from("/fo"),
                    res_path.as_os_str().to_os_string(),
                    rc_path.as_os_str().to_os_string(),
                ],
            ),
        );
    }

    for (program, args) in attempts {
        let _ = std::fs::remove_file(res_path);
        let status = Command::new(&program).args(&args).status();
        if matches!(status, Ok(status) if status.success()) && res_path.is_file() {
            return true;
        }
    }
    false
}

fn find_windows_kit_rc() -> Option<PathBuf> {
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_root).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions.reverse();

    for version in versions {
        for arch in ["x64", "x86", "arm64"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
