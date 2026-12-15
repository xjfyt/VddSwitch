use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Display::*},
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID, RECT},
    Graphics::Gdi::{
        DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
        MONITORINFOEXW,
    },
    System::Registry::REG_MULTI_SZ,
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
};

use crate::{
    config::{Detection, Observation, RemoteOutput, Signal, install_dir},
    wide,
};

#[derive(Debug, Serialize)]
pub struct Monitor {
    pub name: String,
    pub id: String,
    pub signal: Signal,
    pub evidence: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Probe {
    pub signal: Signal,
    pub remote: Option<RemoteOutput>,
    pub monitors: Vec<Monitor>,
}

impl Probe {
    pub fn observation(&self) -> Observation {
        if self.monitors.is_empty() && self.remote.is_none() {
            return Observation::headless();
        }
        Observation {
            signal: self.signal,
            remote: self.remote,
            console_readable: true,
            empty_desktop: false,
        }
    }
}

fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(wide.split(|&c| c == 0).next().unwrap_or(&[]))
}

fn active_paths() -> Result<Vec<DISPLAYCONFIG_PATH_INFO>> {
    let flags = QDC_ONLY_ACTIVE_PATHS;
    for _ in 0..4 {
        let (mut paths, mut modes) = (0, 0);
        let code = unsafe { GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) };
        ensure!(code == 0, "GetDisplayConfigBufferSizes: {code}");
        if paths == 0 {
            return Ok(Vec::new());
        }
        let mut path_list = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_list = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let code = unsafe {
            QueryDisplayConfig(
                flags,
                &mut paths,
                path_list.as_mut_ptr(),
                &mut modes,
                mode_list.as_mut_ptr(),
                null_mut(),
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        ensure!(code == 0, "QueryDisplayConfig: {code}");
        path_list.truncate(paths as usize);
        return Ok(path_list);
    }
    bail!("Display topology changed during sampling")
}

fn header(kind: i32, bytes: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: bytes as u32,
        adapterId: adapter,
        id,
    }
}

fn target_name(path: &DISPLAYCONFIG_PATH_INFO) -> Result<(String, String)> {
    let target = path.targetInfo;
    let mut info = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
            target.adapterId,
            target.id,
        ),
        ..Default::default()
    };
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    ensure!(code == 0, "DisplayConfigGetDeviceInfo target: {code}");
    Ok((
        text(&info.monitorFriendlyDeviceName),
        text(&info.monitorDevicePath),
    ))
}

fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let source = path.sourceInfo;
    let mut info = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
            source.adapterId,
            source.id,
        ),
        ..Default::default()
    };
    (unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } == 0)
        .then(|| text(&info.viewGdiDeviceName))
}

fn adapter_name(adapter: LUID) -> String {
    let mut info = DISPLAYCONFIG_ADAPTER_NAME {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            size_of::<DISPLAYCONFIG_ADAPTER_NAME>(),
            adapter,
            0,
        ),
        ..Default::default()
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } == 0 {
        text(&info.adapterDevicePath)
    } else {
        String::new()
    }
}

struct Adapter {
    identity: String,
    own: bool,
}

fn desktop_adapters() -> HashMap<String, Adapter> {
    let mut adapters = HashMap::new();
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe { EnumDisplayDevicesW(null(), index, &mut device, 0) } == 0 {
            break;
        }
        let name = text(&device.DeviceString);
        adapters.insert(
            text(&device.DeviceName),
            Adapter {
                identity: format!("{name} {}", text(&device.DeviceID)),
                own: name.eq_ignore_ascii_case("Virtual Display Driver"),
            },
        );
    }
    adapters
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputKind {
    Own,
    Remote(RemoteOutput),
    Internal,
    External,
}

fn output_kind(identity: &str, technology: i32) -> OutputKind {
    if ["#MTT1337#", "#MTTVDD#", r"\MTTVDD\", "VDD BY MTT"]
        .iter()
        .any(|token| identity.contains(token))
    {
        return OutputKind::Own;
    }
    if identity.contains("GAMEVIEWER") {
        return OutputKind::Remote(RemoteOutput::Uu);
    }
    if identity.contains("ORAYIDD") || identity.contains("SUNLOGIN") {
        return OutputKind::Remote(RemoteOutput::Sunlogin);
    }
    if identity.contains("RDPIDD") || identity.contains("MICROSOFT REMOTE DISPLAY") {
        return OutputKind::Remote(RemoteOutput::Rdp);
    }
    if matches!(
        technology,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST
    ) || identity.contains("#MS_0001#")
    {
        return OutputKind::Remote(RemoteOutput::Other);
    }
    if matches!(
        technology,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
    ) {
        return OutputKind::Internal;
    }
    OutputKind::External
}

fn internal_state(available: bool, lid_closed: Option<bool>) -> (Signal, &'static str) {
    if lid_closed == Some(true) {
        (Signal::Off, "lid-closed")
    } else if available {
        (Signal::On, "internal-active")
    } else {
        (Signal::Off, "disconnected")
    }
}

unsafe extern "system" fn monitor_handle(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    param: isize,
) -> i32 {
    let map = unsafe { &mut *(param as *mut HashMap<String, HMONITOR>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } != 0 {
        map.insert(text(&info.szDevice), monitor);
    }
    1
}

fn handles() -> Result<HashMap<String, HMONITOR>> {
    let mut map: HashMap<String, HMONITOR> = HashMap::new();
    let address = (&mut map as *mut HashMap<String, HMONITOR>) as isize;
    if unsafe { EnumDisplayMonitors(null_mut(), null(), Some(monitor_handle), address) } == 0 {
        return Err(std::io::Error::last_os_error()).context("EnumDisplayMonitors");
    }
    Ok(map)
}

struct MonitorHandles(Vec<PHYSICAL_MONITOR>);

impl Drop for MonitorHandles {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitors(self.0.len() as u32, self.0.as_ptr());
        }
    }
}

fn read_ddc(handle: HMONITOR, allow_no_reply: bool) -> (Signal, &'static str) {
    let mut count = 0;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count) } == 0
        || count == 0
        || count > 16
    {
        return (Signal::Unknown, "no-ddc-handle");
    }
    let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
    if unsafe { GetPhysicalMonitorsFromHMONITOR(handle, count, monitors.as_mut_ptr()) } == 0 {
        return (Signal::Unknown, "no-ddc-handle");
    }
    let monitors = MonitorHandles(monitors);
    let mut no_reply = false;
    let mut unsupported = false;
    let signals = monitors.0.iter().map(|monitor| {
        let mut value = 0;
        let received = unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                monitor.hPhysicalMonitor,
                0xD6,
                null_mut(),
                &mut value,
                null_mut(),
            )
        };
        match (received, value) {
            (0, _) => {
                no_reply = true;
                if allow_no_reply {
                    Signal::Off
                } else {
                    Signal::Unknown
                }
            }
            (_, 1) => Signal::On,
            (_, 2..=5) => Signal::Off,
            _ => {
                unsupported = true;
                Signal::Unknown
            }
        }
    });
    let signal = Signal::of(signals);
    let evidence = match (no_reply, unsupported) {
        (true, _) => "ddc-no-reply",
        (_, true) => "ddc-unrecognized",
        _ => "ddc-power",
    };
    (signal, evidence)
}

pub fn is_remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

pub fn probe(detection: Detection, lid_closed: Option<bool>) -> Result<Probe> {
    ensure!(
        !is_remote_session(),
        "当前是 Windows 远程桌面会话，请在本机控制台检测实体屏。"
    );
    let paths = active_paths()?;
    let adapters = desktop_adapters();
    let handles = if detection == Detection::Connection || paths.is_empty() {
        HashMap::new()
    } else {
        handles()?
    };
    let mut monitors = Vec::new();
    let mut remote = None;
    for path in paths {
        let technology = path.targetInfo.outputTechnology;
        let (name, id) = target_name(&path).unwrap_or_default();
        let source = source_name(&path);
        let adapter = source.as_ref().and_then(|name| adapters.get(name));
        if adapter.is_some_and(|value| value.own) {
            continue;
        }
        let identity = format!(
            "{name} {id} {} {}",
            adapter_name(path.targetInfo.adapterId),
            adapter.map_or("", |value| value.identity.as_str())
        )
        .to_uppercase();
        let kind = output_kind(&identity, technology);
        let available = path.targetInfo.targetAvailable != 0;
        match kind {
            OutputKind::Own => continue,
            OutputKind::Remote(provider) => {
                // Windows can leave a removed target on an active path for a short time.
                if available
                    && !identity.trim().is_empty()
                    && (remote.is_none() || remote == Some(RemoteOutput::Other))
                {
                    remote = Some(provider);
                }
                continue;
            }
            _ => {}
        }
        let (signal, evidence) = if kind == OutputKind::Internal {
            internal_state(available, lid_closed)
        } else if !available {
            (Signal::Off, "disconnected")
        } else if id.is_empty() {
            (Signal::Unknown, "unidentified")
        } else if detection == Detection::Connection {
            (Signal::On, "connected")
        } else {
            source
                .and_then(|source| handles.get(&source).copied())
                .map(|handle| read_ddc(handle, detection == Detection::NoReplyOff))
                .unwrap_or((Signal::Unknown, "no-ddc-handle"))
        };
        let name = if name.is_empty() {
            if kind == OutputKind::Internal {
                "笔记本内屏".into()
            } else {
                "显示器".into()
            }
        } else {
            name
        };
        monitors.push(Monitor {
            name,
            id,
            signal,
            evidence,
        });
    }
    let signal = Signal::of(monitors.iter().map(|monitor| monitor.signal));
    Ok(Probe {
        signal,
        remote,
        monitors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_local_driver_names_without_hiding_usb_physical_monitors() {
        let virtual_output = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL;
        assert_eq!(
            output_kind("GAMEVIEWER VIRTUAL DISPLAY ADAPTER", virtual_output),
            OutputKind::Remote(RemoteOutput::Uu)
        );
        assert_eq!(
            output_kind(r"ROOT\ORAYIDDDRIVER", DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI),
            OutputKind::Remote(RemoteOutput::Sunlogin)
        );
        assert_eq!(
            output_kind(r"DISPLAY#MTT1337#ID VIRTUAL DISPLAY DRIVER", virtual_output),
            OutputKind::Own
        );
        assert_eq!(
            output_kind("USB DOCK", DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED),
            OutputKind::External
        );
    }

    #[test]
    fn closing_lid_only_disables_an_embedded_panel() {
        assert_eq!(
            output_kind(
                "BUILT IN",
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            ),
            OutputKind::Internal
        );
        assert_eq!(internal_state(true, Some(true)).0, Signal::Off);
        assert_eq!(internal_state(true, Some(false)).0, Signal::On);
        assert_eq!(internal_state(false, None).0, Signal::Off);
    }

    #[test]
    fn hardware_id_matches_only_the_upstream_mttvdd_ids() {
        let list = |value: &str| value.encode_utf16().collect::<Vec<_>>();
        assert!(is_mtt_hardware(&list("ROOT\\mttvdd\0MttVDD\0\0")));
        assert!(is_mtt_hardware(&list("MttVDD\0\0")));
        assert!(!is_mtt_hardware(&list(
            "ROOT\\OrayIddDriver\0ROOT\\MttVDD2\0\0"
        )));
    }
}

pub struct Vdd {
    node: u32,
    pub instance_id: String,
}

#[derive(Debug)]
pub struct DriverMissing;

impl std::fmt::Display for DriverMissing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("未找到 MttVDD。请在主界面点击「一键安装并启用」。")
    }
}

impl std::error::Error for DriverMissing {}

#[derive(Debug)]
pub struct DriverRestart;

impl std::fmt::Display for DriverRestart {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Windows 需要重启才能启用 MttVDD（设备代码 14）。")
    }
}

impl std::error::Error for DriverRestart {}

fn is_mtt_hardware(ids: &[u16]) -> bool {
    ids.split(|&c| c == 0)
        .take_while(|id| !id.is_empty())
        .map(String::from_utf16_lossy)
        .any(|id| id.eq_ignore_ascii_case(r"ROOT\MTTVDD") || id.eq_ignore_ascii_case("MTTVDD"))
}

fn is_mtt_node(node: u32) -> Result<bool> {
    let mut len = 0;
    let size = unsafe {
        CM_Get_DevNode_Registry_PropertyW(
            node,
            CM_DRP_HARDWAREID,
            null_mut(),
            null_mut(),
            &mut len,
            0,
        )
    };
    if matches!(
        size,
        CR_NO_SUCH_VALUE | CR_NO_SUCH_DEVNODE | CR_INVALID_DEVNODE
    ) {
        return Ok(false);
    }
    ensure!(
        matches!(size, CR_SUCCESS | CR_BUFFER_SMALL),
        "读取硬件 ID 长度失败（0x{size:X}）"
    );
    if len == 0 {
        return Ok(false);
    }
    let mut ids = vec![0u16; (len as usize).div_ceil(size_of::<u16>())];
    let mut kind = 0;
    let code = unsafe {
        CM_Get_DevNode_Registry_PropertyW(
            node,
            CM_DRP_HARDWAREID,
            &mut kind,
            ids.as_mut_ptr().cast(),
            &mut len,
            0,
        )
    };
    if matches!(
        code,
        CR_NO_SUCH_VALUE | CR_NO_SUCH_DEVNODE | CR_INVALID_DEVNODE
    ) {
        return Ok(false);
    }
    ensure!(code == CR_SUCCESS, "读取硬件 ID 失败（0x{code:X}）");
    Ok(kind == REG_MULTI_SZ && is_mtt_hardware(&ids[..(len as usize / size_of::<u16>())]))
}

fn present_display_ids() -> Result<Vec<u16>> {
    let class = wide("{4d36e968-e325-11ce-bfc1-08002be10318}");
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    for _ in 0..3 {
        let mut len = 0;
        let code = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, class.as_ptr(), flags) };
        ensure!(code == CR_SUCCESS, "读取显示适配器数量失败（0x{code:X}）");
        let mut ids = vec![0u16; len.max(1) as usize];
        let code =
            unsafe { CM_Get_Device_ID_ListW(class.as_ptr(), ids.as_mut_ptr(), len.max(1), flags) };
        if code == CR_BUFFER_SMALL {
            continue;
        }
        ensure!(code == CR_SUCCESS, "枚举显示适配器失败（0x{code:X}）");
        return Ok(ids);
    }
    bail!("显示适配器列表正在变化，请重新检测")
}

impl Vdd {
    pub fn locate() -> Result<Self> {
        let ids = present_display_ids()?;
        let mut candidates = Vec::new();
        for id in ids.split(|&c| c == 0).take_while(|id| !id.is_empty()) {
            let instance_id = String::from_utf16_lossy(id);
            let mut node = 0;
            let code = unsafe {
                CM_Locate_DevNodeW(
                    &mut node,
                    wide(&instance_id).as_ptr(),
                    CM_LOCATE_DEVNODE_NORMAL,
                )
            };
            if matches!(code, CR_NO_SUCH_DEVNODE | CR_INVALID_DEVNODE) {
                continue;
            }
            ensure!(code == CR_SUCCESS, "读取显示适配器失败（0x{code:X}）");
            if is_mtt_node(node)? {
                candidates.push(Self { node, instance_id });
            }
        }
        if candidates.len() == 1 {
            return Ok(candidates.pop().unwrap());
        }
        if candidates.is_empty() {
            return Err(DriverMissing.into());
        }
        let program_files = install_dir()?;
        let receipt = program_files
            .parent()
            .context("Invalid Program Files path")?
            .join("CodexDesktopContinuity")
            .join("driver-instance.txt");
        let recorded = fs::read_to_string(receipt).unwrap_or_default();
        let recorded = recorded.trim().trim_start_matches('\u{feff}');
        candidates
            .into_iter()
            .find(|candidate| candidate.instance_id.eq_ignore_ascii_case(recorded))
            .context("发现多个 MttVDD 设备，无法确定要控制哪一个。请先保留一个 MttVDD 设备")
    }

    pub fn enabled(&self) -> Result<bool> {
        let (mut flags, mut problem) = (0, 0);
        let code = unsafe { CM_Get_DevNode_Status(&mut flags, &mut problem, self.node, 0) };
        ensure!(
            code == CR_SUCCESS,
            "读取虚拟屏状态失败（Configuration Manager 0x{code:X}）"
        );
        if problem == CM_PROB_NEED_RESTART {
            return Err(DriverRestart.into());
        }
        if problem == CM_PROB_DISABLED {
            return Ok(false);
        }
        ensure!(
            flags & DN_STARTED != 0 && flags & DN_HAS_PROBLEM == 0,
            "MttVDD 未正常启动（设备问题代码 {problem}）。请在设备管理器中检查驱动。"
        );
        Ok(true)
    }

    pub fn set(&self, enabled: bool) -> Result<()> {
        if self.enabled()? == enabled {
            return Ok(());
        }
        let code = unsafe {
            if enabled {
                CM_Enable_DevNode(self.node, 0)
            } else {
                CM_Disable_DevNode(self.node, CM_DISABLE_UI_NOT_OK)
            }
        };
        ensure!(
            code == CR_SUCCESS,
            "Change VDD state: Configuration Manager 0x{code:X}"
        );
        Ok(())
    }
}
