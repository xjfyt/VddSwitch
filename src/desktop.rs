#![windows_subsystem = "windows"]

#[cfg(not(windows))]
compile_error!(
    "The VddSwitch desktop app currently requires Windows. Use --no-default-features --lib to test the shared switching policy."
);

#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
fn main() {
    windows_app::run();
}
