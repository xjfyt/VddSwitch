#[path = "agent.rs"]
mod agent;

use anyhow::{Context as _, Result, ensure};
use gpui::{
    App, Application, Bounds, Context, Div, Render, SharedString, Stateful, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use std::{
    mem::size_of,
    ops::RangeInclusive,
    ptr::{null, null_mut},
    time::Duration,
};
use vdd_switch::{
    config::{
        Detection, Mode, RemoteOutput, Settings, Signal, Status, install_dir, read_settings,
        read_status, unix_time,
    },
    display::{self, DriverMissing, Probe, Vdd},
    runtime, wide,
};
use windows_service::service::ServiceState;
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::{GetExitCodeProcess, WaitForSingleObject},
    UI::{
        Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            ShellExecuteExW, ShellExecuteW,
        },
        WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL},
    },
};

const PAGE: u32 = 0x10151E;
const PANEL: u32 = 0x19222F;
const SURFACE: u32 = 0x222D3F;
const STROKE: u32 = 0x2B394D;
const LABEL: u32 = 0xEBF1FA;
const MUTED: u32 = 0xA7B6CB;
const GREEN: u32 = 0x80E4B1;
const AMBER: u32 = 0xFFD18B;
const DRIVER_DOWNLOAD: &str =
    "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23#assets";
const DRIVER_MANUAL: &str = "https://github.com/VirtualDrivers/Virtual-Display-Driver/wiki/Installation#manual-installation";

fn elevate(action: &str, settings: Option<Settings>) -> Result<()> {
    let exe = std::env::current_exe()?;
    let arguments = match settings {
        Some(value) => format!("--admin-ui {action} {}", value.encode()),
        None => format!("--admin-ui {action}"),
    };
    let verb = wide("runas");
    let executable = wide(exe);
    let arguments = wide(arguments);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: executable.as_ptr(),
        lpParameters: arguments.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(std::io::Error::last_os_error()).context("无法运行管理员操作");
    }
    ensure!(!info.hProcess.is_null(), "无法获取管理员操作状态");
    let mut code = 0;
    let finished = unsafe {
        let result = WaitForSingleObject(info.hProcess, 120_000);
        let ended = result == WAIT_OBJECT_0 && GetExitCodeProcess(info.hProcess, &mut code) != 0;
        CloseHandle(info.hProcess);
        ended
    };
    ensure!(finished, "管理员操作未在预期时间内返回");
    ensure!(code == 0, "管理员操作失败（退出码 {code}）");
    Ok(())
}

struct Snapshot {
    service: Result<Option<ServiceState>>,
    vdd: Result<bool>,
    saved: Option<Settings>,
    status: Option<Status>,
    probe: Option<Result<Probe>>,
}

fn snapshot(scan: Option<Detection>) -> Snapshot {
    let root = install_dir().ok();
    let status = root.as_deref().and_then(|path| read_status(path).ok());
    let lid = status.as_ref().and_then(|value| value.lid_closed);
    let probe = scan.map(|detection| display::probe(detection, lid));
    Snapshot {
        service: runtime::service_state(),
        vdd: Vdd::locate().and_then(|device| device.enabled()),
        saved: root.as_deref().and_then(|path| read_settings(path).ok()),
        status,
        probe,
    }
}

struct Dashboard {
    draft: Settings,
    persisted: Option<Settings>,
    snapshot: Option<Snapshot>,
    probe: Option<Result<Probe>>,
    busy: bool,
    scanning: bool,
    message: Option<(bool, String)>,
    failed_driver_link: Option<&'static str>,
    refresh_id: u64,
    last_snapshot_id: u64,
}

impl Dashboard {
    fn new(cx: &mut Context<Self>) -> Self {
        let persisted = install_dir()
            .ok()
            .and_then(|path| read_settings(&path).ok());
        let draft = persisted.unwrap_or_default();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut cycle = 0;
            loop {
                executor.timer(Duration::from_secs(2)).await;
                cycle = (cycle + 1) % 3;
                if this
                    .update(cx, |this, cx| this.refresh(cycle == 0, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut app = Self {
            draft,
            persisted,
            snapshot: None,
            probe: None,
            busy: false,
            scanning: false,
            message: None,
            failed_driver_link: None,
            refresh_id: 0,
            last_snapshot_id: 0,
        };
        app.refresh(true, cx);
        app
    }

    fn refresh(&mut self, scan: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.refresh_id += 1;
        let id = self.refresh_id;
        let scan = scan && !self.scanning;
        if scan {
            self.scanning = true;
        }
        let detection = scan.then_some(self.draft.detection);
        let task = cx
            .background_executor()
            .spawn(async move { snapshot(detection) });
        cx.spawn(async move |this, cx| {
            let mut next = task.await;
            let _ = this.update(cx, |this, cx| {
                if scan {
                    this.scanning = false;
                    if detection == Some(this.draft.detection) {
                        this.probe = next.probe.take();
                    }
                }
                if !this.busy && id > this.last_snapshot_id {
                    if this.draft == this.persisted.unwrap_or_default() {
                        this.draft = next.saved.unwrap_or_default();
                    }
                    this.persisted = next.saved;
                    this.snapshot = Some(next);
                    this.last_snapshot_id = id;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn command(&mut self, action: &'static str, with_settings: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.last_snapshot_id = self.refresh_id;
        self.message = None;
        let settings = with_settings.then_some(self.draft);
        let task = cx
            .background_executor()
            .spawn(async move { elevate(action, settings) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = Some(match result {
                    Ok(()) => {
                        if this.installed() {
                            match action {
                                "restore" => this.draft.mode = Mode::On,
                                "close" => this.draft.mode = Mode::Off,
                                _ => {}
                            }
                        }
                        (
                            true,
                            match action {
                                "register" => "已注册并启动 Windows 服务。",
                                "save" => "已保存设置。",
                                "start" => "已启动服务。",
                                "stop" => "已停止服务。",
                                "remove" => "已移除 Windows 服务。",
                                "close" => "已关闭虚拟屏。",
                                _ => "已启用虚拟屏。",
                            }
                            .into(),
                        )
                    }
                    Err(error) => (false, format!("{error:#}")),
                });
                this.refresh(false, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn installed(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|data| matches!(data.service, Ok(Some(_))))
    }

    fn running(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|data| matches!(data.service, Ok(Some(ServiceState::Running))))
    }

    fn driver_status(&self) -> Option<&Result<bool>> {
        self.snapshot.as_ref().map(|data| &data.vdd)
    }

    fn open_driver_link(&mut self, url: &'static str, cx: &mut Context<Self>) {
        let verb = wide("open");
        let target = wide(url);
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        self.failed_driver_link = (result as isize <= 32).then_some(url);
        cx.notify();
    }

    fn toggle_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.draft.mode = mode;
        cx.notify();
    }

    fn detection(&mut self, detection: Detection, cx: &mut Context<Self>) {
        if !self.busy && self.draft.detection != detection {
            self.draft.detection = detection;
            self.probe = None;
            self.refresh(true, cx);
        }
    }

    fn toggle_remote(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.draft.prefer_remote = !self.draft.prefer_remote;
            cx.notify();
        }
    }

    fn adjust(&mut self, field: Field, increase: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (min, max) = field.range().into_inner();
        let value = field.value(&mut self.draft);
        *value = if increase {
            value.saturating_add(1)
        } else {
            value.saturating_sub(1)
        }
        .clamp(min, max);
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Field {
    Poll,
    Enable,
    Disable,
}

impl Field {
    fn range(self) -> RangeInclusive<u64> {
        match self {
            Self::Poll => 2..=60,
            Self::Enable => 0..=60,
            Self::Disable => 2..=120,
        }
    }

    fn value(self, settings: &mut Settings) -> &mut u64 {
        match self {
            Self::Poll => &mut settings.poll_seconds,
            Self::Enable => &mut settings.enable_seconds,
            Self::Disable => &mut settings.disable_seconds,
        }
    }
}

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn column() -> Div {
    div().flex().flex_col()
}
fn small(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(MUTED))
        .child(text.into())
}
fn heading(text: &str) -> Div {
    div()
        .text_size(px(16.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(SharedString::from(text.to_owned()))
}
fn card() -> Div {
    column()
        .gap_3()
        .p_4()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(STROKE))
        .rounded_lg()
}
fn indicator(text: impl Into<SharedString>, color: u32) -> Div {
    row()
        .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(color)))
        .child(
            div()
                .text_color(rgb(color))
                .text_size(px(13.))
                .child(text.into()),
        )
}
fn button(id: impl Into<gpui::ElementId>, text: &str, kind: u32, clickable: bool) -> Stateful<Div> {
    let base = div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .border_color(rgb(if kind == 1 { 0x789EEB } else { STROKE }))
        .bg(rgb(if kind == 1 {
            0x284677
        } else if kind == 2 {
            SURFACE
        } else {
            PANEL
        }))
        .text_size(px(13.))
        .text_color(rgb(if clickable { LABEL } else { MUTED }))
        .child(SharedString::from(text.to_owned()));
    if clickable {
        base.cursor_pointer().hover(|style| style.bg(rgb(0x345582)))
    } else {
        base
    }
}
fn status_text(signal: Signal) -> (&'static str, u32) {
    match signal {
        Signal::On => ("开启", GREEN),
        Signal::Off => ("关闭", MUTED),
        Signal::Unknown => ("未知", AMBER),
    }
}

fn mode_text(mode: Mode) -> &'static str {
    match mode {
        Mode::Observe => "仅观察",
        Mode::Auto => "自动切换",
        Mode::On => "保持开启",
        Mode::Off => "手动关闭",
    }
}

fn detection_text(detection: Detection) -> &'static str {
    match detection {
        Detection::Ddc => "电源状态",
        Detection::Connection => "连接状态",
        Detection::NoReplyOff => "无回应视为关",
    }
}
fn remote_text(remote: RemoteOutput) -> &'static str {
    match remote {
        RemoteOutput::Uu => "UU 远程",
        RemoteOutput::Sunlogin => "向日葵",
        RemoteOutput::Other => "其他虚拟显示",
        RemoteOutput::Rdp => "Windows 远程桌面",
    }
}

fn detection_hint(detection: Detection) -> &'static str {
    match detection {
        Detection::Ddc => "读取 DDC/CI 电源模式。读不到状态时保留虚拟屏。",
        Detection::Connection => "仅看 Windows 显示连接。有些显示器关机后仍会显示为已连接。",
        Detection::NoReplyOff => "仅适合已验证开机时能读到 DDC/CI 的显示器。无回应时按关机处理。",
    }
}

impl Dashboard {
    fn live_status(&self) -> Option<&Status> {
        if !self.running() {
            return None;
        }
        let status = self.snapshot.as_ref()?.status.as_ref()?;
        let interval = self.persisted.unwrap_or_default().poll_seconds;
        (unix_time().saturating_sub(status.unix_time) <= interval + 12).then_some(status)
    }

    fn command_button(
        &self,
        name: &'static str,
        label: &str,
        primary: bool,
        with_settings: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = !self.busy
            && match name {
                "register" => {
                    matches!(self.driver_status(), Some(Ok(_)))
                        && self
                            .snapshot
                            .as_ref()
                            .is_some_and(|data| matches!(data.service, Ok(None)))
                }
                "restore" | "close" => matches!(self.driver_status(), Some(Ok(_))),
                _ => true,
            };
        let item = button(name, label, u32::from(primary && enabled), enabled);
        if !enabled {
            item
        } else {
            item.on_click(cx.listener(move |this, _, _, cx| this.command(name, with_settings, cx)))
        }
    }

    fn driver_help_card(&self, error: &anyhow::Error, cx: &mut Context<Self>) -> Div {
        let missing = error.is::<DriverMissing>();
        let mut content = card();
        if missing {
            content = content
                .child(heading("首次使用 · 安装虚拟显示驱动"))
                .child(small("1. 在被控电脑打开官方下载页。普通 Intel 或 AMD 电脑下载 VDD.Control.25.7.23.zip，并解压整个压缩包。"))
                .child(small("2. 在解压目录运行 VDD Control.exe，点击 Install Driver（安装驱动），确认 Windows 管理员提示。"))
                .child(small("3. 回到这里重新检测驱动，再点击「注册并启动服务」。"))
                .child(small("Windows on ARM 请下载 VirtualDisplayDriver-ARM64.Driver.Only.zip，并按照手动安装说明操作。"));
        } else {
            content = content
                .child(heading("虚拟显示驱动需要检查"))
                .child(small(format!("{error:#}")));
        }
        content
            .child(
                row()
                    .flex_wrap()
                    .child(
                        button("driver-download", "打开官方下载", u32::from(missing), true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_driver_link(DRIVER_DOWNLOAD, cx)
                            })),
                    )
                    .child(button("driver-manual", "手动安装说明", 0, true).on_click(
                        cx.listener(|this, _, _, cx| this.open_driver_link(DRIVER_MANUAL, cx)),
                    ))
                    .child(
                        button("driver-refresh", "重新检测驱动", 0, !self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(false, cx))),
                    ),
            )
            .when_some(self.failed_driver_link, |panel, url| {
                panel
                    .child(indicator(
                        "无法打开浏览器，请在浏览器中访问以下地址。",
                        AMBER,
                    ))
                    .child(small(url))
            })
    }

    fn counter(
        &self,
        field: Field,
        ids: (&'static str, &'static str),
        title: &'static str,
        value: u64,
        cx: &mut Context<Self>,
    ) -> Div {
        row().justify_between().child(small(title)).child(
            row()
                .child(
                    button(ids.0, "−", 0, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.adjust(field, false, cx))),
                )
                .child(
                    div()
                        .w(px(54.))
                        .text_center()
                        .text_size(px(13.))
                        .child(format!("{value} 秒")),
                )
                .child(
                    button(ids.1, "+", 0, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.adjust(field, true, cx))),
                ),
        )
    }

    fn monitor_card(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = card().flex_1().min_w(px(265.)).child(
            row().justify_between().child(heading("实体显示器")).child(
                button(
                    "refresh",
                    if self.scanning {
                        "检测中"
                    } else {
                        "重新检测"
                    },
                    0,
                    !self.scanning,
                )
                .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx))),
            ),
        );
        match &self.probe {
            Some(Ok(probe)) if !probe.monitors.is_empty() => {
                for monitor in &probe.monitors {
                    let (label, color) = status_text(monitor.signal);
                    let evidence = match monitor.evidence {
                        "ddc-power" => "DDC/CI · 电源状态",
                        "connected" => "Windows · 已连接",
                        "disconnected" => "Windows · 已断开",
                        "lid-closed" => "Windows · 笔记本已合盖",
                        "internal-active" => "Windows · 内屏可用",
                        "ddc-no-reply" => "DDC/CI · 无回应",
                        "ddc-unrecognized" => "DDC/CI · 未识别的状态",
                        _ => "Windows · 无法读取",
                    };
                    panel = panel.child(
                        column()
                            .gap_1()
                            .p_3()
                            .bg(rgb(SURFACE))
                            .rounded_md()
                            .child(
                                row()
                                    .justify_between()
                                    .child(heading(&monitor.name))
                                    .child(indicator(label, color)),
                            )
                            .child(small(evidence)),
                    );
                }
            }
            Some(Ok(_)) => panel = panel.child(small("当前没有检测到活动的实体显示器。")),
            Some(Err(error)) => {
                panel = panel
                    .child(indicator("本机显示状态暂不可读", AMBER))
                    .child(small(error.to_string()))
            }
            None => {
                panel = panel.child(small(if self.scanning {
                    "正在读取显示器状态…"
                } else {
                    "点击重新检测，查看实体屏的信号。"
                }))
            }
        }
        if let Some(status) = self.live_status() {
            if let Some(provider) = status.remote {
                let prioritized = status
                    .applied
                    .is_some_and(|settings| settings.prefer_remote);
                let detail = if provider == RemoteOutput::Rdp && prioritized {
                    "RDP 会话使用自己的显示器"
                } else {
                    "检测到远程显示输出"
                };
                panel = panel.child(indicator(
                    format!("{detail} · {}", remote_text(provider)),
                    GREEN,
                ));
            }
            if let Some(signal) = status.signal {
                panel = panel.child(small(format!("后台最近判断 · {}", status_text(signal).0)));
            }
            if !status.note.is_empty() {
                panel = panel.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(AMBER))
                        .child(status.note.clone()),
                );
            }
        }
        panel
    }

    fn settings_card(&self, cx: &mut Context<Self>) -> Div {
        let modes = [
            ("observe", "仅观察", Mode::Observe),
            ("auto", "自动切换", Mode::Auto),
            ("on", "保持开启", Mode::On),
        ];
        let sensors = [
            ("ddc", "电源状态", Detection::Ddc),
            ("connection", "连接状态", Detection::Connection),
            ("no-reply", "无回应视为关", Detection::NoReplyOff),
        ];
        let mode_hint = match self.draft.mode {
            Mode::Observe => "读取实体屏状态，暂停自动切换。",
            Mode::Auto => "有可用画面时停用 MTT，需要兜底时自动开启。",
            Mode::On => "让虚拟屏保持开启。",
            Mode::Off => "有可用的接替画面时停用虚拟屏，失去画面时自动恢复。",
        };
        let applied = self.live_status().and_then(|status| status.applied);
        let actual = match (self.running(), applied, self.persisted) {
            (true, Some(settings), _) => format!(
                "后台正在使用 · {} / {}",
                mode_text(settings.mode),
                detection_text(settings.detection)
            ),
            (true, None, Some(settings)) => {
                format!("已保存 · {} / 等待后台确认", mode_text(settings.mode))
            }
            (false, _, Some(settings)) => {
                format!("已保存 · {} / 服务未运行", mode_text(settings.mode))
            }
            _ => "后台尚未配置".into(),
        };
        let dirty = self.persisted.unwrap_or_default() != self.draft;
        let pending = self.installed() && dirty;
        let awaiting = self.running() && !dirty && applied != self.persisted;
        card()
            .w(px(420.))
            .flex_none()
            .child(
                column()
                    .gap_1()
                    .child(heading("切换设置"))
                    .child(small(actual)),
            )
            .child(row().children(modes.into_iter().map(|(id, label, mode)| {
                button(id, label, if self.draft.mode == mode { 1 } else { 0 }, true)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_mode(mode, cx)))
            })))
            .child(small(mode_hint))
            .child(
                row()
                    .justify_between()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(STROKE))
                    .child(small("优先使用远程软件的屏幕"))
                    .child(
                        button(
                            "remote-priority",
                            if self.draft.prefer_remote {
                                "已开启"
                            } else {
                                "已关闭"
                            },
                            u32::from(self.draft.prefer_remote),
                            !self.busy,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_remote(cx))),
                    ),
            )
            .when(
                self.draft.prefer_remote && self.draft.mode == Mode::Auto,
                |panel| panel.child(small("远程输出稳定至少 2 秒后，后台才停用备用虚拟屏。")),
            )
            .child(
                column()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(STROKE))
                    .child(small("检测方式"))
                    .child(
                        row().children(sensors.into_iter().map(|(id, label, detection)| {
                            button(
                                id,
                                label,
                                if self.draft.detection == detection {
                                    1
                                } else {
                                    0
                                },
                                true,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.detection(detection, cx)),
                            )
                        })),
                    )
                    .child(small(detection_hint(self.draft.detection))),
            )
            .child(
                column()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(STROKE))
                    .child(self.counter(
                        Field::Poll,
                        ("poll-dec", "poll-inc"),
                        "检测间隔",
                        self.draft.poll_seconds,
                        cx,
                    ))
                    .child(self.counter(
                        Field::Enable,
                        ("enable-dec", "enable-inc"),
                        "恢复虚拟屏前等待",
                        self.draft.enable_seconds,
                        cx,
                    ))
                    .child(self.counter(
                        Field::Disable,
                        ("disable-dec", "disable-inc"),
                        "停用虚拟屏前等待",
                        self.draft.disable_seconds,
                        cx,
                    )),
            )
            .child(row().justify_between().when(self.installed(), |row| {
                row.child(if pending {
                    indicator("有更改待应用", AMBER)
                } else if awaiting {
                    indicator("等待服务确认", AMBER)
                } else {
                    div()
                })
                .child(self.command_button("save", "应用设置", true, true, cx))
            }))
    }
}

impl Render for Dashboard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (vdd, vdd_color) = match self.driver_status() {
            Some(Ok(true)) => ("虚拟屏已启用", GREEN),
            Some(Ok(false)) => ("虚拟屏已停用", MUTED),
            Some(Err(error)) if error.is::<DriverMissing>() => ("尚未安装虚拟显示驱动", AMBER),
            Some(Err(_)) => ("无法读取虚拟屏", AMBER),
            None => ("读取虚拟屏中", MUTED),
        };
        let (service, service_color) = if self.running() {
            ("服务运行中", GREEN)
        } else if self.installed() {
            ("服务未运行", AMBER)
        } else if self
            .snapshot
            .as_ref()
            .is_some_and(|data| data.service.is_err())
        {
            ("无法读取服务", AMBER)
        } else {
            ("服务未注册", MUTED)
        };
        let mut service_actions = row().flex_wrap();
        if self.installed() {
            let (action, label) = if self.running() {
                ("stop", "停止服务")
            } else {
                ("start", "启动服务")
            };
            service_actions = service_actions
                .child(self.command_button(action, label, false, false, cx))
                .child(self.command_button("remove", "移除服务", false, false, cx));
        } else {
            service_actions = service_actions.child(self.command_button(
                "register",
                "注册并启动服务",
                true,
                true,
                cx,
            ));
        }
        let page = column()
            .gap_4()
            .p_6()
            .w_full()
            .min_w(px(760.))
            .child(
                row()
                    .justify_between()
                    .child(
                        column()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(28.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("虚拟屏切换"),
                            )
                            .child(small("VDD by MTT · Windows")),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_4()
                            .child(indicator(vdd, vdd_color))
                            .child(indicator(service, service_color)),
                    ),
            )
            .when_some(
                self.driver_status()
                    .and_then(|status| status.as_ref().err()),
                |page, error| page.child(self.driver_help_card(error, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(
                        column()
                            .flex_1()
                            .gap_3()
                            .child(
                                card().child(heading("虚拟屏控制")).child(
                                    row()
                                        .flex_wrap()
                                        .child(self.command_button(
                                            "close",
                                            "关闭虚拟屏",
                                            false,
                                            false,
                                            cx,
                                        ))
                                        .child(self.command_button(
                                            "restore",
                                            "开启虚拟屏",
                                            false,
                                            false,
                                            cx,
                                        )),
                                ),
                            )
                            .child(self.monitor_card(cx)),
                    )
                    .child(self.settings_card(cx)),
            )
            .child(
                card()
                    .child(
                        row()
                            .justify_between()
                            .child(
                                column()
                                    .gap_1()
                                    .child(heading("后台服务"))
                                    .child(small("注册后随 Windows 启动，关闭界面后仍会运行。")),
                            )
                            .child(service_actions),
                    )
                    .when(self.busy, |panel| {
                        panel.child(small("正在等待管理员操作完成…"))
                    })
                    .when_some(self.message.as_ref(), |panel, (ok, text)| {
                        panel.child(indicator(text.clone(), if *ok { GREEN } else { AMBER }))
                    }),
            );
        div()
            .id("dashboard-scroll")
            .size_full()
            .overflow_scroll()
            .bg(rgb(PAGE))
            .text_color(rgb(LABEL))
            .font_family("Microsoft YaHei UI")
            .child(page)
    }
}

pub fn run() {
    if let Some(code) = agent::command_line() {
        std::process::exit(code);
    }
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(880.), px(760.)), cx);
        let _ = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("虚拟屏切换".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(Dashboard::new),
        );
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
