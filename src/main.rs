//! Runs the Rust application directly on the machine's native backend.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    env_logger::init();
    // Keep the overlay's capped tick loop accurate when display-frame wakes
    // are delayed by a busy fullscreen game.
    #[cfg(target_os = "windows")]
    unsafe {
        windows_sys::Win32::Media::timeBeginPeriod(1);
    }
    platform::run_app(
        platform::AppSource::Rust(
            platform::Root::of::<nsh_app_keyoverlay::App>()
                .capabilities_json(nsh_app_keyoverlay::CAPABILITIES_JSON),
        ),
        platform::AppOptions {
            title: "KeyOverlay".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "com.example.keyoverlay".to_owned(),
            size: (240, 700),
            single_instance: true,
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "Run this binary on macOS, Windows or Linux; use the TSX entry with nsh run for iOS and Android."
);
