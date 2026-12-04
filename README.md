# Codex Switch

[English](./README_EN.md)

一个基于 Rust 和 GPUI Kit 的本地 Codex 配置管理工具，支持 Windows 和 macOS，方便在不同账号、供应商和模型配置之间切换。

<img src="./docs/screenshot_zh.png" alt="Codex Switch 应用截图" width="1000" />

## 下载

前往 [GitHub Releases](https://github.com/luoluoqixi/codex-switch/releases/latest) 获取最新版本，或直接点击：

| 平台 | 下载 |
| --- | --- |
| Windows | [MSI 安装包](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-windows.msi) |
| macOS | [DMG 安装包](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-macos.dmg) |

## Windows

```sh
cargo bundle --release --format wxsmsi
```

## macOS

`cargo build --release` 仅生成 Unix 可执行文件。
使用 `cargo bundle --release` 生成 .app

```sh
cargo install cargo-bundle --version 0.12.0 --locked
cargo bundle --release
open "target/release/bundle/osx/Codex Switch.app"
```

## 功能

- **多语言**：支持 English 和简体中文。首次启动时检测系统语言，中文系统使用简体中文，其他系统使用英文；在设置中选择语言并保存后立即生效。语言选择会保留，后续启动沿用已保存的选择。

- **配置管理**：查看配置列表、当前使用状态、供应商和模型，支持按名称或备份时间排序。
- **备份与切换**：按名称管理 `config.toml` 和 `auth.json`，切换前自动备份当前文件；切换配置及备份到其他配置目录前需确认。
- **历史版本**：查看、还原或删除指定版本，默认保留最新 10 个版本，数量可在设置中调整。
- **配置编辑**：内置 TOML 编辑器，支持语法高亮、查找和格式校验，也可使用外部程序打开文件。
- **便捷操作**：支持右键菜单、双击切换、多选批量删除，以及快速打开配置和备份目录。
- **ChatGPT 管理**：查看运行状态，打开、关闭或重启应用，并可定位安装位置。
- **托盘与设置**：支持从托盘快速切换配置（切换前需确认）、托盘常驻、开机启动、自定义 ChatGPT 路径和窗口关闭行为。
- **DreamSkin 主题**：在主界面切换、关闭主题，批量导入 ZIP 或背景图片、打开主题目录，并分别调整壁纸浓度、面板透明度及完整主题样式。

## 主题

主题功能源于 [Codex Dream Skin](https://github.com/Fei-Away/Codex-Dream-Skin)，现集成 [Codex Dynamic Skin](https://github.com/CCDawn/Codex-Dynamic-Skin) 共享渲染器的新版兼容与壁纸模式。可从 [DreamSkin 主题库](https://dreamskin.cc/gallery) 下载主题，也可通过主界面的主题库按钮打开。

主题默认关闭。在设置中可指定主题目录；留空时，macOS 应用包使用 `~/Library/Application Support/Codex Switch/Themes`，Windows 使用程序旁的 `Themes`。导入 ZIP 时按根目录（或第一个非点号开头文件夹）的 `manifest.json` 中的 `themeId` 建立主题文件夹，不做版本或哈希校验。手动解压的主题也会自动识别；在下拉框中选择主题后，可通过“效果…”分别调整壁纸浓度、面板透明度，以及切换“应用完整主题样式”。完整样式默认关闭，使用壁纸模式，保留 Codex 原生配色、字体与布局；该模式不加载主题自定义 CSS。点击“应用”后，开关和两个滑条统一保存到本地，所有主题共用，切换主题、关闭后重开或重启应用均保留，不修改主题包。壁纸浓度 100% 为原始壁纸，0% 为隐藏；面板透明度 100% 为透明，0% 为不透明。旧配置会沿用当时所选主题已明确保存的偏好。

开发维护与两库差异见 [主题渲染迁移记录](./docs/theme-renderer-migration.md)。

主题需要 Codex 提供本机调试连接。Windows 会识别属于 Codex 进程的现有端口，兼容 Dynamic Skin 的默认端口；没有调试连接时，请通过本工具打开或重新打开 Codex。多个主题管理器同时控制同一会话可能互相覆盖主题。
