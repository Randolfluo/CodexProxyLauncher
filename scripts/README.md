# 构建与发布

在 Windows 11 x64 上使用 PowerShell 7。准备 Rust MSVC 工具链、Microsoft C++ Build Tools、Windows SDK、Node.js 24 和 WebView2。Rust 的 `clippy` 和 `rustfmt` 由 [工具链配置](../rust-toolchain.toml) 声明。[Tauri 构建前置条件](https://v2.tauri.app/start/prerequisites/)

## 本地构建

```powershell
npm ci
.\scripts\build.ps1 -Action Run
.\scripts\build.ps1 -Action Publish
.\scripts\build.ps1 -Action Package
```

- `Run` 启动 Tauri 开发模式。设置页来自 [交互预览](../docs/ui-preview.html) 的共有片段，由 `npm run build` 生成。
- `Build` 编译桌面应用。指定 `-Configuration Debug` 可构建调试版。
- `Publish` 将便携 EXE 和 SHA-256 文件写入 `artifacts/release/`。便携版使用系统 WebView2。
- `Package` 在同一次构建中输出便携 EXE、NSIS 当前用户安装程序和各自的 SHA-256 文件。需要时，安装程序联网安装 WebView2。
- `Publish` 和 `Package` 都接受 `-OutputDirectory`。默认构建 Windows x64。若构建 ARM64，先安装对应 Rust 目标和 Microsoft C++ ARM64 工具，再用 `-Runtime win-arm64` 并在目标设备上验收。

## 发布验证

```powershell
.\scripts\verify-release.ps1 -WithInstaller
.\scripts\verify-release.ps1 -Tag v0.2.1 -WithInstaller
```

验证脚本检查 TypeScript、Rust 测试、Clippy、文档和发布产物。带 `-WithInstaller` 时也运行隔离的 NSIS 登录迁移钩子测试。脚本把二进制文件和 SHA-256 写入独立目录，`-Tag` 用于核对标签和应用版本。版本号由 [package.json](../package.json) 提供，Rust 清单和浏览器预览随版本同步更新。[测试说明](../tests/README.md)

[GitHub Actions](../.github/workflows/release.yml) 在发往主分支的 PR、主分支推送和版本标签上运行同一个脚本。发布标签须指向主分支上的提交，且与应用版本一致。发布任务会再次核对构建任务上传的 EXE 和 SHA-256，再创建 GitHub Release。标签对应的 `docs/releases/<tag>.md` 用作发布说明。

## 清理

先运行 `.\scripts\clean.ps1 -WhatIf` 查看中间输出，再用 `.\scripts\build.ps1 -Action Clean` 清理。
