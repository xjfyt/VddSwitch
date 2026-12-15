# 平台兼容性与预览

> **对应代码**
> - `src/config.rs` — 共用设置和切换策略
> - `src/config/windows.rs` — Windows 服务配置读取和写入
> - `src/session/` — macOS 与 Sway 显示后端
> - `.github/workflows/platforms.yml` — 策略测试、平台预览构建和显示集成测试
>
> **维护提示** — CI 目标、显示后端或实机验证状态变化时更新
> **最后验证** — 2026-12-15

## 一、支持范围

| 平台 | x86_64 | ARM64 |
| --- | --- | --- |
| Windows 11 | 正式发布，已经过实体屏、UU 和 RDP 实机测试 | 提供原生程序的 CI 预览，驱动和实际切屏待实机验证 |
| macOS | 命令行预览，在图形会话内创建虚拟屏 | 命令行预览，在图形会话内创建虚拟屏 |
| Linux | Sway 命令行预览，控制指定的无头输出 | Sway 命令行预览，控制指定的无头输出 |

策略测试覆盖物理屏开关、检测结果不确定、等待时间、远程输出优先级和旧版配置兼容。Windows ARM64 的启动检查调用 `--version`。macOS 集成检查尝试创建和移除临时屏。Linux 集成检查在 Sway 无头会话中验证备用屏启停和配置的远程输出交接。实体屏、合盖以及第三方远程工具需要现场验证。

## 二、Windows ARM64 预览

在 [Platform compatibility 工作流](https://github.com/xjfyt/VddSwitch/actions/workflows/platforms.yml) 中打开成功的运行，下载 `VddSwitch-Windows-ARM64-preview`。解压后得到原生 `VddSwitch.exe`。现有 Windows x64 的 Releases 继续按[正式流程](01-build-and-release.md)打包。

ARM64 预览版内置对应架构的 MttVDD 驱动，点击「一键安装并启用」即可安装。上游有 ARM64 驱动签名安装失败的报告。驱动经 Windows 正常加载后，可先使用「仅观察」验证实体屏和虚拟设备，再测自动切换以及 UU、RDP 接管。 [上游驱动发布](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23) · [ARM64 安装问题](https://github.com/VirtualDrivers/Virtual-Display-Driver/issues/465)

## 三、macOS 与 Linux 后端

### 1、macOS

Quartz Display Services 枚举和检测显示器。虚拟屏创建使用动态加载的 `CGVirtualDisplay`，参考了 Chromium 的测试和 DeskPad 的接口用法。此接口未公开，系统升级后需重新验证。 [Quartz Display Services](https://developer.apple.com/documentation/coregraphics/quartz-display-services) · [Chromium 显示测试源码](https://chromium.googlesource.com/chromium/src/+/HEAD/ui/display/mac/test/virtual_display_util_mac.mm) · [DeskPad](https://github.com/Stengo/DeskPad)

### 2、Linux

Linux 预览通过 Sway IPC 创建无头输出并按名称切换。程序读取 Sway 的 `active` 和 `power` 状态。GNOME、KDE 及 X11 的显示后端待实现。 [Sway 创建输出](https://github.com/swaywm/sway/blob/master/sway/commands/create_output.c) · [Sway IPC](https://github.com/swaywm/sway/blob/master/sway/sway-ipc.7.scd)

## 四、本地验证共用策略

```sh
cargo test --locked --no-default-features --lib
```

在 macOS 或 Linux Sway 构建会话程序时执行 `cargo build --locked --release --bin VddSwitch`。设置、下载和后台注册见[图形会话后台运行](../02-getting-started/02-session-agent.md)。
