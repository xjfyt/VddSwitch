#[cfg(windows)]
use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

pub mod config;
pub const LICENSE: &str = include_str!("../LICENSE");
#[cfg(windows)]
pub mod display;
#[cfg(windows)]
mod driver;
#[cfg(windows)]
pub mod power;
#[cfg(windows)]
pub mod runtime;

#[cfg(windows)]
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
