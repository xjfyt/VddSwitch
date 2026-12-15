# 构建与发布

> **对应代码**
> - `rust-toolchain.toml` — 固定 Rust 工具链
> - `.github/workflows/windows.yml` — Windows CI 与 GitHub Releases
> - `.gitlab-ci.yml` — GitLab Windows x64 构建
> - `packaging/mttvdd/` — 各架构的签名驱动与许可
> - `scripts/package-release.py` — 发行与校验文件
>
> **维护提示** — 工具链、触发条件、产物名称或发布验证变化时更新
> **最后验证** — 2026-12-15

发布构建使用 Windows x64、Rust 1.96.0、Visual Studio C++ Build Tools 与 Windows SDK。GPUI 的发行构建需要 Windows SDK 的 `fxc.exe`。

## 一、本地构建

在 Git 仓库根目录执行以下命令。工具链由 `rust-toolchain.toml` 指定，依赖由 `Cargo.lock` 锁定。

```powershell
cargo fmt --check
cargo test --locked --no-default-features --lib
cargo build --locked --release --bin VddSwitch
python scripts/check-docs.py
python scripts/package-release.py target/release/VddSwitch.exe dist
```

如果 SDK 安装在非标准位置，令 `GPUI_FXC_PATH` 指向可运行的 `fxc.exe`。

程序编译时按架构嵌入驱动。打包脚本逐项检查 EXE 中的 INF、DLL、CAT 和 XML。源文件来自 [Virtual Display Driver 25.7.23](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/25.7.23)，更新时核对上游压缩包 SHA-256 和 CAT 签名，按原始字节保存 `VirtualDisplayDriver` 下的四个文件。

| 目标 | 上游文件 | SHA-256 |
| --- | --- | --- |
| x64 | `VirtualDisplayDriver-x86.Driver.Only.zip`（INF 为 NTamd64） | `e24210692b442b39af763536330ce78b423f19342b7a7792c26de3944e418b3a` |
| ARM64 | `VirtualDisplayDriver-ARM64.Driver.Only.zip` | `dcd487161469c726bab60f174a7e7f70ee02afd437cad0d5c0e6755953de5a25` |

## 二、GitHub CI 与发布

`main` 推送和拉取请求运行格式检查、文档校验、单元测试和 Windows x64 发行构建。推送正式版本标签时，工作流将同一构建产物发布到 GitHub Releases。

1. 同步 `Cargo.toml`、`Cargo.lock`、`VddSwitch.manifest` 与对应发行说明。
2. 在确认提交后创建并推送 `v<版本>` 标签。
3. 核对 Windows 构建与发布任务均成功，再确认 Releases 已包含 `VddSwitch.exe`、`VddSwitch-Windows-x64.zip` 和 `SHA256SUMS.txt`。

从包含 MIT 协议的提交构建时，`--license` 会输出项目协议。ZIP 和预览压缩包内包含 `LICENSE`、`THIRD-PARTY.txt` 和运行时依赖的许可文件。对于未附许可正文的依赖，构建使用 `packaging/licenses/` 中已核对的许可文件及出处。升级依赖后若打包提示缺少许可文件，核对对应上游版本后补齐。分发程序时使用含许可资料的压缩包。

## 三、GitLab CI

推送到已启用 CI 的 GitLab 项目时，`windows-x64` 作业使用 Windows 2022 托管运行器，执行格式检查、文档校验、策略测试和发布打包。作业产物 `dist/` 包含单文件 EXE、带完整许可的 ZIP 和校验清单。自建运行器需要匹配作业标签，提供 Visual Studio C++ Build Tools、Windows SDK 及 Python 3.11 或更高版本。 [GitLab Windows 运行器](https://docs.gitlab.com/ci/runners/hosted_runners/windows/)

## 四、自动化验证边界

CI 检查代码和发布产物。真实 UU、RDP 和合盖切换的验证结果记录在对应发行说明。其他构建目标、测试范围和 ARM64 下载入口见[平台兼容性与预览](02-platform-compatibility.md)。
