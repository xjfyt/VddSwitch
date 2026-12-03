# VddSwitch 开发指引

本仓库维护 VddSwitch。Windows 界面、服务和控制台检测共用一个 Rust + GPUI 可执行文件。macOS 与 Linux Sway 提供 Rust 命令行程序和图形会话后台运行方式。三个平台共用切换策略库。

## 一、代码与文档

- `src/config.rs` 定义设置和切换策略，`src/config/windows.rs` 处理 Windows 服务配置文件，`src/display.rs` 识别 Windows 显示设备，`src/runtime.rs` 管理服务和控制台探测。
- `src/session.rs` 是 macOS 与 Linux 的图形会话入口，显示设备逻辑位于 `src/session/`。
- 改动显示判断、配置默认值、构建入口或服务生命周期时，同步更新对应的 [正式文档](docs/README.md)。
- 文档使用 [编号、维护块与事实源约定](docs/00-doc-rules.md)。日志、凭据和本机诊断产物保留在工作区外或被忽略的目录。

## 二、验证

```powershell
cargo fmt --check
cargo test --locked --no-default-features --lib
cargo build --locked --release --bin VddSwitch
python scripts/check-docs.py
```

远程会话和合盖效果需要实机验证。发布标记与验证范围见[构建与发布](docs/06-build/01-build-and-release.md)。
