# 显示切换与服务

> **对应代码**
> - `src/config.rs` — 输入信号和决策
> - `src/display.rs` — 活动输出与 MttVDD 硬件识别
> - `src/runtime.rs` — SCM 服务、控制台探测和设备操作
> - `src/driver.rs` — 内置驱动与设备注册
> - `src/agent.rs` — 服务与诊断入口
>
> **维护提示** — 调整进程边界、设备筛选或交接策略时更新
> **最后验证** — 2026-12-15

设置进程以当前用户运行。管理员操作才会注册服务、保存系统级设置或启停设备。后台服务以 LocalSystem 运行，并在本机控制台启动短时只读探测。

## 一、输入与输出

服务结合活动显示路径、外接屏 DDC/CI、Windows 合盖状态和独占桌面的 RDP 会话来判断是否有替代输出。PnP 设备列表只用来识别目标适配器。远程接替要求 Windows 报告活动路径的目标仍可用，并在至少 2 秒后再次确认。

服务通过 Windows Configuration Manager 操作目标 MttVDD。停用状态不跨重启持久化。服务记录自己停用的设备，并在正常退出时恢复。

## 二、RDP 交回本机

控制台探测单独传递空桌面状态，服务在无屏时立即请求恢复备用屏。首次采样若无人登录、控制台不可读或处在 RDP 会话，自动模式也会预先开启备用屏。运行中进入 RDP 时保留原有状态。检测到断开后，服务等待可用的本机桌面快照，再决定是否恢复 MttVDD。无法连续读取桌面时有最长等待，之后仍可尝试启用兜底。

## 三、本机配置

服务配置、驱动安装文件与最近状态保存在 `%ProgramFiles%\VddSwitch`。内置驱动读取 `C:\VirtualDisplayDriver\vdd_settings.xml`，首次安装仅在缺少配置时写入单屏默认值。移除服务会保留驱动与配置。

安装时先将内置驱动包预装到 Windows 驱动程序存储，再注册根设备并为新设备选择匹配的驱动。绑定失败时尝试移除刚创建的设备。安装成功后最多复检 15 秒。Windows 请求重启时继续配置服务，管理员进程通过退出码 3010 通知界面。设备代码 14 表示驱动等待重启，此时仍可单独注册服务。 [Windows 驱动预安装](https://learn.microsoft.com/en-us/windows/win32/api/newdev/nf-newdev-diinstalldriverw) · [设备代码 14](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/cm-prob-need-restart)
