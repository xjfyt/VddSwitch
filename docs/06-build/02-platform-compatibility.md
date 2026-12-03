# 平台兼容性与预览

> **对应代码**
> - `src/config.rs` — 共用设置和切换策略
> - `src/config/windows.rs` — Windows 服务配置读取和写入
> - `.github/workflows/platforms.yml` — 六种平台组合的策略测试与 Windows ARM64 预览构建
>
> **维护提示** — CI 目标、显示后端或实机验证状态变化时更新
> **最后验证** — 2026-12-03

## 一、支持范围

| 平台 | x86_64 | ARM64 |
| --- | --- | --- |
| Windows 11 | 正式发布，已经过实体屏、UU 和 RDP 实机测试 | 提供原生程序的 CI 预览，驱动和实际切屏待实机验证 |
| macOS | 共用策略测试，显示后端待实现 | 共用策略测试，显示后端待实现 |
| Linux | 共用策略测试，显示后端待实现 | 共用策略测试，显示后端待实现 |

策略测试覆盖物理屏开关、检测结果不确定、等待时间、远程输出优先级和旧版配置兼容。程序预览的启动检查调用 `--version`。实际切换由各平台的显示后端完成，实体屏、合盖、远程连接与断开需要现场验证。

## 二、Windows ARM64 预览

在 [Platform compatibility 工作流](https://github.com/xjfyt/VddSwitch/actions/workflows/platforms.yml) 中打开成功的运行，下载 `VddSwitch-Windows-ARM64-preview`。解压后得到原生 `VddSwitch.exe`。现有 Windows x64 的 Releases 继续按[正式流程](01-build-and-release.md)打包。

ARM64 实机需要安装兼容且已签名的 ARM64 MttVDD 驱动。上游提供 ARM64 包，同时有驱动签名安装失败的报告。驱动经 Windows 正常加载后，可先使用「仅观察」验证实体屏和虚拟设备，再测自动切换以及 UU、RDP 接管。 [上游驱动发布](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23) · [ARM64 安装问题](https://github.com/VirtualDrivers/Virtual-Display-Driver/issues/465)

## 三、macOS 与 Linux 后端

### 1、macOS

Quartz Display Services 支持枚举和检测显示器。Apple 的 Virtualization 接口配置虚拟机显示设备。Chromium 的测试代码展示了用未公开的 `CGVirtualDisplay` 在本机桌面创建虚拟屏的方式。这条路径需要验证系统版本兼容性、图形会话中的生命周期，以及所选远程工具是否接管同一块屏。 [Quartz Display Services](https://developer.apple.com/documentation/coregraphics/quartz-display-services) · [Apple Virtualization](https://developer.apple.com/documentation/virtualization/vzmacgraphicsdisplayconfiguration) · [Chromium 显示测试源码](https://chromium.googlesource.com/chromium/src/+/HEAD/ui/display/mac/test/virtual_display_util_mac.mm)

### 2、Linux

Sway 可以通过 compositor 命令创建无头输出并通过 IPC 读取输出状态，适合作为首个针对具体桌面环境的实现。Linux 内核的 VKMS 也可提供软件 KMS 设备，实际显示仍依赖 compositor 使用该设备。GNOME、KDE 及 X11 的显示和远程会话需要各自验证。 [Sway 命令实现](https://github.com/swaywm/sway/blob/master/sway/commands.c) · [Sway IPC](https://github.com/swaywm/sway/blob/master/sway/sway-ipc.7.scd) · [Linux VKMS](https://docs.kernel.org/next/gpu/vkms.html)

## 四、本地验证共用策略

```sh
cargo test --locked --no-default-features --lib
```
