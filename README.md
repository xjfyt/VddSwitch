# VddSwitch

> **对应代码**
> - `src/` — 界面、切换策略、设备检测和 Windows 服务
> - `.github/workflows/windows.yml` — Windows 构建和版本发布
>
> **维护提示** — 支持范围、上手步骤或构建产物变化时更新
> **最后验证** — 2026-12-15

VddSwitch 在实体屏或远程软件提供可用画面时让出备用虚拟屏，画面消失后恢复备用屏。Windows 使用 MttVDD 和 GPUI 设置界面。macOS 和 Linux Sway 提供命令行预览与后台运行方式。

## 一、快速开始

Windows x64 只需一个 `VddSwitch.exe`，虚拟显示驱动已内置。电脑可以完全不接显示器。

1. 在被控电脑上打开 [VddSwitch.exe](https://github.com/xjfyt/VddSwitch/releases)，也可以在 RDP 会话内操作。
2. 点击「一键安装并启用」，确认 Windows 管理员提示。程序自动安装 MttVDD 并注册服务，默认启用自动切换。已装驱动时，直接在「后台服务」点击「注册并启动服务」。
3. 确认「服务运行中」后，即可关闭窗口。以后服务随 Windows 启动。

已有旧版服务时，打开新版并点击「应用设置」升级。详见[安装和验证](docs/02-getting-started/01-install-and-verify.md)。

## 二、使用场景

- **外接显示器**。支持 DDC/CI 电源状态和 Windows 显示连接检测。
- **UU 远程和其他受支持的虚拟输出**。在替代输出进入 Windows 桌面并稳定至少 2 秒后，让出 MttVDD。替代输出消失且没有已确认的实体画面时，尽快恢复备用屏。
- **RDP**。使用 RDP 会话自带的输出，等待会话交回本机后再检查是否需要 MttVDD。
- **笔记本**。根据 Windows 合盖信号处理内置屏，继续检测外接屏。笔记本合盖尚待实机验证。

## 三、文档与构建

- [文档中心](docs/README.md)
- [安装和验证](docs/02-getting-started/01-install-and-verify.md)
- [设置与远程显示](docs/03-config/01-display-settings.md)
- [构建与发布](docs/06-build/01-build-and-release.md)
- [平台兼容性与预览](docs/06-build/02-platform-compatibility.md)
- [macOS 和 Linux 预览使用说明](docs/02-getting-started/02-session-agent.md)

## 四、开源协议与第三方资源

VddSwitch 的原创代码和文档采用 [MIT 协议](LICENSE)。构建包包含项目协议、运行时依赖声明及随依赖发布的许可文件。MiWork 图标及品牌标识保留原权利。界面使用 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)，内置驱动来自 [Virtual Display Driver 25.7.23](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23)，随附[驱动 MIT 协议](packaging/mttvdd/LICENSE)。
