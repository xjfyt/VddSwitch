use super::{Config, Output};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    thread,
    time::Duration,
};
use vdd_switch::config::{Mode, Signal};

const MAGIC: &[u8; 6] = b"i3-ipc";
const COMMAND: u32 = 0;
const OUTPUTS: u32 = 3;

pub struct Sway {
    socket: PathBuf,
}

#[derive(Deserialize)]
struct SwayOutput {
    name: String,
    #[serde(default)]
    active: bool,
    power: Option<bool>,
    dpms: Option<bool>,
    #[serde(default)]
    non_desktop: bool,
}

#[derive(Deserialize)]
struct Reply {
    success: bool,
    error: Option<String>,
}

fn headless(name: &str) -> bool {
    name.strip_prefix("HEADLESS-").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())
    })
}

impl SwayOutput {
    fn output(self, config: &Config) -> Output {
        let fallback = config.sway_output.as_deref() == Some(&self.name);
        let system_placeholder = self.non_desktop || self.name == "FALLBACK";
        let remote = !fallback && !system_placeholder && config.remote_outputs.contains(&self.name);
        let signal = match (self.active, self.power.or(self.dpms)) {
            (false, _) | (_, Some(false)) => Signal::Off,
            (true, Some(true)) => Signal::On,
            (true, None) => Signal::Unknown,
        };
        Output {
            key: self.name,
            active: self.active,
            signal,
            fallback,
            remote,
            system_placeholder,
        }
    }
}

impl Sway {
    pub fn connect() -> Result<Self> {
        let socket = std::env::var_os("SWAYSOCK")
            .map(PathBuf::from)
            .filter(|socket| socket.is_absolute())
            .context("SWAYSOCK is missing. Start VddSwitch inside the Sway session.")?;
        Ok(Self { socket })
    }

    pub fn validate(&self, config: &Config) -> Result<()> {
        match config.sway_output.as_deref() {
            Some(name) => ensure!(headless(name), "sway_output must name a HEADLESS-N output"),
            None => ensure!(
                config.mode == Mode::Observe,
                "Run provision, then set sway_output to the returned name in settings.json"
            ),
        }
        Ok(())
    }

    fn request<T: DeserializeOwned>(&self, kind: u32, payload: &str) -> Result<T> {
        let timeout = Some(Duration::from_secs(2));
        let mut stream = UnixStream::connect(&self.socket)
            .with_context(|| format!("Connect to Sway at {}", self.socket.display()))?;
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        let mut header = [0; 14];
        header[..6].copy_from_slice(MAGIC);
        header[6..10].copy_from_slice(&u32::try_from(payload.len())?.to_le_bytes());
        header[10..].copy_from_slice(&kind.to_le_bytes());
        stream.write_all(&header)?;
        stream.write_all(payload.as_bytes())?;
        stream
            .read_exact(&mut header)
            .context("Read Sway IPC header")?;
        ensure!(&header[..6] == MAGIC, "Invalid Sway IPC header");
        let length = u32::from_le_bytes(header[6..10].try_into()?) as usize;
        let response_kind = u32::from_le_bytes(header[10..].try_into()?);
        ensure!(
            response_kind == kind && length <= 4 * 1024 * 1024,
            "Unexpected Sway IPC response"
        );
        let mut response = vec![0; length];
        stream
            .read_exact(&mut response)
            .context("Read Sway IPC payload")?;
        serde_json::from_slice(&response).context("Decode Sway IPC response")
    }

    fn command(&self, command: &str) -> Result<()> {
        let replies: Vec<Reply> = self.request(COMMAND, command)?;
        let [reply] = replies.as_slice() else {
            bail!("Expected one Sway command result")
        };
        ensure!(
            reply.success,
            "Sway rejected {command}: {}",
            reply.error.as_deref().unwrap_or("unknown error")
        );
        Ok(())
    }

    fn raw_outputs(&self) -> Result<Vec<SwayOutput>> {
        self.request(OUTPUTS, "")
    }

    pub fn outputs(&self, config: &Config) -> Result<Vec<Output>> {
        self.validate(config)?;
        Ok(self
            .raw_outputs()?
            .into_iter()
            .map(|output| output.output(config))
            .collect())
    }

    pub fn provision(&self) -> Result<String> {
        let before = self.raw_outputs()?;
        self.command("create_output")?;
        for _ in 0..10 {
            let mut outputs = self.raw_outputs()?;
            outputs.retain(|output| {
                headless(&output.name)
                    && !output.non_desktop
                    && !before.iter().any(|existing| existing.name == output.name)
            });
            match outputs.as_slice() {
                [output] => return Ok(output.name.clone()),
                [] => thread::sleep(Duration::from_millis(50)),
                _ => bail!(
                    "Several headless outputs appeared. Use status and choose the output created for VddSwitch."
                ),
            }
        }
        bail!(
            "Sway did not report a new HEADLESS-N output. Run provision in a compositor with a headless backend."
        )
    }

    pub fn set_fallback(
        &mut self,
        config: &Config,
        outputs: &[Output],
        enable: bool,
    ) -> Result<()> {
        let name = config
            .sway_output
            .as_deref()
            .context("sway_output is missing")?;
        let output = outputs
            .iter()
            .find(|output| output.fallback && !output.system_placeholder)
            .with_context(|| {
                format!("{name} is absent from Sway; provision the designated headless output")
            })?;
        let action = match (enable, output.active, output.signal) {
            (true, false, _) => "enable",
            (true, true, Signal::Off) => "power on",
            (false, true, _) => "disable",
            _ => return Ok(()),
        };
        self.command(&format!("output {name} {action}"))
    }

    pub fn wait(&self, duration: Duration) -> Result<()> {
        thread::sleep(duration);
        ensure!(
            self.socket.try_exists()?,
            "The Sway graphical session ended"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_headless_name_cannot_be_a_wildcard_or_command() {
        assert!(headless("HEADLESS-12"));
        for invalid in ["*", "DP-1", "HEADLESS-", "HEADLESS-1; exit"] {
            assert!(!headless(invalid));
        }
    }

    #[test]
    fn sway_power_takes_precedence_and_virtual_output_is_not_remote_itself() {
        let config = Config {
            sway_output: Some("HEADLESS-2".into()),
            remote_outputs: vec!["HEADLESS-2".into()],
            ..Config::default()
        };
        let output: SwayOutput = serde_json::from_str(
            r#"{"name":"HEADLESS-2","active":true,"power":false,"dpms":true}"#,
        )
        .unwrap();
        let output = output.output(&config);
        assert_eq!(output.signal, Signal::Off);
        assert!(output.fallback);
        assert!(!output.remote);
    }

    #[test]
    fn sway_non_desktop_output_can_omit_active_and_power() {
        let output: SwayOutput =
            serde_json::from_str(r#"{"name":"DP-2","type":"output","non_desktop":true}"#).unwrap();
        let output = output.output(&Config::default());
        assert!(output.system_placeholder);
        assert_eq!(output.signal, Signal::Off);
    }
}
