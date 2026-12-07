# CodexProxyLauncher

**CodexProxyLauncher 是适用于 Windows 11 x64 的 Codex Desktop HTTP 代理启动器。** 填好已有代理的主机和端口，启动器会在打开 Codex 桌面版时传入该地址。HTTP 代理可用时，TUN 模式关闭也能用代理启动。

Codex Desktop HTTP proxy launcher for Windows 11 x64. Start the desktop app through your existing proxy with TUN mode off.

[下载最新 Windows 版 · Download for Windows](https://github.com/Randolfluo/CodexProxyLauncher/releases/latest) · [0.2.2 发行说明](docs/releases/v0.2.2.md) · [Windows 构建与发布](https://github.com/Randolfluo/CodexProxyLauncher/actions/workflows/release.yml)

## 快速开始

先安装 **Microsoft Store 版 Codex Desktop**，打开你的代理软件，记下它提供的 HTTP 代理地址。

1. **下载并打开启动器。** 可以运行安装版，也可以把便携版 EXE 放到固定目录后双击打开设置。
2. **填写地址并检测。** 默认地址 `http://127.0.0.1:7897` 对应代理主机 `127.0.0.1` 和代理端口 `7897`。按你的代理软件提供的地址填写，点击「检测代理」，等「HTTP 代理请求」显示「通过」。
3. **启动 Codex。** 点击「使用代理启动 Codex」。
4. **如果 Codex 已在运行，先保存工作。** 可以手动退出 Codex，也可以开启「重要选项」里的「启动前清理旧进程」，再点击「使用代理启动 Codex」。自动清理会查找进程名含 `codex` 或 `chatgpt` 的候选进程，只结束当前 Windows 会话中来自 Microsoft Store 版 Codex 安装目录的匹配进程。

![Codex Proxy Launcher 设置界面预览](docs/images/settings.png)

可在本地浏览器中试用设置窗口、托盘菜单和关键状态。[界面交互预览](docs/ui-preview.html)

## 安装

Windows 11 x64 版使用 Rust、Tauri 2 和 WebView2。安装版和便携版共用同一套功能。

| 版本 | 下载文件 | 运行要求 |
| --- | --- | --- |
| 便携版 | `CodexProxyLauncher-<version>-win-x64.exe` | Windows 11 x64 和系统 WebView2 Runtime |
| 安装版 | `CodexProxyLauncher-<version>-win-x64-setup.exe` | 为当前用户安装。缺少 WebView2 时，安装程序会联网获取所需运行时。 |

EXE 未签名，可用 `Get-FileHash -Algorithm SHA256` 计算哈希，与对应的 `.exe.sha256` 文件核对。

### 从 0.1.x 升级

新版继续读取 `%LOCALAPPDATA%\CodexProxyLauncher\settings.json` 中的代理和界面设置。如果新版提示另一份启动器正在运行，请从旧版托盘菜单选择「退出启动器」，新版会接着打开。

安装版会把已经登记的登录项迁移到新安装路径。使用便携版时，在设置里查看已登记的路径，再点击「将登录自启切换到此版本」。Windows 的「设置 → 应用 → 启动」也可管理这条启动项。[0.2.1 发行说明](docs/releases/v0.2.1.md)

## 配置 Codex Desktop 的 HTTP 代理

有效的代理设置会自动保存。单击系统托盘中的启动器图标可打开设置。右键菜单会显示当前的代理地址，并随设置中的主题切换。菜单中可以快捷启动 Codex、打开设置或退出启动器。

「检测代理」会先检查 TCP 端口，再测试能否经代理访问 `api.openai.com`。「最近一次启动」显示请求时间和 Windows 的响应。窗口底部显示启动器版本。

「重要选项」里的**启动前清理旧进程**默认关闭。开启后，启动器会在按当前代理设置重新启动 Codex 前结束旧实例，可能中断正在运行的任务。选项旁的问号可查看说明。

点击下方的**清理旧进程…**并确认，可结束当前 Windows 会话中的 Codex 进程。完成后可在需要时手动打开 Codex。

在「启动器选项」中可独立设置窗口行为和自启。

- **登录自启**默认关闭。开启后，Windows 登录时自动运行启动器。
- **静默启动**默认关闭。开启后，登录自启时启动器只在系统托盘运行。
- **登录自启后使用代理启动 Codex**默认关闭。开启后，登录自启时使用已保存的代理启动 Codex。
- **关闭时最小化到托盘**默认开启。关闭此选项后，点关闭按钮或按 Alt+F4 会退出启动器。托盘图标的右键菜单也可退出。

如果原来登记的发行版 EXE 已被删除，将新版 EXE 放在固定目录并双击一次，启动器会把失效的登记更新为当前路径。

### 命令行与快捷方式

两种方式都可启动 Codex 一次。`--proxy` 指定本次使用的代理，省略时使用内置默认地址 `http://127.0.0.1:7897`。

在 EXE 所在目录打开 PowerShell，将文件名和代理地址换成实际值。

```powershell
.\CodexProxyLauncher-0.2.2-win-x64.exe --launch --proxy http://127.0.0.1:7890
```

创建 Windows 快捷方式，在「属性 → 目标」中填写带引号的实际 EXE 路径，后接空格和参数。

```text
"C:\Tools\Codex Proxy Launcher\CodexProxyLauncher-0.2.2-win-x64.exe" --launch --proxy http://127.0.0.1:7890
```

Codex 已运行时，启动器默认提示先退出旧实例。添加 `--restart-running` 会强制结束旧进程后重新启动，可能中断正在运行的任务。

## 从源码构建

在 Windows x64 上准备 PowerShell 7、Rust MSVC 工具链、Microsoft C++ Build Tools、Windows SDK、Node.js 24 和 WebView2。在仓库根目录运行以下命令。[Tauri 构建前置条件](https://v2.tauri.app/start/prerequisites/)

```powershell
.\scripts\build.ps1 -Action Package
```

`Publish` 输出便携 EXE，`Package` 从同一次构建输出便携 EXE 和 NSIS 安装程序。运行 `.\scripts\verify-release.ps1 -WithInstaller` 构建并验证两个产物。[构建说明](scripts/README.md) · [测试说明](tests/README.md)

## 来源与许可

项目采用 MIT 许可。桌面代理启动方案参考 Double Young（microyy）的《Codex Desktop 代理配置实践》（CC BY 4.0）。[MIT 许可](LICENSE) · [第三方来源说明](THIRD_PARTY_NOTICES.md)
