# 故障排查

> **对应代码**
> - `src/agent.rs` — 只读诊断命令
> - `src/display.rs` — 输出与驱动识别
> - `src/runtime.rs` — 服务状态
>
> **维护提示** — 诊断字段、常见故障或恢复方法变化时更新
> **最后验证** — 2026-12-03

先确认是驱动不可用、服务未应用设置，还是 Windows 没有提供预期的检测信号。

## 一、从状态定位

| 现象 | 核对点 |
| --- | --- |
| 未找到 MttVDD | 在设备管理器中核对签名驱动、硬件 ID 和设备初始化状态 |
| 实体屏亮着但 MttVDD 没有停用 | 确认后台在「自动切换」，并检查实体屏是否报告开启 |
| UU 出现多块屏 | 查看 Windows 活动输出与 MttVDD 状态。UU 可独立创建多个输出，客户端也可能短暂保留旧列表 |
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
