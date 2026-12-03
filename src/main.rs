#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code)]

mod core;
mod ctrip;
mod push;
mod tray;
mod ui;
mod webview;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let mutex_name = HSTRING::from("Local\\HotelPriceMonitor_Rust_SingleInstance");
    let _mutex_guard = unsafe { CreateMutexW(None, true, &mutex_name) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let cls = HSTRING::from("HotelPriceMonitorRustWnd");
        unsafe {
            if let Ok(hwnd) = FindWindowW(&cls, PCWSTR::null()) {
                if !hwnd.is_invalid() {
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            CoUninitialize();
        }
        return;
    }

    core::settings::init();
    core::i18n::set_language(&core::settings::get().language);
    ctrip::session::load();
    core::stores::load_watched_rooms();

    std::panic::set_hook(Box::new(|info| {
        core::logger::error(&format!("Unhandled panic: {info}"));
    }));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("Failed to initialize Tokio runtime");

    if let Err(err) = ui::window::MainWindow::run(rt.handle().clone()) {
        core::logger::error(&format!("MainWindow exited with error: {err:?}"));
    }

    unsafe {
        CoUninitialize();
    }
}
