# Unbound Engine Hub

面向 Unbound Engine 生态的桌面游戏库与分发中心（类 Epic Games Launcher / Unity Hub 形态），基于 `unbound-ui` 与 `unbound-updater` 构建。

## 核心能力

- **演示游戏库与在线按需下载**：预置 `unbound-ui/unbound-engine-demo-vampire-survivor` 等演示项目目录，支持一键在线下载、断点续传、SHA-256 校验与文件完整性修复。
- **增量热更新与隔离目录**：演示游戏默认隔离安装至 `%LOCALAPPDATA%\Unbound\EngineHub\Demos\<id>`，与 Hub 本体彻底分离，支持 `unbound-updater` 差分热更新。
- **内置设置页与系统托盘**：复用 `unbound-ui` 内置 `unbound-settings` 组件与系统托盘能力，支持后台 15 分钟定时检查更新、最小化到托盘与单实例唤起。
- **独立安装包与自动发版**：通过 `unbound-installer` 打包 `unbound-engine-hub-setup-windows-x64.exe`，并随 GitHub Release 自动产出 Hub 自更新清单与 `SHA256SUMS.txt`。

## 本地开发

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -- --version
```
