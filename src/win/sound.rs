use windows::Win32::System::Diagnostics::Debug::Beep;

pub fn play_start_chime() {
    std::thread::spawn(|| {
        let _ = unsafe { Beep(650, 80) };
    });
}

pub fn play_stop_chime() {
    std::thread::spawn(|| {
        let _ = unsafe { Beep(550, 80) };
    });
}
