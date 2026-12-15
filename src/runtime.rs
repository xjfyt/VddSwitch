use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    ffi::c_void,
    fs,
    os::windows::fs::MetadataExt,
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_service::{
    service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::{
        RemoteDesktop::{
            WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW, WTSActive, WTSClientProtocolType,
            WTSEnumerateSessionsW, WTSFreeMemory, WTSGetActiveConsoleSessionId,
            WTSQuerySessionInformationW, WTSQueryUserToken,
        },
        Threading::{
            CREATE_NO_WINDOW, CreateProcessAsUserW, GetExitCodeProcess, PROCESS_INFORMATION,
            STARTUPINFOW, TerminateProcess, WaitForSingleObject,
        },
    },
};

use crate::{
    config::{
        AGENT, CONFIG, Controller, Detection, Mode, Observation, RemoteOutput, SERVICE, STATE,
        Settings, Signal, Status, atomic_write, atomic_write_bytes, install_dir, read_settings,
        read_status, unix_time,
    },
    display::{DriverRestart, Vdd},
    power::LidNotification,
    wide,
};

const MARKER: &str = "owner.txt";
const MARKER_VALUE: &str = "VddSwitch Service 1\n";
const UNREADABLE_CONSOLE_CODE: u32 = 56;
const HEADLESS_CONSOLE_CODE: u32 = 57;

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub fn probe_code(sample: Observation) -> i32 {
    if sample.empty_desktop {
        return HEADLESS_CONSOLE_CODE as i32;
    }
    if !sample.console_readable && sample.remote.is_none() {
        return UNREADABLE_CONSOLE_CODE as i32;
    }
    let signal = match sample.signal {
        Signal::On => 41,
        Signal::Off => 42,
        Signal::Unknown => 43,
    };
    let provider = match sample.remote {
        None => 0,
        Some(RemoteOutput::Uu) => 1,
        Some(RemoteOutput::Sunlogin) => 2,
        Some(RemoteOutput::Other) => 3,
        Some(RemoteOutput::Rdp) => 4,
    };
    signal + 3 * provider
}

fn probe_result(code: u32) -> Result<Observation> {
    if code == HEADLESS_CONSOLE_CODE {
        return Ok(Observation::headless());
    }
    if code == UNREADABLE_CONSOLE_CODE {
        return Ok(Observation::unavailable());
    }
    ensure!(
        (41..=55).contains(&code),
        "Monitor probe failed (exit {code})"
    );
    let code = code - 41;
    let signal = [Signal::On, Signal::Off, Signal::Unknown][code as usize % 3];
    let remote = [
        None,
        Some(RemoteOutput::Uu),
        Some(RemoteOutput::Sunlogin),
        Some(RemoteOutput::Other),
        Some(RemoteOutput::Rdp),
    ][code as usize / 3];
    Ok(Observation {
        signal,
        remote,
        console_readable: true,
        empty_desktop: false,
    })
}

struct WtsMemory(*mut c_void);

impl Drop for WtsMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WTSFreeMemory(self.0);
            }
        }
    }
}

fn protocol(session: u32) -> Option<u16> {
    let mut pointer = null_mut();
    let mut bytes = 0;
    let ok = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            session,
            WTSClientProtocolType,
            &mut pointer,
            &mut bytes,
        )
    };
    let memory = WtsMemory(pointer.cast());
    if ok == 0 || memory.0.is_null() || bytes < size_of::<u16>() as u32 {
        return None;
    }
    Some(unsafe { memory.0.cast::<u16>().read_unaligned() })
}

fn active_rdp_without_console() -> bool {
    let mut pointer = null_mut::<WTS_SESSION_INFOW>();
    let mut count = 0;
    let ok =
        unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut pointer, &mut count) };
    let memory = WtsMemory(pointer.cast());
    if ok == 0 || memory.0.is_null() || count == 0 {
        return false;
    }
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    let sessions = unsafe { std::slice::from_raw_parts(pointer, count as usize) };
    let mut remote = false;
    for s in sessions
        .iter()
        .filter(|s| s.State == WTSActive && s.SessionId != 0)
    {
        let kind = protocol(s.SessionId);
        if s.SessionId == console && kind != Some(2) {
            return false;
        }
        remote |= kind == Some(2);
    }
    remote
}

fn console_probe(
    exe: &Path,
    detection: Detection,
    lid_closed: Option<bool>,
    prefer_remote: bool,
) -> Result<Observation> {
    if prefer_remote && active_rdp_without_console() {
        return Ok(Observation {
            remote: Some(RemoteOutput::Rdp),
            ..Observation::unavailable()
        });
    }
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    ensure!(session != u32::MAX, "No active Windows console session");
    let mut token = OwnedHandle(null_mut());
    if unsafe { WTSQueryUserToken(session, &mut token.0) } == 0 {
        return Err(std::io::Error::last_os_error()).context("Get logged-on console user");
    }
    let lid = match lid_closed {
        Some(true) => "lid-closed",
        Some(false) => "lid-open",
        None => "lid-unknown",
    };
    let mut command = wide(format!(
        "\"{}\" --probe-code {} {lid}",
        exe.display(),
        detection.arg()
    ));
    let executable = wide(exe);
    let directory = wide(exe.parent().context("Missing service directory")?);
    let mut desktop = wide(r"winsta0\default");
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessAsUserW(
            token.0,
            executable.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW,
            null(),
            directory.as_ptr(),
            &startup,
            &mut info,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Start monitor probe in the console session");
    }
    let _thread = OwnedHandle(info.hThread);
    let process = OwnedHandle(info.hProcess);
    let wait = unsafe { WaitForSingleObject(process.0, 6_000) };
    if wait != WAIT_OBJECT_0 {
        unsafe {
            TerminateProcess(process.0, 1);
        }
        anyhow::bail!("Monitor probe did not complete (0x{wait:X})");
    }
    let mut code = 0;
    if unsafe { GetExitCodeProcess(process.0, &mut code) } == 0 {
        return Err(std::io::Error::last_os_error()).context("Read monitor probe result");
    }
    ensure!(
        session == unsafe { WTSGetActiveConsoleSessionId() },
        "The console session changed during the probe"
    );
    if prefer_remote && active_rdp_without_console() {
        return Ok(Observation {
            remote: Some(RemoteOutput::Rdp),
            ..Observation::unavailable()
        });
    }
    probe_result(code)
}

fn service_status(handle: &ServiceStatusHandle, state: ServiceState, error: u32) -> Result<()> {
    let (controls, checkpoint, wait_hint) = match state {
        ServiceState::Running => (
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            0,
            Duration::ZERO,
        ),
        ServiceState::StopPending => (ServiceControlAccept::empty(), 1, Duration::from_secs(10)),
        _ => (ServiceControlAccept::empty(), 0, Duration::ZERO),
    };
    handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: controls,
        exit_code: ServiceExitCode::Win32(error),
        checkpoint,
        wait_hint,
        process_id: None,
    })?;
    Ok(())
}

pub fn run_service() -> Result<()> {
    let (stop, receiver) = mpsc::channel();
    let handle = service_control_handler::register(SERVICE, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    service_status(&handle, ServiceState::Running, 0)?;
    let result = service_loop(receiver);
    let _ = service_status(&handle, ServiceState::StopPending, 0);
    let _ = service_status(
        &handle,
        ServiceState::Stopped,
        if result.is_ok() { 0 } else { 1 },
    );
    result
}

fn service_loop(receiver: mpsc::Receiver<()>) -> Result<()> {
    let exe = std::env::current_exe()?;
    let root = install_dir()?;
    ensure!(
        exe == root.join(AGENT),
        "SCM service must execute the protected installed copy"
    );
    ensure_owned(&root)?;

    let path = root.join(STATE);
    let mut controller = Controller::default();
    let mut owns_disable = read_status(&root).is_ok_and(|state| state.owns_disable);
    let lid = LidNotification::register();
    loop {
        if receiver.try_recv().is_ok() {
            break;
        }
        let configured = read_settings(&root);
        let mut status = Status {
            unix_time: unix_time(),
            ..Default::default()
        };
        let settings = match configured {
            Ok(value) => value,
            Err(error) => {
                status.note = format!("{error:#}");
                Settings {
                    mode: Mode::On,
                    ..Default::default()
                }
            }
        };
        let lid_closed = lid.closed();
        let sample =
            match console_probe(&exe, settings.detection, lid_closed, settings.prefer_remote) {
                Ok(sample) => sample,
                Err(error) => {
                    status.note = format!("{error:#}");
                    Observation::unavailable()
                }
            };
        status.signal = Some(sample.signal);
        status.remote = sample.remote;
        status.lid_closed = lid_closed;
        if receiver.try_recv().is_ok() {
            break;
        }
        if lid.closed() != lid_closed || read_settings(&root).is_ok_and(|latest| latest != settings)
        {
            continue;
        }
        status.applied = Some(settings);
        let request = controller
            .request(settings, sample, Instant::now())
            .or_else(|| (owns_disable && settings.mode == Mode::Observe).then_some(true));
        match Vdd::locate() {
            Ok(vdd) => {
                if let Some(enable) = request {
                    if !enable && !owns_disable && vdd.enabled().ok() == Some(true) {
                        // Journal ownership before disabling so a restarted service can restore it.
                        status.owns_disable = true;
                        atomic_write(&path, &status)?;
                        owns_disable = true;
                    }
                    if enable || owns_disable {
                        match vdd.set(enable) {
                            Ok(()) if enable => owns_disable = false,
                            Ok(()) => {}
                            Err(error) => status.note = format!("{error:#}"),
                        }
                    }
                }
                match vdd.enabled() {
                    Ok(enabled) => status.vdd_enabled = Some(enabled),
                    Err(error) => status.note = format!("{error:#}"),
                }
            }
            Err(error) => status.note = format!("{error:#}"),
        }
        status.owns_disable = owns_disable;
        let _ = atomic_write(&path, &status);
        let poll = if controller.needs_fast_probe() {
            1
        } else {
            settings.poll_seconds
        };
        if wait_for_sample(&receiver, &root, settings, poll, &lid, lid_closed) {
            break;
        }
    }
    let mut status = Status {
        unix_time: unix_time(),
        owns_disable,
        ..Default::default()
    };
    if owns_disable {
        let vdd = Vdd::locate()?;
        vdd.set(true)?;
        status.vdd_enabled = Some(true);
        status.owns_disable = false;
    }
    atomic_write(&path, &status)?;
    Ok(())
}

fn wait_for_sample(
    receiver: &mpsc::Receiver<()>,
    root: &Path,
    settings: Settings,
    poll_seconds: u64,
    lid: &LidNotification,
    lid_closed: Option<bool>,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(poll_seconds);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match receiver.recv_timeout(remaining.min(Duration::from_millis(300))) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if lid.closed() != lid_closed
                    || read_settings(root).is_ok_and(|latest| latest != settings)
                {
                    break;
                }
            }
            _ => return true,
        }
    }
    false
}

pub(crate) fn check_plain(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Unsafe install path: {}",
        path.display()
    );
    Ok(())
}

fn ensure_owned(root: &Path) -> Result<()> {
    check_plain(root)?;
    check_plain(&root.join(MARKER))?;
    ensure!(
        fs::read_to_string(root.join(MARKER))? == MARKER_VALUE,
        "Existing Program Files folder belongs to another installation"
    );
    for name in [AGENT, CONFIG, STATE, "setup.lock"] {
        let file = root.join(name);
        if file.exists() {
            check_plain(&file)?;
        }
    }
    Ok(())
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager> {
    Ok(ServiceManager::local_computer(None::<&str>, access)?)
}

pub fn service_state() -> Result<Option<ServiceState>> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    match manager.open_service(SERVICE, ServiceAccess::QUERY_STATUS) {
        Ok(service) => Ok(Some(service.query_status()?.current_state)),
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

fn open_owned(manager: &ServiceManager, root: &Path, access: ServiceAccess) -> Result<Service> {
    ensure_owned(root)?;
    let service = manager.open_service(SERVICE, access | ServiceAccess::QUERY_CONFIG)?;
    let info = service.query_config()?;
    let command_line = info.executable_path.as_os_str().to_string_lossy();
    let expected_path = root.join(AGENT);
    let expected = format!("\"{}\" --service", expected_path.display());
    ensure!(
        command_line.eq_ignore_ascii_case(&expected),
        "Unexpected existing Windows service command: {command_line}"
    );
    Ok(service)
}

fn prepare_install_dir() -> Result<std::path::PathBuf> {
    let root = install_dir()?;
    if root.exists() {
        ensure_owned(&root)?;
    } else {
        fs::create_dir(&root).context("Create protected service folder in Program Files")?;
        fs::write(root.join(MARKER), MARKER_VALUE)?;
    }
    Ok(root)
}

fn lock_setup(root: &Path) -> Result<fs::File> {
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("setup.lock"))?;
    lock.try_lock()
        .context("已有安装任务正在运行，请稍后重试")?;
    Ok(lock)
}

/// Returns whether Windows requested a restart after service setup succeeded.
pub fn setup(settings: Settings) -> Result<bool> {
    let settings = settings.validate()?;
    let root = prepare_install_dir()?;
    let _lock = lock_setup(&root)?;
    let installed = service_state()?.is_some();
    if installed {
        open_owned(
            &manager(ServiceManagerAccess::CONNECT)?,
            &root,
            ServiceAccess::QUERY_STATUS,
        )?;
    }
    let restart_requested = crate::driver::ensure_installed(&root)?;
    if installed {
        save(settings)?;
        change_service("start")?;
        let service = open_owned(
            &manager(ServiceManagerAccess::CONNECT)?,
            &root,
            ServiceAccess::QUERY_STATUS,
        )?;
        wait_for_state(&service, ServiceState::Running)?;
    } else {
        create_service(&root, settings)?;
    }
    Ok(restart_requested)
}

pub fn register(settings: Settings) -> Result<()> {
    let settings = settings.validate()?;
    if let Err(error) = Vdd::locate()?.enabled()
        && !error.is::<DriverRestart>()
    {
        return Err(error);
    }
    let root = prepare_install_dir()?;
    let _lock = lock_setup(&root)?;
    create_service(&root, settings)
}

fn create_service(root: &Path, settings: Settings) -> Result<()> {
    let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    ensure!(
        service_state()?.is_none(),
        "The service is already installed"
    );
    let source = std::env::current_exe()?;
    let executable = root.join(AGENT);
    if source != executable {
        atomic_write_bytes(&executable, &fs::read(&source)?)
            .context("Copy the service executable to Program Files")?;
    }
    atomic_write(&root.join(CONFIG), &settings)?;
    let info = ServiceInfo {
        name: SERVICE.into(),
        display_name: "VddSwitch — Virtual Display Switch".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: executable,
        launch_arguments: vec![OsString::from("--service")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let service = manager.create_service(
        &info,
        ServiceAccess::START
            | ServiceAccess::CHANGE_CONFIG
            | ServiceAccess::DELETE
            | ServiceAccess::QUERY_STATUS,
    )?;
    let start = || -> Result<()> {
        service.set_description(
            "Switches the MttVDD device based on physical displays in the active console session.",
        )?;
        service.update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            }]),
        })?;
        service.set_failure_actions_on_non_crash_failures(true)?;
        service.start::<&str>(&[])?;
        Ok(())
    };
    if let Err(error) = start() {
        let _ = service.delete();
        return Err(error);
    }
    wait_for_state(&service, ServiceState::Running)
}

pub fn save(settings: Settings) -> Result<()> {
    let settings = settings.validate()?;
    let root = install_dir()?;
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let service = open_owned(
        &manager,
        &root,
        ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP,
    )?;
    upgrade_if_needed(&service, &root)?;
    atomic_write(&root.join(CONFIG), &settings)
}

fn upgrade_if_needed(service: &Service, root: &Path) -> Result<()> {
    // Keep the existing SCM command line. Both the UI and service now use identical executable bytes.
    let installed = root.join(AGENT);
    let source = std::env::current_exe()?;
    if installed.eq(&source) {
        return Ok(());
    }
    let previous = fs::read(&installed)?;
    let next = fs::read(source)?;
    if previous == next {
        return Ok(());
    }
    let state = service.query_status()?.current_state;
    ensure!(
        matches!(state, ServiceState::Running | ServiceState::Stopped),
        "Windows service is starting or stopping; please retry"
    );
    let running = state == ServiceState::Running;
    if running {
        stop_and_wait(service)?;
    }
    let mut replaced = false;
    let upgrade = (|| -> Result<()> {
        atomic_write_bytes(&installed, &next)?;
        replaced = true;
        if running {
            service.start::<&str>(&[])?;
            wait_for_state(service, ServiceState::Running)?;
        }
        Ok(())
    })();
    if let Err(error) = upgrade {
        let rollback = (|| -> Result<()> {
            if replaced {
                stop_and_wait(service)?;
                atomic_write_bytes(&installed, &previous)?;
            }
            if running {
                service.start::<&str>(&[])?;
                wait_for_state(service, ServiceState::Running)?;
            }
            Ok(())
        })();
        if let Err(rollback_error) = rollback {
            anyhow::bail!("Service update failed: {error:#}. Rollback failed: {rollback_error:#}");
        }
        return Err(error).context("更新 Windows 服务失败，已恢复旧版本");
    }
    Ok(())
}

pub fn restore() -> Result<()> {
    if service_state()?.is_some() {
        let root = install_dir()?;
        let settings = read_settings(&root).unwrap_or_default();
        save(Settings {
            mode: Mode::On,
            ..settings
        })?;
    }
    Vdd::locate()?.set(true)
}

pub fn close_virtual_display() -> Result<()> {
    ensure!(
        service_state()? == Some(ServiceState::Running),
        "请先启动后台服务。实体屏断开时需要它恢复虚拟屏。"
    );
    let root = install_dir()?;
    let previous = read_settings(&root)?;
    let lid = read_status(&root).ok().and_then(|status| status.lid_closed);
    let sample = crate::display::probe(previous.detection, lid)?;
    let has_replacement = |signal: Signal, remote: Option<RemoteOutput>| {
        signal == Signal::On
            || (previous.prefer_remote && remote.is_some_and(|output| output != RemoteOutput::Rdp))
    };
    ensure!(
        has_replacement(sample.signal, sample.remote),
        "当前没有检测到可用的实体屏或远程画面。"
    );
    let settings = Settings {
        mode: Mode::Off,
        ..previous
    };
    save(settings)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let error = loop {
        if let Ok(status) = read_status(&root)
            && status.applied == Some(settings)
        {
            if !has_replacement(status.signal.unwrap_or(Signal::Unknown), status.remote) {
                break "关闭前已失去可用的接替画面，虚拟屏保留开启。".into();
            }
            if status.vdd_enabled == Some(false) {
                return Ok(());
            }
            if !status.note.is_empty() {
                break status.note;
            }
        }
        if Instant::now() >= deadline {
            break "后台服务未能在预期时间内关闭虚拟屏。".into();
        }
        sleep(Duration::from_millis(200));
    };
    // Restore the previous intent on a failed manual action, unless another caller changed it.
    if read_settings(&root).is_ok_and(|latest| latest == settings) && previous != settings {
        save(previous)?;
    }
    anyhow::bail!("{error}")
}

fn wait_for_state(service: &Service, expected: ServiceState) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while service.query_status()?.current_state != expected {
        ensure!(
            Instant::now() < deadline,
            "Windows service did not reach {expected:?}"
        );
        sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn stop_and_wait(service: &Service) -> Result<()> {
    let state = service.query_status()?.current_state;
    if !matches!(state, ServiceState::Stopped | ServiceState::StopPending) {
        service.stop()?;
    }
    wait_for_state(service, ServiceState::Stopped)
}

pub fn change_service(command: &str) -> Result<()> {
    let root = install_dir()?;
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    if command == "start" {
        let service = open_owned(
            &manager,
            &root,
            ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP,
        )?;
        upgrade_if_needed(&service, &root)?;
        if service.query_status()?.current_state == ServiceState::Stopped {
            service.start::<&str>(&[])?;
        }
        return Ok(());
    }
    let mut access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP;
    if command == "remove" {
        access |= ServiceAccess::DELETE;
    }
    let service = open_owned(&manager, &root, access)?;
    stop_and_wait(&service)?;
    if read_status(&root).is_ok_and(|state| state.owns_disable) {
        Vdd::locate()?.set(true)?;
        atomic_write(
            &root.join(STATE),
            &Status {
                unix_time: unix_time(),
                vdd_enabled: Some(true),
                ..Default::default()
            },
        )?;
    }
    if command == "remove" {
        service.delete()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Probe;

    #[test]
    fn empty_desktop_survives_console_probe_transport() {
        let mut probe = Probe {
            signal: Signal::Off,
            remote: None,
            monitors: vec![],
        };
        let sample = probe_result(probe_code(probe.observation()) as u32).unwrap();
        assert_eq!(sample, Observation::headless());
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let mut controller = Controller::default();
        let now = Instant::now();
        assert_eq!(controller.request(settings, sample, now), Some(true));
        probe.remote = Some(RemoteOutput::Uu);
        let remote = probe_result(probe_code(probe.observation()) as u32).unwrap();
        assert!(!remote.empty_desktop);
        assert_eq!(controller.request(settings, remote, now), None);
        assert_eq!(
            controller.request(settings, remote, now + Duration::from_secs(2)),
            Some(false)
        );
        assert_eq!(
            controller.request(settings, sample, now + Duration::from_secs(3)),
            Some(true)
        );
    }
}
