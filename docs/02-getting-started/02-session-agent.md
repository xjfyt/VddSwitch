# macOS 与 Linux 图形会话后台运行

> **对应代码**
> - `src/session.rs` — 命令、设置和后台轮询
> - `src/session/macos.rs`、`src/session/macos_display.m` — macOS
> - `src/session/sway.rs`、`packaging/linux/vddswitch.service` — Linux Sway
>
> **维护提示** — 命令、后台注册方式或平台要求变化时更新
> **最后验证** — 2026-12-03

## 一、下载并配置

在 [Platform compatibility 工作流](https://github.com/xjfyt/VddSwitch/actions/workflows/platforms.yml) 中打开成功的运行，下载对应系统和架构的预览产物，再解压其中的 `.tar.gz`。Linux 使用 Ubuntu 24.04 构建。macOS 和 Linux 预览使用命令行与 JSON 设置。

```sh
./VddSwitch init-config
./VddSwitch status
```

编辑 `init-config` 打印的 `settings.json`，把 `mode` 改为 `auto`。Linux 需先完成第三节的无头屏配置。配置完成后运行 `./VddSwitch run`。设置在进程启动时读取。

| 设置 | 用途 |
| --- | --- |
| `mode` | `observe` 只观察，`auto` 自动切换，`on` 保持备用屏，`off` 有可用替代画面时关闭备用屏 |
| `poll_seconds` | 轮询间隔，2–60 秒 |
| `enable_seconds` | 自动模式下启用备用屏前的等待，0–60 秒 |
| `disable_seconds` | 自动模式下关闭备用屏前的等待，2–120 秒 |
| `remote_outputs` | 从 `status` 获取替代显示器的 `key`。至少两次检测确认有可用输出且前后相隔至少 2 秒时接管 |
| `sway_output` | Linux 专用。填入交给 VddSwitch 控制的 `HEADLESS-N` |

远程接管依赖远程工具在同一图形会话中提供可用输出。合盖和实体屏关机只有在系统报告显示输出变化时才会触发。系统暂停期间后台程序也会暂停。

## 二、macOS

设置路径为 `~/Library/Application Support/VddSwitch/settings.json`。在本机图形会话运行 `./VddSwitch test-display` 可以尝试创建和移除一块临时虚拟屏。请在安装后台进程之前运行此检查。虚拟屏使用未公开的系统接口，macOS 升级后可重新运行检查。

先把可执行文件复制到固定位置，再注册为当前用户的 LaunchAgent。以下命令以 `zsh` 或 `bash` 运行。

```sh
mkdir -p "$HOME/.local/bin" "$HOME/Library/LaunchAgents"
install -m 755 ./VddSwitch "$HOME/.local/bin/VddSwitch"
plist="$HOME/Library/LaunchAgents/io.github.xjfyt.vddswitch.plist"
plutil -create xml1 "$plist"
plutil -insert Label -string io.github.xjfyt.vddswitch "$plist"
plutil -insert ProgramArguments -array "$plist"
plutil -insert ProgramArguments -string "$HOME/.local/bin/VddSwitch" -append "$plist"
plutil -insert ProgramArguments -string run -append "$plist"
plutil -insert RunAtLoad -bool YES "$plist"
plutil -lint "$plist"
launchctl bootstrap "gui/$(id -u)" "$plist"
```

修改设置后执行 `launchctl kickstart -k "gui/$(id -u)/io.github.xjfyt.vddswitch"`。停止时使用 `launchctl bootout "gui/$(id -u)/io.github.xjfyt.vddswitch"`。退出后台进程会释放该进程创建的备用屏。

## 三、Linux Sway

在运行 Sway 的用户会话执行 `./VddSwitch provision`。它创建一块无头屏并打印名称，把这个名称填入 `sway_output`。也可以把一块已经专用于 VddSwitch 的 `HEADLESS-N` 填入设置。确认 `status` 中它标为 `fallback` 后再开启自动切换。

要随 Sway 登录运行，可把可执行文件放到 `~/.local/bin/VddSwitch`，把仓库的 [systemd 用户单元](../../packaging/linux/vddswitch.service) 放到 `~/.config/systemd/user/vddswitch.service`，再执行 `systemctl --user daemon-reload`。在 Sway 配置中添加启动命令，且确保该会话已创建设置中指定的无头输出。如果没有其他工具创建备用屏，可在同一条启动命令中先执行 `swaymsg create_output`。输出名称以 `status` 实际列出的值为准。

```text
exec systemctl --user import-environment SWAYSOCK && systemctl --user restart vddswitch.service
```

当前会话也可以在终端执行这两个 `systemctl` 命令。使用 `systemctl --user stop vddswitch.service` 停止，使用 `journalctl --user -u vddswitch.service` 查看日志。停止后，Sway 继续保留指定输出的最后状态。
