use anyhow::{Result, bail};
use vdd_switch::{
    config::{Detection, Observation, SERVICE, Settings},
    display, runtime,
};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS_REBOOT_REQUIRED,
    System::Console::{ATTACH_PARENT_PROCESS, AttachConsole},
    UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
};

windows_service::define_windows_service!(ffi_service_main, service_main);

fn service_main(_: Vec<std::ffi::OsString>) {
    let _ = runtime::run_service();
}

fn run(args: Vec<String>) -> Result<i32> {
    match args.as_slice() {
        [command] if command == "--service" => {
            windows_service::service_dispatcher::start(SERVICE, ffi_service_main)?;
        }
        [command, mode, lid @ ..] if command == "--probe" || command == "--probe-code" => {
            let mode = Detection::parse(mode)?;
            let lid_closed = match lid {
                [] => None,
                [value] if value == "lid-closed" => Some(true),
                [value] if value == "lid-open" => Some(false),
                [value] if value == "lid-unknown" => None,
                _ => bail!("Invalid lid state"),
            };
            let probe = display::probe(mode, lid_closed);
            if command == "--probe-code" {
                std::process::exit(runtime::probe_code(
                    probe
                        .map(|value| value.observation())
                        .unwrap_or_else(|_| Observation::unavailable()),
                ));
            }
            println!("{}", serde_json::to_string_pretty(&probe?)?);
        }
        [command] if command == "--version" => println!("VddSwitch {}", env!("CARGO_PKG_VERSION")),
        [command] if command == "--license" => print!(
            "{}\nVirtual Display Driver\n{}",
            vdd_switch::LICENSE,
            include_str!("../packaging/mttvdd/LICENSE")
        ),
        [command] if command == "--driver-status" => {
            let device = display::Vdd::locate()?;
            let enabled = device.enabled()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "instance_id": device.instance_id,
                    "enabled": enabled,
                }))?
            );
        }
        [flag, command, settings @ ..] if flag == "--admin" || flag == "--admin-ui" => {
            match command.as_str() {
                "setup" => {
                    if runtime::setup(Settings::from_args(settings)?)? {
                        return Ok(ERROR_SUCCESS_REBOOT_REQUIRED as i32);
                    }
                }
                "register" => runtime::register(Settings::from_args(settings)?)?,
                "save" => runtime::save(Settings::from_args(settings)?)?,
                "restore" if settings.is_empty() => runtime::restore()?,
                "close" if settings.is_empty() => runtime::close_virtual_display()?,
                "start" | "stop" | "remove" if settings.is_empty() => {
                    runtime::change_service(command)?
                }
                _ => bail!("Unsupported management command"),
            }
        }
        _ => bail!("Open VddSwitch.exe or run --probe ddc"),
    }
    Ok(0)
}

pub fn command_line() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first()?.as_str();
    let report_in_window = command == "--admin-ui";
    if !report_in_window && !matches!(command, "--service" | "--probe-code") {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    Some(match run(args) {
        Ok(code) => code,
        Err(error) => {
            if report_in_window {
                let title = vdd_switch::wide("虚拟屏切换");
                let message = vdd_switch::wide(format!("{error:#}"));
                unsafe {
                    MessageBoxW(
                        std::ptr::null_mut(),
                        message.as_ptr(),
                        title.as_ptr(),
                        MB_ICONERROR,
                    );
                }
            } else {
                eprintln!("{error:#}");
            }
            1
        }
    })
}
