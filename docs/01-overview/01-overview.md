# 项目概览

> **对应代码**
> - `src/windows_app.rs` — GPUI 设置界面
> - `src/runtime.rs` — Windows 服务、会话探测和设备切换
>
> **维护提示** — 支持范围或界面与服务的职责变化时更新
> **最后验证** — 2026-12-15

VddSwitch 在实体屏与远程客户端交替使用时管理备用显示输出。Windows 通过已安装的 MttVDD 和系统服务运行。macOS 与 Linux Sway 提供命令行预览，设置及后台运行方式见[图形会话后台运行](../02-getting-started/02-session-agent.md)。

## 一、Windows 运行组成

设置界面和后台服务共用 `VddSwitch.exe`。注册服务后，Windows 在受保护的 Program Files 目录里运行同一份程序，使用独立的服务进程持续检测。

| 组成 | 职责 |
| --- | --- |
| 设置界面 | 显示当前探测结果、正在应用的设置，以及手动开关 |
| Windows 服务 | 采集本机会话和合盖状态，控制目标 MttVDD 设备 |
| 控制台探测 | 在本机交互会话中读取 Windows 显示拓扑和 DDC/CI |

## 二、支持范围

实机验证使用 Windows 11 x64，覆盖实体显示器、UU 远程的单屏接管、RDP 连接以及断开后的本机恢复。向日葵等已识别的虚拟输出走同一策略。笔记本合盖和其他显示链路需要结合设备验证。

Windows 程序内置上游驱动，可一键安装并启动服务。VddSwitch 控制与 MttVDD 硬件 ID 匹配的设备，Windows 和远程软件各自管理其他显示器。
