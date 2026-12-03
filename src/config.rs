use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath},
};

use crate::wide;

pub const SERVICE: &str = "VddSwitch";
pub const AGENT: &str = "VddSwitchService.exe";
pub const CONFIG: &str = "settings.json";
pub const STATE: &str = "status.json";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Observe,
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Detection {
    #[default]
    Ddc,
    Connection,
    NoReplyOff,
}

impl Detection {
    pub fn arg(self) -> &'static str {
        match self {
            Self::Ddc => "ddc",
            Self::Connection => "connection",
            Self::NoReplyOff => "no-reply-off",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "ddc" => Ok(Self::Ddc),
            "connection" => Ok(Self::Connection),
            "no-reply-off" => Ok(Self::NoReplyOff),
            _ => bail!("Unknown detection mode"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    On,
    Off,
    Unknown,
}

impl Signal {
    pub fn of(monitors: impl IntoIterator<Item = Self>) -> Self {
        monitors
            .into_iter()
            .fold(Self::Off, |summary, signal| match (summary, signal) {
                (Self::On, _) | (_, Self::On) => Self::On,
                (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
                _ => Self::Off,
            })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteOutput {
    Uu,
    Sunlogin,
    Other,
    Rdp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub signal: Signal,
    pub remote: Option<RemoteOutput>,
    pub console_readable: bool,
}

impl Observation {
    pub fn unavailable() -> Self {
        Self {
            signal: Signal::Unknown,
            remote: None,
            console_readable: false,
        }
    }
}

impl From<Signal> for Observation {
    fn from(signal: Signal) -> Self {
        Self {
            signal,
            remote: None,
            console_readable: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub detection: Detection,
    pub poll_seconds: u64,
    pub enable_seconds: u64,
    pub disable_seconds: u64,
    pub prefer_remote: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Observe,
            detection: Detection::Ddc,
            poll_seconds: 3,
            enable_seconds: 2,
            disable_seconds: 8,
            prefer_remote: true,
        }
    }
}

impl Settings {
    pub fn validate(self) -> Result<Self> {
        ensure!(
            (2..=60).contains(&self.poll_seconds),
            "Poll interval must be 2–60 seconds"
        );
        ensure!(
            self.enable_seconds <= 60,
            "Enable delay must be 0–60 seconds"
        );
        ensure!(
            (2..=120).contains(&self.disable_seconds),
            "Disable delay must be 2–120 seconds"
        );
        Ok(self)
    }

    pub fn encode(self) -> String {
        let mode = match self.mode {
            Mode::Observe => "observe",
            Mode::Auto => "auto",
            Mode::On => "on",
            Mode::Off => "off",
        };
        format!(
            "{mode} {} {} {} {} {}",
            self.detection.arg(),
            self.poll_seconds,
            self.enable_seconds,
            self.disable_seconds,
            if self.prefer_remote {
                "prefer-remote"
            } else {
                "physical-only"
            }
        )
    }

    pub fn from_args(args: &[String]) -> Result<Self> {
        let [mode, detection, poll, enable, disable, preference @ ..] = args else {
            bail!("Expected mode, detection, poll, enable and disable");
        };
        Self {
            mode: match mode.as_str() {
                "observe" => Mode::Observe,
                "auto" => Mode::Auto,
                "on" => Mode::On,
                "off" => Mode::Off,
                _ => bail!("Unknown operating mode"),
            },
            detection: Detection::parse(detection)?,
            poll_seconds: poll.parse()?,
            enable_seconds: enable.parse()?,
            disable_seconds: disable.parse()?,
            prefer_remote: match preference {
                [] => true,
                [flag] if flag == "prefer-remote" => true,
                [flag] if flag == "physical-only" => false,
                _ => bail!("Invalid remote preference"),
            },
        }
        .validate()
    }
}

#[derive(Default)]
pub struct Controller {
    since: Option<(bool, Instant)>,
    settings: Option<Settings>,
    last_remote: Option<RemoteOutput>,
    handoff_started: Option<Instant>,
}

impl Controller {
    pub fn waiting_for_console(&self) -> bool {
        self.last_remote == Some(RemoteOutput::Rdp) || self.handoff_started.is_some()
    }

    pub fn request(
        &mut self,
        settings: Settings,
        sample: impl Into<Observation>,
        now: Instant,
    ) -> Option<bool> {
        let Observation {
            signal,
            remote,
            console_readable,
        } = sample.into();
        if self.settings != Some(settings) {
            self.since = None;
            self.last_remote = None;
            self.handoff_started = None;
            self.settings = Some(settings);
        }
        match settings.mode {
            Mode::Observe => return None,
            Mode::On => return Some(true),
            Mode::Off | Mode::Auto => {}
        }
        let remote = remote.filter(|_| settings.prefer_remote);
        let previous_remote = std::mem::replace(&mut self.last_remote, remote);
        if remote == Some(RemoteOutput::Rdp) {
            // The RDP session has its own display. Keep the console's current fallback for handoff.
            self.since = None;
            self.handoff_started = None;
            return None;
        }
        if previous_remote == Some(RemoteOutput::Rdp) {
            self.handoff_started = Some(now);
        }
        if let Some(started) = self.handoff_started {
            // The console can temporarily have no user token while the existing session is returning.
            if remote.is_none()
                && !console_readable
                && now.saturating_duration_since(started) < Duration::from_secs(8)
            {
                return None;
            }
            self.handoff_started = None;
            if remote.is_none() && signal != Signal::On {
                self.since = Some((true, now));
                return Some(true);
            }
        }
        if remote.is_some() {
            self.since = None;
            return Some(false);
        }
        if settings.mode == Mode::Off {
            return Some(signal != Signal::On);
        }
        if previous_remote.is_some() && signal == Signal::Off {
            self.since = Some((true, now));
            return Some(true);
        }
        let enable = signal != Signal::On;
        let (_, since) = *self.since.get_or_insert((enable, now));
        let since = if self.since.is_some_and(|(previous, _)| previous == enable) {
            since
        } else {
            self.since = Some((enable, now));
            now
        };
        let seconds = if enable {
            settings.enable_seconds
        } else {
            settings.disable_seconds
        };
        (now.saturating_duration_since(since) >= Duration::from_secs(seconds)).then_some(enable)
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Status {
    pub unix_time: u64,
    pub signal: Option<Signal>,
    pub vdd_enabled: Option<bool>,
    pub note: String,
    pub owns_disable: bool,
    pub applied: Option<Settings>,
    pub remote: Option<RemoteOutput>,
    pub lid_closed: Option<bool>,
}

pub fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_powered_screen_wins_and_ambiguity_keeps_fallback() {
        assert_eq!(
            Signal::of([Signal::Off, Signal::On, Signal::Unknown]),
            Signal::On
        );
        assert_eq!(Signal::of([Signal::Off, Signal::Unknown]), Signal::Unknown);
        assert_eq!(Signal::of([]), Signal::Off);
    }

    #[test]
    fn switching_requires_continuous_evidence() {
        let mut controller = Controller::default();
        let config = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let t = Instant::now();
        let mut request =
            |signal, seconds| controller.request(config, signal, t + Duration::from_secs(seconds));
        assert_eq!(request(Signal::On, 0), None);
        assert_eq!(request(Signal::Unknown, 7), None);
        assert_eq!(request(Signal::Off, 9), Some(true));
        assert_eq!(request(Signal::On, 10), None);
        assert_eq!(request(Signal::On, 17), None);
        assert_eq!(request(Signal::On, 18), Some(false));
        assert_eq!(request(Signal::Off, 19), None);
        assert_eq!(request(Signal::Off, 21), Some(true));
    }

    #[test]
    fn observing_and_explicit_restore_override_automation() {
        let mut controller = Controller::default();
        let now = Instant::now();
        assert_eq!(
            controller.request(Settings::default(), Signal::On, now),
            None
        );
        let on = Settings {
            mode: Mode::On,
            ..Settings::default()
        };
        assert_eq!(controller.request(on, Signal::On, now), Some(true));
    }

    #[test]
    fn manual_close_has_no_delay_and_requires_a_powered_physical_screen() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Off,
            ..Settings::default()
        };
        let now = Instant::now();
        assert_eq!(controller.request(settings, Signal::On, now), Some(false));
        assert_eq!(controller.request(settings, Signal::Off, now), Some(true));
        assert_eq!(
            controller.request(settings, Signal::Unknown, now),
            Some(true)
        );
    }

    #[test]
    fn old_status_does_not_claim_that_pending_settings_have_been_applied() {
        let old =
            r#"{"unix_time":1,"signal":"on","vdd_enabled":true,"note":"","owns_disable":false}"#;
        let status: Status = serde_json::from_str(old).unwrap();
        assert!(status.applied.is_none());
    }

    #[test]
    fn uu_output_takes_over_and_fallback_returns_after_it_disappears() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let now = Instant::now();
        let uu = Observation {
            signal: Signal::Off,
            remote: Some(RemoteOutput::Uu),
            console_readable: true,
        };
        assert_eq!(controller.request(settings, uu, now), Some(false));
        assert_eq!(
            controller.request(settings, Signal::Off, now + Duration::from_secs(3)),
            Some(true)
        );
    }

    #[test]
    fn rdp_holds_console_state_and_resumes_fallback_after_disconnect() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let rdp = Observation {
            signal: Signal::Unknown,
            remote: Some(RemoteOutput::Rdp),
            console_readable: false,
        };
        let now = Instant::now();
        assert_eq!(controller.request(settings, rdp, now), None);
        assert_eq!(
            controller.request(settings, Signal::Unknown, now + Duration::from_secs(3)),
            Some(true)
        );
    }

    #[test]
    fn rdp_handoff_waits_for_uu_before_creating_an_extra_display() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let now = Instant::now();
        let rdp = Observation {
            remote: Some(RemoteOutput::Rdp),
            ..Observation::unavailable()
        };
        let uu = Observation {
            signal: Signal::Off,
            remote: Some(RemoteOutput::Other),
            console_readable: true,
        };
        assert_eq!(controller.request(settings, rdp, now), None);
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(1)
            ),
            None
        );
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(2)
            ),
            None
        );
        assert_eq!(
            controller.request(settings, uu, now + Duration::from_secs(3)),
            Some(false)
        );
        assert!(!controller.waiting_for_console());
    }

    #[test]
    fn unreadable_console_after_rdp_has_a_bounded_fallback() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let now = Instant::now();
        let rdp = Observation {
            remote: Some(RemoteOutput::Rdp),
            ..Observation::unavailable()
        };
        assert_eq!(controller.request(settings, rdp, now), None);
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(1)
            ),
            None
        );
        assert!(controller.waiting_for_console());
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(8)
            ),
            None
        );
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(9)
            ),
            Some(true)
        );
        assert!(!controller.waiting_for_console());
    }

    #[test]
    fn existing_settings_preserve_delays_and_enable_remote_preference() {
        let old = r#"{"mode":"auto","detection":"ddc","poll_seconds":4,"enable_seconds":2,"disable_seconds":8}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert!(settings.prefer_remote);
        assert_eq!(settings.poll_seconds, 4);
        let args = settings
            .encode()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(Settings::from_args(&args).unwrap(), settings);
    }
}
