# 安装和验证

> **对应代码**
> - `src/windows_app.rs` — 首次使用引导与驱动复检
> - `src/display.rs` — MttVDD 设备识别
> - `src/runtime.rs` — 服务注册和卸载
>
> **维护提示** — 驱动前置条件、安装入口或验收顺序变化时更新
> **最后验证** — 2026-12-03

建议先在可现场操作的 Windows 电脑上检查实体显示器的信号，再启用后台切换。

## 一、准备驱动

在被控电脑上打开 `VddSwitch.exe`。缺少 MttVDD 时，主界面会显示首次使用步骤，驱动就绪后即可注册服务。

1. 在 Intel 或 AMD 的 Windows x64 电脑上，点击「打开官方下载」，下载 `VDD.Control.25.7.23.zip` 并解压整个压缩包。 [上游下载](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23#assets)
2. 在解压后的文件夹里运行 `VDD Control.exe`，点击 `Install Driver`，确认 Windows 管理员提示。
3. 回到 VddSwitch，点击「重新检测驱动」。如果仍显示驱动不可用，在 Windows 设备管理器的「显示适配器」中检查其状态。

Windows on ARM 请从同一发布页下载 `VirtualDisplayDriver-ARM64.Driver.Only.zip`，按设备管理器步骤安装。 [上游手动安装说明](https://github.com/VirtualDrivers/Virtual-Display-Driver/wiki/Installation#manual-installation)

VddSwitch 会枚举当前显示适配器，并按 `Root\MttVDD` 或 `MttVDD` 硬件 ID 定位。多个匹配设备需要先明确目标，常规安装只需保留一个。

## 二、注册服务

驱动就绪后继续在 VddSwitch 中操作。 [VddSwitch 下载](https://github.com/xjfyt/VddSwitch/releases)

1. 查看「实体显示器」的状态，再用实际的电源键开关一次屏幕。
2. 点击「注册并启动服务」，通过 Windows 管理员提示。
3. 选择「自动切换」和合适的检测方式后，点击「应用设置」，核对「后台正在使用」。
4. 关掉设置窗口，用实体屏和远程客户端分别验证。

## 三、验收与恢复

建议在每台新设备上分别确认以下结果。

1. 实体屏开启且稳定后，MttVDD 停用。
2. 实体屏关闭且没有其他可用画面时，MttVDD 恢复。
3. UU 创建替代画面时，两块虚拟屏短暂共存。替代输出稳定后，MttVDD 停用。结束 UU 会话并关闭实体屏，确认 MttVDD 恢复。
4. RDP 断开、Windows 将会话交回本机后，检查本机画面和服务状态。

「开启虚拟屏」会切到「保持开启」。如需停用后台切换，使用「停止服务」或「移除服务」。这些操作会恢复服务此前停用的设备。
