//! Install the bundled root-enumerated display device from the elevated setup process.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
    ptr::{null, null_mut},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    System::{
        SystemInformation,
        Threading::{GetCurrentProcess, IsWow64Process2},
    },
};

use crate::{
    display::{DriverMissing, DriverRestart, Vdd},
    runtime::check_plain,
    wide,
};

#[cfg(target_arch = "aarch64")]
const MACHINE: u16 = SystemInformation::IMAGE_FILE_MACHINE_ARM64;
#[cfg(target_arch = "x86_64")]
const MACHINE: u16 = SystemInformation::IMAGE_FILE_MACHINE_AMD64;

macro_rules! payload {
    ($name:literal) => {{
        #[cfg(target_arch = "aarch64")]
        let bytes = include_bytes!(concat!("../packaging/mttvdd/arm64/", $name));
        #[cfg(target_arch = "x86_64")]
        let bytes = include_bytes!(concat!("../packaging/mttvdd/x64/", $name));
        bytes.as_slice()
    }};
}

fn check(ok: i32, action: &str) -> Result<()> {
    if ok == 0 {
        return Err(io::Error::last_os_error()).context(action.to_owned());
    }
    Ok(())
}

fn prepare_files(root: &Path, settings_dir: &Path) -> Result<()> {
    for path in [root, settings_dir] {
        if let Err(error) = fs::create_dir(path)
            && error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error).with_context(|| format!("无法创建 {}", path.display()));
        }
        check_plain(path)?;
        ensure!(path.is_dir(), "目录不可用 {}", path.display());
    }
    for (name, data) in [
        ("MttVDD.inf", payload!("MttVDD.inf")),
        ("MttVDD.dll", payload!("MttVDD.dll")),
        ("mttvdd.cat", payload!("mttvdd.cat")),
        (
            "LICENSE",
            include_bytes!("../packaging/mttvdd/LICENSE").as_slice(),
        ),
    ] {
        let file = root.join(name);
        if file.exists() {
            check_plain(&file)?;
        }
        crate::config::atomic_write_bytes(&file, data)?;
    }
    // This upstream driver looks for its configuration at a fixed path.
    let settings = settings_dir.join("vdd_settings.xml");
    match File::create_new(&settings) {
        Ok(mut file) => file.write_all(payload!("vdd_settings.xml"))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => check_plain(&settings)?,
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

struct DeviceList(HDEVINFO);

impl Drop for DeviceList {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn register_device(inf: &Path) -> Result<bool> {
    // Stage before creating the root device so Windows can bind it on first start.
    let mut stage_reboot = 0;
    check(
        unsafe { DiInstallDriverW(null_mut(), wide(inf).as_ptr(), 0, &mut stage_reboot) },
        "Windows 未能预安装内置 MttVDD 驱动",
    )?;
    let class = GUID_DEVCLASS_DISPLAY;
    let handle = unsafe { SetupDiCreateDeviceInfoList(&class, null_mut()) };
    check((handle != -1).into(), "创建显示设备列表失败")?;
    let list = DeviceList(handle);
    let mut data = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    let name = wide("MttVDD");
    // SPDRP_HARDWAREID is REG_MULTI_SZ, with a second terminating NUL.
    let hardware = wide("Root\\MttVDD\0");
    let mut reboot = 0;
    unsafe {
        check(
            SetupDiCreateDeviceInfoW(
                list.0,
                name.as_ptr(),
                &class,
                null(),
                null_mut(),
                DICD_GENERATE_ID,
                &mut data,
            ),
            "创建虚拟显示设备失败",
        )?;
        check(
            SetupDiSetDeviceRegistryPropertyW(
                list.0,
                &mut data,
                SPDRP_HARDWAREID,
                hardware.as_ptr().cast(),
                size_of_val(hardware.as_slice()) as u32,
            ),
            "写入 MttVDD 硬件 ID 失败",
        )?;
        check(
            SetupDiCallClassInstaller(DIF_REGISTERDEVICE, list.0, &data),
            "注册 MttVDD 失败",
        )?;
        // Only bind the newly registered node, using the best matching staged driver.
        if DiInstallDevice(null_mut(), list.0, &data, null(), 0, &mut reboot) == 0 {
            let error = io::Error::last_os_error();
            if SetupDiCallClassInstaller(DIF_REMOVE, list.0, &data) == 0 {
                let cleanup = io::Error::last_os_error();
                anyhow::bail!("绑定驱动失败（{error}），移除新设备失败（{cleanup}）");
            }
            return Err(error).context("Windows 未能安装内置 MttVDD 驱动");
        }
    }
    Ok(stage_reboot != 0 || reboot != 0)
}

// Windows can request a restart even when the display device is already usable.
fn installation_result(state: Result<bool>, restart_requested: bool) -> Result<bool> {
    match state {
        Ok(_) => Ok(restart_requested),
        Err(error) if error.is::<DriverRestart>() => Ok(true),
        Err(error) if restart_requested && error.is::<DriverMissing>() => Ok(true),
        Err(error) => Err(error),
    }
}

pub(crate) fn ensure_installed(root: &Path) -> Result<bool> {
    match Vdd::locate() {
        Ok(device) => return installation_result(device.enabled(), false),
        Err(error) if error.is::<DriverMissing>() => {}
        Err(error) => return Err(error),
    }

    let (mut process, mut native) = (0, 0);
    check(
        unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) },
        "无法识别系统架构",
    )?;
    ensure!(
        native == MACHINE,
        "请运行与 Windows 架构匹配的 VddSwitch（x64 或 ARM64）。"
    );
    let staging = root.join("driver");
    prepare_files(&staging, Path::new(r"C:\VirtualDisplayDriver"))?;
    let restart_requested = register_device(&staging.join("MttVDD.inf"))?;

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let result = Vdd::locate().and_then(|device| device.enabled());
        if result.is_ok() || Instant::now() >= deadline {
            return installation_result(result, restart_requested).context("等待虚拟显示驱动就绪");
        }
        sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_requests_allow_service_setup_without_masking_driver_errors() {
        assert!(!installation_result(Ok(true), false).unwrap());
        assert!(!installation_result(Ok(false), false).unwrap());
        assert!(installation_result(Ok(true), true).unwrap());
        assert!(installation_result(Err(DriverRestart.into()), false).unwrap());
        assert!(installation_result(Err(DriverMissing.into()), true).unwrap());
        assert!(installation_result(Err(DriverMissing.into()), false).is_err());
        assert!(installation_result(Err(anyhow::anyhow!("ambiguous")), true).is_err());
    }

    #[test]
    fn offline_payload_has_the_native_display_driver_and_preserves_settings() {
        let root = std::env::temp_dir().join(format!("vdd-payload-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let staging = root.join("driver");
        let settings = root.join("settings");
        prepare_files(&staging, &settings).unwrap();
        let dll = fs::read(staging.join("MttVDD.dll")).unwrap();
        let pe = u32::from_le_bytes(dll[60..64].try_into().unwrap()) as usize;
        assert_eq!(&dll[pe..pe + 4], b"PE\0\0");
        assert_eq!(&dll[pe + 4..pe + 6], &MACHINE.to_le_bytes());
        let xml = settings.join("vdd_settings.xml");
        assert!(
            fs::read_to_string(&xml)
                .unwrap()
                .contains("<count>1</count>")
        );
        fs::write(&xml, "custom").unwrap();
        prepare_files(&staging, &settings).unwrap();
        assert_eq!(fs::read_to_string(xml).unwrap(), "custom");
        fs::remove_dir_all(root).unwrap();
    }
}
