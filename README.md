# VddSwitch

> **对应代码**
> - `src/` — 界面、切换策略、设备检测和 Windows 服务
> - `.github/workflows/windows.yml` — Windows 构建和版本发布
>
> **维护提示** — 支持范围、上手步骤或构建产物变化时更新
> **最后验证** — 2026-12-03

VddSwitch 在实体屏或远程软件提供可用画面时让出备用虚拟屏，画面消失后恢复备用屏。Windows 使用 MttVDD 和 GPUI 设置界面。macOS 和 Linux Sway 提供命令行预览与后台运行方式。

## 一、快速开始

Windows 11 x64 是本项目的实机验证环境。VddSwitch 需要一个已安装的 MttVDD 显示驱动。

1. 从[上游 Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23)安装签名的 x64 显示驱动，并确认 Windows 已识别它。
2. 从 [GitHub Releases](https://github.com/xjfyt/VddSwitch/releases) 获取 `VddSwitch.exe`，双击打开。
3. 先用「仅观察」检查实体屏，再点击「注册并启动服务」并确认管理员提示。
4. 切换到「自动切换」，点击「应用设置」，并核对「后台正在使用」。关闭界面后，服务会继续检测，重启后也会自动启动。

## 二、使用场景

- **外接显示器**。支持 DDC/CI 电源状态和 Windows 显示连接检测。
- **UU 远程和其他受支持的虚拟输出**。在替代画面实际进入 Windows 桌面后，让出 MttVDD。仅安装虚拟驱动不会触发切换。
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

VddSwitch 的原创代码和文档采用 [MIT 协议](LICENSE)。构建包包含项目协议、运行时依赖声明及随依赖发布的许可文件。MiWork 图标及品牌标识保留原权利。界面使用 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)，MttVDD 下载和许可由 [Virtual Display Driver 上游项目](https://github.com/VirtualDrivers/Virtual-Display-Driver)提供。
