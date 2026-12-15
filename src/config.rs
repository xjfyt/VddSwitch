use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{
    AGENT, CONFIG, SERVICE, STATE, atomic_write, atomic_write_bytes, install_dir, read_settings,
    read_status,
};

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
    pub empty_desktop: bool,
}

impl Observation {
    pub fn headless() -> Self {
        Self {
            empty_desktop: true,
            ..Signal::Off.into()
        }
    }

    pub fn unavailable() -> Self {
        Self {
            signal: Signal::Unknown,
            remote: None,
            console_readable: false,
            empty_desktop: false,
        }
    }
}

impl From<Signal> for Observation {
    fn from(signal: Signal) -> Self {
        Self {
            signal,
            remote: None,
            console_readable: true,
            empty_desktop: false,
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
    pending: Option<(bool, Instant)>,
    settings: Option<Settings>,
    remote_since: Option<(RemoteOutput, Instant)>,
    handoff_started: Option<(RemoteOutput, Instant)>,
}

impl Controller {
    pub fn needs_fast_probe(&self) -> bool {
        self.remote_since.is_some() || self.handoff_started.is_some()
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
            empty_desktop,
        } = sample.into();
        let startup = self.settings.is_none();
        if self.settings != Some(settings) {
            *self = Self {
                settings: Some(settings),
                ..Self::default()
            };
        }
        match settings.mode {
            Mode::Observe => return None,
            Mode::On => return Some(true),
            Mode::Off | Mode::Auto => {}
        }
        let remote = remote.filter(|_| settings.prefer_remote);
        if let Some(provider) = remote {
            self.pending = None;
            self.handoff_started = None;
            let (previous, since) = self.remote_since.unwrap_or((provider, now));
            let since = if previous == provider { since } else { now };
            self.remote_since = Some((provider, since));
            if provider == RemoteOutput::Rdp && startup {
                // An unattended machine can start the service from its first RDP login.
                return Some(true);
            }
            // RDP keeps its own session display. Other providers get time to start capturing.
            return (provider != RemoteOutput::Rdp
                && now.saturating_duration_since(since) >= Duration::from_secs(2))
            .then_some(false);
        }
        if let Some((provider, _)) = self.remote_since.take() {
            self.handoff_started = Some((provider, now));
        }
        if let Some((provider, started)) = self.handoff_started {
            // Give a temporarily unreadable desktop time to return during topology changes.
            let grace = if provider == RemoteOutput::Rdp { 8 } else { 2 };
            if !console_readable
                && now.saturating_duration_since(started) < Duration::from_secs(grace)
            {
                return None;
            }
            self.handoff_started = None;
            if signal != Signal::On {
                self.pending = Some((true, now));
                return Some(true);
            }
        }
        if empty_desktop || (startup && !console_readable) {
            self.pending = Some((true, now));
            return Some(true);
        }
        if settings.mode == Mode::Off {
            return Some(signal != Signal::On);
        }
        let enable = signal != Signal::On;
        let deadline = match self.pending {
            Some((previous, deadline)) if previous == enable => deadline,
            _ => {
                let seconds = if enable {
                    settings.enable_seconds
                } else {
                    settings.disable_seconds
                };
                let deadline = now + Duration::from_secs(seconds);
                self.pending = Some((enable, deadline));
                deadline
            }
        };
        (now >= deadline).then_some(enable)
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
            empty_desktop: false,
        };
        let mut request = |sample, seconds| {
            controller.request(settings, sample, now + Duration::from_secs(seconds))
        };
        assert_eq!(request(uu, 0), None);
        assert_eq!(request(uu, 1), None);
        assert_eq!(request(uu, 2), Some(false));
        assert_eq!(request(Signal::Unknown.into(), 3), Some(true));
        assert_eq!(request(Signal::Unknown.into(), 4), Some(true));
    }

    #[test]
    fn remote_confirmation_restarts_when_output_changes_or_disappears() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let now = Instant::now();
        let mut request = |remote, seconds| {
            controller.request(
                settings,
                Observation {
                    remote,
                    ..Signal::On.into()
                },
                now + Duration::from_secs(seconds),
            )
        };
        assert_eq!(request(Some(RemoteOutput::Uu), 0), None);
        assert_eq!(request(None, 1), None);
        assert_eq!(request(Some(RemoteOutput::Uu), 2), None);
        assert_eq!(request(Some(RemoteOutput::Sunlogin), 4), None);
        assert_eq!(request(Some(RemoteOutput::Sunlogin), 6), Some(false));
    }

    #[test]
    fn unreadable_console_after_uu_gets_a_short_grace_period() {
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
            empty_desktop: false,
        };
        assert_eq!(controller.request(settings, uu, now), None);
        assert!(controller.needs_fast_probe());
        assert_eq!(
            controller.request(settings, uu, now + Duration::from_secs(2)),
            Some(false)
        );
        for seconds in [3, 4] {
            assert_eq!(
                controller.request(
                    settings,
                    Observation::unavailable(),
                    now + Duration::from_secs(seconds)
                ),
                None
            );
            assert!(controller.needs_fast_probe());
        }
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(5)
            ),
            Some(true)
        );
        assert!(!controller.needs_fast_probe());
    }

    #[test]
    fn headless_boot_and_loss_of_last_output_bypass_physical_delays() {
        let settings = Settings {
            mode: Mode::Auto,
            enable_seconds: 60,
            ..Settings::default()
        };
        let now = Instant::now();
        let mut controller = Controller::default();
        assert_eq!(
            controller.request(settings, Observation::unavailable(), now),
            Some(true)
        );
        assert_eq!(controller.request(settings, Signal::On, now), None);
        assert_eq!(
            controller.request(settings, Observation::headless(), now),
            Some(true)
        );
        assert_eq!(
            controller.request(Settings::default(), Observation::headless(), now),
            None
        );
    }

    #[test]
    fn rdp_boot_prepares_fallback_once_and_resumes_after_disconnect() {
        let mut controller = Controller::default();
        let settings = Settings {
            mode: Mode::Auto,
            ..Settings::default()
        };
        let rdp = Observation {
            signal: Signal::Unknown,
            remote: Some(RemoteOutput::Rdp),
            console_readable: false,
            empty_desktop: false,
        };
        let now = Instant::now();
        assert_eq!(controller.request(settings, rdp, now), Some(true));
        assert_eq!(
            controller.request(settings, rdp, now + Duration::from_millis(500)),
            None
        );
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
            empty_desktop: false,
        };
        assert_eq!(controller.request(settings, Signal::On, now), None);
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
            None
        );
        assert_eq!(
            controller.request(settings, uu, now + Duration::from_secs(5)),
            Some(false)
        );
        assert!(controller.needs_fast_probe());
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
        assert_eq!(controller.request(settings, Signal::On, now), None);
        assert_eq!(controller.request(settings, rdp, now), None);
        assert_eq!(
            controller.request(
                settings,
                Observation::unavailable(),
                now + Duration::from_secs(1)
            ),
            None
        );
        assert!(controller.needs_fast_probe());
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
        assert!(!controller.needs_fast_probe());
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
