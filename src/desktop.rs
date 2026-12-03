#![windows_subsystem = "windows"]

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod session;
#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
fn main() {
    windows_app::run();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() -> std::process::ExitCode {
    if let Err(error) = session::run() {
        eprintln!("VddSwitch: {error:#}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn main() {
    compile_error!("VddSwitch is available on Windows, macOS and Linux.");
}
