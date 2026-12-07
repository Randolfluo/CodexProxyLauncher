# 测试

在 Windows 上用 PowerShell 7 从仓库根目录运行 `.\scripts\verify-release.ps1 -WithInstaller`。该脚本运行前端检查、Rust 格式和 Clippy、Rust 测试、文档检查，并用最终的便携 EXE 验证原有命令行参数、退出码和纯诊断行为。

## 自动验证

- Rust 测试通过临时注册表键验证登录登记迁移、参数保留和失败路径，通过独立命名对象验证同一 EXE 唤起、旧版占用和异常退出后的交接。其他测试覆盖旧 JSON 设置、Store 进程识别、清理规则和并发限制。清理与重启场景使用替身。
- 回环代理测试分别验证 HTTP CONNECT 407、拒绝建立 HTTPS 隧道和请求超时。
- `npm test` 验证桌面和浏览器预览共用的设置、托盘菜单、主题、弹窗及无障碍引用。
- `release-assets.ps1` 检查 EXE 版本、哈希、PE 架构、每显示器 DPI 声明和内嵌许可。
- `verify-release.ps1 -WithInstaller` 会运行隔离的 NSIS 钩子测试，验证安装目标路径、参数和退出码。也可单独运行 `installer-hook.ps1`，必要时用 `-Compiler` 指定 `makensis.exe`。

## 交互式 Windows 验证

```powershell
.\tests\desktop-smoke.ps1 -Executable .\artifacts\release\CodexProxyLauncher-0.2.2-win-x64.exe -KeepOpen
```

该测试用便携 EXE 先静默进入托盘，再启动第二个进程并确认由原进程显示设置窗口，同时读取实际窗口的 DPI 感知和进程工作集。测试前先退出正在运行的启动器。

用真实窗口检查浅色、深色、跟随系统、窄窗口和跨屏 DPI、帮助说明、清理确认与取消。检查关闭到托盘后，右键菜单应靠近通知区域并显示实际代理地址。验证主题同步、无效地址时禁用启动、Esc 和点击外部收起菜单，以及从菜单打开设置和退出。在独立的测试会话验证真实 Codex 重启。

可在浏览器中打开 [界面交互预览](../docs/ui-preview.html)，切换演示状态检查代理失败、启动反馈及清理失败详情。

升级验收使用专用 Windows 测试账号。打开旧版的「登录自启」，关闭测试账号的「登录自启后使用代理启动 Codex」，让旧版留在托盘。安装新版时跳过立即打开，在注册表确认登录项指向安装目录。打开新版并从托盘退出旧版，核对新版自动显示设置。另用便携版测试「将登录自启切换到此版本」。

让测试账号注销后重新登录，核对实际启动进程的 EXE 路径和版本。分别让 Windows「启动应用」禁用这条登记及在旧版中关闭登录自启，验证两种状态的升级行为。
