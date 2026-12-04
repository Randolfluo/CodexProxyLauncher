# 测试

在 Windows 上用 PowerShell 7 从仓库根目录运行 `.\scripts\verify-release.ps1 -WithInstaller`。该脚本运行前端检查、Rust 格式和 Clippy、Rust 测试、文档检查，并用最终的便携 EXE 验证原有命令行参数、退出码和纯诊断行为。

## 自动验证

- Rust 测试覆盖旧 JSON 设置、无效代理时保留有效设置、Windows 登录登记和修复、单实例命名对象、Store 进程识别与清理规则、并发限制和状态反馈。清理与重启场景使用替身，另用当前测试进程核对真实 Windows 进程句柄。
- 回环代理测试分别验证 HTTP CONNECT 407、拒绝建立 HTTPS 隧道和请求超时。
- `npm test` 验证桌面和浏览器预览共用的布局、主题、弹窗及无障碍引用。
- `release-assets.ps1` 检查 EXE 版本、哈希、PE 架构、每显示器 DPI 声明和内嵌许可。

## 交互式 Windows 验证

```powershell
.\tests\desktop-smoke.ps1 -Executable .\artifacts\release\CodexProxyLauncher-0.2.0-win-x64.exe -KeepOpen
```

该测试用便携 EXE 先静默进入托盘，再启动第二个进程并确认由原进程显示设置窗口，同时读取实际窗口的 DPI 感知和进程工作集。测试前先退出正在运行的启动器。

用真实窗口检查浅色、深色、跟随系统、窄窗口和跨屏 DPI、帮助说明、清理确认与取消。检查关闭到托盘、托盘右键操作和退出。需要验证真实 Codex 重启时，先保存好当前工作，并安排在独立的测试会话操作。

可在浏览器中打开 [界面交互预览](../docs/ui-preview.html)，切换演示状态检查代理失败、启动反馈及清理失败详情。
