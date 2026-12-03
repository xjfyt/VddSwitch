use super::{Config, Output};
use anyhow::{Result, bail, ensure};
use std::{
    thread,
    time::{Duration, Instant},
};
use vdd_switch::config::Signal;

const SYSTEM_VIRTUAL_MODEL: u32 = u32::from_be_bytes(*b"virt");

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayInfo {
    id: u32,
    vendor: u32,
    model: u32,
    serial: u32,
    active: u32,
    asleep: u32,
}

unsafe extern "C" {
    fn vdd_mac_owned_id() -> u32;
    fn vdd_mac_matches_identity(vendor: u32, model: u32, serial: u32) -> u32;
    fn vdd_mac_outputs(outputs: *mut DisplayInfo, capacity: u32, count: *mut u32) -> i32;
    fn vdd_mac_set_enabled(enabled: u32) -> i32;
    fn vdd_mac_pump(seconds: f64);
}

pub struct MacDisplay;

fn online_displays() -> Result<Vec<DisplayInfo>> {
    let mut displays = [DisplayInfo::default(); 64];
    let mut count = 0;
    // The bridge initializes up to count entries; its struct uses six uint32_t fields.
    let result =
        unsafe { vdd_mac_outputs(displays.as_mut_ptr(), displays.len() as u32, &mut count) };
    ensure!(
        result == 0,
        "CoreGraphics display query failed ({result}); use the logged-in graphical session"
    );
    Ok(displays
        .get(..count as usize)
        .ok_or_else(|| anyhow::anyhow!("Invalid CoreGraphics display count"))?
        .to_vec())
}

impl MacDisplay {
    pub fn connect() -> Result<Self> {
        Ok(Self)
    }

    pub fn validate(&self, _config: &Config) -> Result<()> {
        Ok(())
    }

    pub fn outputs(&self, config: &Config) -> Result<Vec<Output>> {
        let owned_id = unsafe { vdd_mac_owned_id() };
        Ok(online_displays()?
            .into_iter()
            .map(|display| {
                let key = format!(
                    "{:08x}:{:08x}:{:08x}",
                    display.vendor, display.model, display.serial
                );
                let fallback = display.id == owned_id
                    || unsafe {
                        vdd_mac_matches_identity(display.vendor, display.model, display.serial) != 0
                    };
                let remote = !fallback && config.remote_outputs.contains(&key);
                Output {
                    key,
                    active: display.active != 0,
                    signal: if display.active != 0 && display.asleep == 0 {
                        Signal::On
                    } else {
                        Signal::Off
                    },
                    fallback,
                    remote,
                    system_placeholder: !fallback
                        && !remote
                        && display.model == SYSTEM_VIRTUAL_MODEL,
                }
            })
            .collect())
    }

    pub fn set_fallback(
        &mut self,
        _config: &Config,
        _outputs: &[Output],
        enable: bool,
    ) -> Result<()> {
        match unsafe { vdd_mac_set_enabled(u32::from(enable)) } {
            0 => Ok(()),
            1 => bail!("CGVirtualDisplay is unavailable on this macOS version"),
            2 => bail!("macOS could not create a virtual display in this graphical session"),
            3 => bail!("macOS rejected the virtual display mode"),
            4 => bail!("CGVirtualDisplay raised an exception"),
            code => bail!("CGVirtualDisplay failed ({code})"),
        }
    }

    pub fn wait(&self, duration: Duration) -> Result<()> {
        let until = Instant::now() + duration;
        unsafe { vdd_mac_pump(duration.as_secs_f64()) };
        thread::sleep(until.saturating_duration_since(Instant::now()));
        Ok(())
    }

    pub fn test_display(&mut self) -> Result<()> {
        let config = Config::default();
        self.set_fallback(&config, &[], true)?;
        let display = unsafe { vdd_mac_owned_id() };
        let created = self.wait_for_display(display, true);
        self.set_fallback(&config, &[], false)?;
        created?;
        self.wait_for_display(display, false)
    }

    fn wait_for_display(&self, id: u32, present: bool) -> Result<()> {
        for _ in 0..20 {
            if online_displays()?.iter().any(|display| display.id == id) == present {
                return Ok(());
            }
            self.wait(Duration::from_millis(150))?;
        }
        bail!(
            "Timed out waiting for the virtual display to {}",
            if present { "appear" } else { "disappear" }
        );
    }
}
