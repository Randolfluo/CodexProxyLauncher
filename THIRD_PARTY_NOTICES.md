# 第三方来源说明

## 技术方案参考

- 标题：《Codex Desktop 代理配置实践》
- 作者：Double Young（microyy）
- [原文](https://microyy.github.io/posts/codex-desktop-proxy/)
- 原文标注许可为 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)

本项目的桌面代理启动思路参考上述文章。Rust 启动器与设置界面由本项目实现。本仓库采用 MIT 许可，第三方材料适用各自的原始许可。

复用第三方代码、图标或文档时，应核对适用的许可证，并在对应文件记录来源、许可与更改。分发时一并提供适用的许可与署名。

## 构建依赖

应用使用 [Tauri](https://github.com/tauri-apps/tauri)、[windows-rs](https://github.com/microsoft/windows-rs)、[Serde](https://github.com/serde-rs/serde)、[Tokio](https://github.com/tokio-rs/tokio) 和 [reqwest](https://github.com/seanmonstar/reqwest)。Windows 由系统的 [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) 渲染设置页。Node.js、TypeScript 和 Vite 用于构建前端。

便携 EXE 和安装后的程序均内嵌项目 MIT 许可及本声明。分发版本中的依赖许可文本随构建收录。确切构建依赖版本记录在 `src-tauri/Cargo.lock` 和 `package-lock.json`。
