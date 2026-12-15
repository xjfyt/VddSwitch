use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use vdd_switch::config::{Controller, Mode, Observation, RemoteOutput, Settings, Signal};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod sway;
#[cfg(target_os = "macos")]
use macos::MacDisplay as Backend;
#[cfg(target_os = "linux")]
use sway::Sway as Backend;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    mode: Mode,
    poll_seconds: u64,
    enable_seconds: u64,
    disable_seconds: u64,
    remote_outputs: Vec<String>,
    #[cfg(target_os = "linux")]
    sway_output: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        let defaults = Settings::default();
        Self {
            mode: defaults.mode,
            poll_seconds: defaults.poll_seconds,
            enable_seconds: defaults.enable_seconds,
            disable_seconds: defaults.disable_seconds,
            remote_outputs: Vec::new(),
            #[cfg(target_os = "linux")]
            sway_output: None,
        }
    }
}

impl Config {
    fn load(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
        let config: Self =
            serde_json::from_slice(&data).with_context(|| format!("Parse {}", path.display()))?;
        config.settings()?;
        Ok(config)
    }

    fn settings(&self) -> Result<Settings> {
        Settings {
            mode: self.mode,
            poll_seconds: self.poll_seconds,
            enable_seconds: self.enable_seconds,
            disable_seconds: self.disable_seconds,
            ..Settings::default()
        }
        .validate()
    }
}

#[derive(Debug, Serialize)]
struct Output {
    key: String,
    active: bool,
    signal: Signal,
    fallback: bool,
    remote: bool,
    system_placeholder: bool,
}

fn observation(outputs: &[Output]) -> Observation {
    let signal = Signal::of(
        outputs
            .iter()
            .filter(|output| !output.fallback && !output.remote && !output.system_placeholder)
            .map(|output| output.signal),
    );
    let remote = outputs
        .iter()
        .any(|output| output.remote && output.signal == Signal::On);
    Observation {
        signal,
        remote: remote.then_some(RemoteOutput::Other),
        console_readable: true,
        empty_desktop: false,
    }
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unavailable")
}

fn config_dir() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    return Ok(home()?.join("Library/Application Support/VddSwitch"));
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map_or_else(|| home().map(|home| home.join(".config")), Ok)?;
        Ok(base.join("vddswitch"))
    }
}

fn agent_lock(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir).context("Create VddSwitch configuration directory")?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("agent.lock"))
        .context("Open VddSwitch agent lock")?;
    lock.try_lock()
        .context("Acquire agent lock. Another VddSwitch agent may be running.")?;
    Ok(lock)
}

fn run_agent(mut backend: Backend, config: Config, dir: &Path) -> Result<()> {
    let _lock = agent_lock(dir)?;
    let settings = config.settings()?;
    let mut controller = Controller::default();
    let mut last_error = None;
    loop {
        let result: Result<()> = (|| {
            let outputs = backend.outputs(&config)?;
            if let Some(enable) =
                controller.request(settings, observation(&outputs), Instant::now())
            {
                backend.set_fallback(&config, &outputs, enable)?;
            }
            Ok(())
        })();
        let error = result.err().map(|error| format!("{error:#}"));
        if error != last_error
            && let Some(message) = &error
        {
            eprintln!("VddSwitch: {message}");
        }
        if error.is_some() {
            // After an IPC or display error, require fresh evidence for switching.
            controller = Controller::default();
        }
        last_error = error;
        backend.wait(Duration::from_secs(settings.poll_seconds))?;
    }
}

pub fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    let path = args.next().map(PathBuf::from);
    if args.next().is_some() {
        bail!("Too many arguments. Use --help for available commands.");
    }
    match (command.to_str(), path) {
        (Some("--help" | "-h"), None) => {
            println!(
                "VddSwitch {}\n\n  run [settings.json]      Run the switching agent\n  status [settings.json]   List session outputs as JSON\n  init-config [path]       Create a settings file\n  --version                Print the version\n  --license                Print the project license",
                env!("CARGO_PKG_VERSION")
            );
            #[cfg(target_os = "linux")]
            println!("  provision                Create a Sway headless output and print its name");
            #[cfg(target_os = "macos")]
            println!(
                "  test-display             Create, check and remove a temporary test display"
            );
        }
        (Some("--version"), None) => println!("VddSwitch {}", env!("CARGO_PKG_VERSION")),
        (Some("--license"), None) => print!("{}", vdd_switch::LICENSE),
        #[cfg(target_os = "linux")]
        (Some("provision"), None) => println!("{}", Backend::connect()?.provision()?),
        #[cfg(target_os = "macos")]
        (Some("test-display"), None) => {
            let _lock = agent_lock(&config_dir()?)?;
            Backend::connect()?.test_display()?;
            println!("Temporary virtual display was created and removed.");
        }
        (Some("init-config"), path) => {
            let path =
                path.map_or_else(|| config_dir().map(|dir| dir.join("settings.json")), Ok)?;
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)?;
            }
            let data = serde_json::to_vec_pretty(&Config::default())?;
            let mut file = fs::File::create_new(&path)
                .with_context(|| format!("Create {}", path.display()))?;
            std::io::Write::write_all(&mut file, &data)?;
            println!("{}", path.display());
        }
        (Some("status"), path) => {
            let config = match path {
                Some(path) => Config::load(&path)?,
                None => {
                    let path = config_dir()?.join("settings.json");
                    if path.try_exists()? {
                        Config::load(&path)?
                    } else {
                        Config::default()
                    }
                }
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&Backend::connect()?.outputs(&config)?)?
            );
        }
        (Some("run"), path) => {
            let dir = config_dir()?;
            let config = Config::load(&path.unwrap_or_else(|| dir.join("settings.json")))?;
            let backend = Backend::connect()?;
            backend.validate(&config)?;
            run_agent(backend, config, &dir)?;
        }
        _ => bail!("Unknown command or extra arguments. Use --help for available commands."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_other_awake_outputs_can_replace_the_fallback() {
        let make = |fallback, remote, system_placeholder, signal| Output {
            key: String::new(),
            active: true,
            fallback,
            remote,
            system_placeholder,
            signal,
        };
        let mut outputs = vec![
            make(true, false, false, Signal::On),
            make(false, false, true, Signal::On),
            make(false, false, false, Signal::Off),
            make(false, true, false, Signal::Off),
        ];
        assert_eq!(observation(&outputs), Signal::Off.into());
        outputs[3].signal = Signal::On;
        assert_eq!(observation(&outputs).remote, Some(RemoteOutput::Other));
        outputs[2].signal = Signal::On;
        assert_eq!(observation(&outputs).signal, Signal::On);
    }
}
