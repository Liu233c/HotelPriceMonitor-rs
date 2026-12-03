use crate::core::settings;
use std::path::Path;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};

#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(
        lpsz_command: PCWSTR,
        lpsz_return_string: *mut u16,
        cch_return: u32,
        hwnd_callback: windows::Win32::Foundation::HWND,
    ) -> u32;
}

pub fn play_alert_sound() {
    let path = settings::get().alert_sound_path;
    if path.is_empty() || !Path::new(&path).exists() {
        return;
    }
    std::thread::spawn(move || {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".wav") {
            let w = HSTRING::from(&path);
            unsafe {
                let _ = PlaySoundW(PCWSTR(w.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
            }
        } else {
            unsafe {
                let close = HSTRING::from("close hpm_alert");
                let _ = mciSendStringW(
                    PCWSTR(close.as_ptr()),
                    std::ptr::null_mut(),
                    0,
                    windows::Win32::Foundation::HWND::default(),
                );
                let open = HSTRING::from(format!("open \"{}\" alias hpm_alert", path));
                if mciSendStringW(
                    PCWSTR(open.as_ptr()),
                    std::ptr::null_mut(),
                    0,
                    windows::Win32::Foundation::HWND::default(),
                ) == 0
                {
                    let play = HSTRING::from("play hpm_alert from 0");
                    let _ = mciSendStringW(
                        PCWSTR(play.as_ptr()),
                        std::ptr::null_mut(),
                        0,
                        windows::Win32::Foundation::HWND::default(),
                    );
                }
            }
        }
    });
}
