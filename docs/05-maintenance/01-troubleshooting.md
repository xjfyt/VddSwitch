# 故障排查

> **对应代码**
> - `src/windows_app.rs` — 驱动引导与界面状态
> - `src/agent.rs` — 只读诊断命令
> - `src/display.rs` — 输出与驱动识别
> - `src/runtime.rs` — 服务状态
>
> **维护提示** — 诊断字段、常见故障或恢复方法变化时更新
> **最后验证** — 2026-12-15

先确认是驱动不可用、服务未应用设置，还是 Windows 没有提供预期的检测信号。

## 一、从状态定位

| 现象 | 核对点 |
| --- | --- |
| 尚未安装虚拟显示驱动 | 点击「一键安装并启用」，确认管理员提示。[安装和验证](../02-getting-started/01-install-and-verify.md) |
| 驱动等待重启 | 若服务未注册，先点击左侧「注册并启动服务」。设备代码 14 需要重启 Windows 才能使用虚拟屏，服务会随系统启动 |
| 驱动已就绪，Windows 仍提示重启 | 可以先使用，在方便时重启以完成安装 |
| 没接显示器，只能使用 RDP | 在远程桌面内直接安装，检查「服务运行中」。断开后用本机桌面捕获工具核对输出 |
| 虚拟显示驱动需要检查 | 根据界面错误，在设备管理器中核对硬件 ID 和设备问题代码 |
| 实体屏亮着但 MttVDD 没有停用 | 确认后台在「自动切换」，并检查实体屏是否报告开启 |
| UU 出现多块屏 | 接替确认期间允许备用屏短暂共存。持续多屏时，核对 Windows 活动输出与 MttVDD 状态。UU 可独立创建多个输出 |
| 关屏信号没有变化 | 确认显示器菜单已启用 DDC/CI，并检查扩展坞或 KVM 是否透传 |
| RDP 断开后本机画面未恢复 | 核对 Windows 会话状态以及环境中已有的本机交接任务 |

## 二、只读诊断

在本机 Windows 控制台执行。`--driver-status` 报告目标 MttVDD 与启用状态，`--probe` 报告显示信号。

```powershell
.\VddSwitch.exe --driver-status
.\VddSwitch.exe --probe ddc
.\VddSwitch.exe --probe connection
Get-Service VddSwitch
```

服务最近状态可在 `%ProgramFiles%\VddSwitch\status.json` 查看。分享诊断资料时保留错误码和状态，并移除机器专属信息。
