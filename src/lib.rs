use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

pub mod config;
pub mod display;
pub mod power;
pub mod runtime;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
