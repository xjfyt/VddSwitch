use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath},
};

use super::{Settings, Status};
use crate::wide;

pub const SERVICE: &str = "VddSwitch";
pub const AGENT: &str = "VddSwitchService.exe";
pub const CONFIG: &str = "settings.json";
pub const STATE: &str = "status.json";

pub fn install_dir() -> Result<PathBuf> {
    let mut ptr = null_mut();
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut ptr) };
    ensure!(
        result >= 0 && !ptr.is_null(),
        "Unable to locate Program Files (0x{result:08X})"
    );
    let len = unsafe { (0..).take_while(|&i| *ptr.add(i) != 0).count() };
    let s = unsafe { OsString::from_wide(std::slice::from_raw_parts(ptr, len)) };
    unsafe { CoTaskMemFree(ptr.cast()) };
    Ok(PathBuf::from(s).join("VddSwitch"))
}

pub fn read_settings(root: &Path) -> Result<Settings> {
    let data = fs::read(root.join(CONFIG)).context("Unable to read service settings")?;
    serde_json::from_slice::<Settings>(&data)?.validate()
}

pub fn read_status(root: &Path) -> Result<Status> {
    Ok(serde_json::from_slice(&fs::read(root.join(STATE))?)?)
}

pub fn atomic_write(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_write_bytes(path, &serde_json::to_vec_pretty(value)?)
}

pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, data).with_context(|| format!("Write {}", temp.display()))?;
    if unsafe {
        MoveFileExW(
            wide(&temp).as_ptr(),
            wide(path).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        let error = std::io::Error::last_os_error();
        let _ = fs::remove_file(temp);
        return Err(error).context("Replace state file");
    }
    Ok(())
}
