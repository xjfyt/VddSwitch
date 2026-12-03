# 安装和验证

> **对应代码**
> - `src/display.rs` — MttVDD 设备识别
> - `src/runtime.rs` — 服务注册和卸载
>
> **维护提示** — 驱动前置条件、安装入口或验收顺序变化时更新
> **最后验证** — 2026-12-03

建议先在可现场操作的 Windows 电脑上检查实体显示器的信号，再启用后台切换。

## 一、准备驱动

从 [Virtual Display Driver 25.7.23](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23) 获取签名的 x64 驱动，按上游说明安装。完成后，在 Windows 设备管理器里确认显示适配器已经出现。

VddSwitch 会枚举当前显示适配器，并按 `Root\MttVDD` 或 `MttVDD` 硬件 ID 定位。多个匹配设备需要先明确目标，常规安装只需保留一个。

## 二、注册服务

打开 [GitHub Releases](https://github.com/xjfyt/VddSwitch/releases) 下载的 `VddSwitch.exe`。可执行文件可单独运行。

1. 查看「实体显示器」的状态，再用实际的电源键开关一次屏幕。
2. 点击「注册并启动服务」，通过 Windows 管理员提示。
3. 选择「自动切换」和合适的检测方式后，点击「应用设置」，核对「后台正在使用」。
4. 关掉设置窗口，用实体屏和远程客户端分别验证。

## 三、验收与恢复

建议在每台新设备上分别确认以下结果。

1. 实体屏开启且稳定后，MttVDD 停用。
2. 实体屏关闭且没有其他可用画面时，MttVDD 恢复。
3. UU 创建替代画面时，Windows 不持续保留两块虚拟屏。
4. RDP 断开、Windows 将会话交回本机后，检查本机画面和服务状态。

「开启虚拟屏」会切到「保持开启」。如需停用后台切换，使用「停止服务」或「移除服务」。这些操作会恢复服务此前停用的设备。
