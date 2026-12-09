# 多应用工作区与主题图库

主窗口左侧使用 GPUI Kit 的标准图标按钮组成固定侧栏。悬停提示和无障碍名称显示应用名称。工作区持有 Codex 与 Antigravity 两个页面实体，切换目标后回到原目标时继续保留浏览状态。启动目标为 Codex，沿用已保存的启动页设置。底部的壁纸静音和设置在每个目标页都可访问，窗口关闭、托盘命令和跨目标忙碌拦截统一由工作区协调。关于与版本信息位于设置页。

## 当前目录

| 目录 | 职责 |
| --- | --- |
| `src/app/` | 启动后的窗口与托盘（`shell.rs`）、工作区协调（`workspace.rs`）、独立应用设置窗口（`settings_window.rs` 与 `settings_window/`）、外观、语言、更新、日志和单实例。窗口布局与状态归 `app/window/`。 |
| `src/codex/` | 现有配置与主题界面、Codex 配置薄适配层（`profile_store.rs`，声明 `config.toml` 必填、`auth.json` 可选）、ChatGPT 应用控制（`desktop/`）。DreamSkin、Codex 目标识别、主题应用与当前壁纸运行时暂归 `codex/themes`。 |
| `src/antigravity/` | 独立页面实体（`AntigravityPanel`）、应用控制（`app.rs` 及 Windows／macOS 平台实现：默认路径＋Windows 注册表发现、排除 Antigravity IDE 误匹配、运行状态与已校验 CDP 端口探测（含 Hans 默认端口 `58321`）、清理 `ELECTRON_RUN_AS_NODE`、保留原用户数据目录的调试启动／关闭／重启）、自动本地代理检测（`proxy.rs`，参考 Antigravity-Hans Issue #36）、目标分类与端口进程归属核验（`target.rs`）、内嵌 `Antigravity-Hans` 汉化资源与自定义翻译规则（`localization.rs` 与 `custom_rules_window.rs`，含隐藏应用内浮动按钮与逐窗口还原）、Antigravity 主题状态与 CSS/媒体注入运行时（`themes.rs`、`themes_view.rs` 与 `framing_window.rs`，实现 `ThemeTarget` 并接入 `media_library::ui`，支持主题包/图片/本地视频/Wallpaper Engine 视频、编辑主题、拖拽导入、画面构图调整、零 HTTP `DOM.setFileInputFiles` Blob 传输及全局静音同步），以及单一后台 CDP 会话协调器（`session.rs`，同时驱动汉化与主题的实时探测、多窗口注入、刷新重注与独立还原）。 |
| `src/cdp/` | 无目标业务耦合的通用 CDP 回环传输层（`/json/version` 与 `/json/list` 探测、TOCTOU 双重端口归属校验、WebSocket JSON-RPC、异步事件缓冲）。 |
| `src/media_library.rs` 与 `src/media_library/` | 素材资产层与共享主题 UI 层（不反向依赖 `codex` / `antigravity`）：图片／视频／Wallpaper Engine 扫描、导入、排序、页签、预览、缩略图、壁纸画质预设（`quality.rs`）、主题包目录（`theme_catalog.rs`）、清单与 ZIP 导入（`theme_package.rs`）、列表行和网格卡片（`theme_items.rs`），以及 `media_library/ui/`（`ThemeTarget` trait 与 `TargetCapabilities` 能力描述、`view_prefs.rs` 共享网格/列表几何与偏好持久化、`chrome.rs` 工具栏/拖放提示/五滑块效果栏、`media_items.rs` 统一素材卡片与列表行）。 |
| `src/persistence/` | 纯存储底座，不反向依赖任何目标模块：应用数据路径（`paths.rs`）、支持写入与删除回滚的原子文件操作（`files.rs`）、通用命名配置备份与切换引擎（`profiles.rs`，支持按目标声明必填／可选文件列表）、JSON 状态文件（`state_file.rs`）和应用级设置持久化（`settings.rs`，继续沿用现有 `settings.json` 磁盘路径与格式）。 |
| `src/platform/` | 系统命令、原生模态窗口、提示，以及跨平台回环端口进程归属校验（`process_port.rs`，覆盖 Windows 与 macOS，供 Codex 与 Antigravity 共用）。 |

独立设置窗口已归属 `app/settings_window/`，后续接入 Antigravity 设置项时只需在对应页签追加配置段与校验。

## 素材库、壁纸运行时与目标主题层边界

- **`media_library/`（资产层）**：完全跨目标复用（0% 重写），负责“找、扫、存、看”素材与主题包清单，不含目标 DOM/CSS 注入逻辑。
- **通用壁纸渲染／传输底座（暂居 `codex/themes/`，后续按需上提）**：包括 Wallpaper Engine 的 Web/Scene 离屏渲染与抓帧（`web_wallpaper/`）、基于 CDP `DOM.setFileInputFiles` 的大视频无 HTTP 传输（`video_transfer.rs`）、画质预设（已迁至 `media_library/quality.rs`）及底层 CDP 连接与端口归属校验。
- **各目标 `themes/`（薄适配层）**：只负责该目标专属的 DOM/CSS 注入脚本（如 Codex 的 `assets/dreamskin/*`）、目标自身生效状态与参数持久化、以及接入该目标的 CDP 会话协调器。未来 Antigravity 接入主题时，不需要重写素材库、视频传输或 Web/Scene 渲染器。

## Agent 主题页与自定义页面

Codex 和 Antigravity 可以组合一套 Agent 主题页。四库共享素材来源和条目，图库用素材路径和类型表达选中项。

- **两个状态归属。** 同一素材库由应用层持有单一数据源，各目标页面持有自己的页签、选中项和滚动位置，并持久化各自生效的主题和效果。Codex 历史选择 ID 的解析留在 Codex 模块。
- **按条目暴露能力。** Wallpaper Engine 的 Video、Scene、Web 分别由目标判断是否可应用。共享层只识别素材格式和来源，应用可用性、调整项和失败原因由目标提供（后续拆开 `MediaEntry::can_apply` 与 `can_adjust` 的等价关系）。
- **主题包与样式按目标解释。** 清单和图片引用共用解析，但 `theme.css` 等目标专属样式需按目标隔离。
- **自定义页面直接组合素材组件。** 将来的系统桌面模块可以由工作区直接挂载自己的页面，仅使用照片、视频和它能播放的 Wallpaper Engine 类型。

## Rust 接口与迁移顺序

工作区使用 `Target` 枚举显式组合内置目标。只在真正出现两个调用方时提炼小接口，避免过早抽象：

1. **Phase 1（已完成）**：将 `WallpaperPerformance` 迁入 `media_library::quality`，拆分 `persistence::settings`、通用配置备份切换引擎 `persistence::profiles`（支持必填／可选文件列表，Codex 的 `auth.json` 调整为可选）与 `codex::profile_store`，消除下层反向依赖；将 `AntigravityPanel` 升为 GPUI 实体，由 `Workspace` 统一协调跨目标忙碌拦截、退出与错误路由；将设置窗口独立迁至 `app/settings_window`；并将托盘右键菜单中的 Codex 专属项收拢至 `Codex` 子菜单。
2. **Phase 2（已完成）**：落地跨平台端口进程归属校验（`platform/process_port.rs`，Windows + macOS）与通用 CDP 传输层（`cdp/client.rs`）；在 `antigravity/app.rs` 与 `antigravity/proxy.rs` 完成参考 `Antigravity-Hans` 的安装发现（含 Windows 注册表回退与 macOS 排除 `Antigravity IDE.app`）、运行状态、已校验 CDP 端口探测（覆盖 `58321` 等端口）、清理 `ELECTRON_RUN_AS_NODE` 并保留原用户数据目录的调试启动／关闭／重启，以及可选自动本地代理检测与启动前连通性校验；在设置窗口补充 `antigravityAppPath` 与 `antigravityUseProxy` 配置；并在 `AntigravityPanel` 完成顶部控制栏、状态指示与「界面语言／主题」子页签骨架。
3. **Phase 3（已完成）**：扩展 `tools/sync-antigravity-hans.mjs` 同步主 overlay 与 `swarm-overlay.js` 并内嵌至 `assets/antigravity-hans/`；新增 `antigravity/target.rs`（主窗口／闪屏页／Swarm iframe 分类及进程树端口归属核验）、`antigravity/localization.rs`（指纹计算、隐藏应用内浮动入口、`选项名保留英文`、自定义翻译名单解析与逐窗口还原脚本）与 `antigravity/session.rs`（单一后台 CDP 协调器：无子进程纯原生探测、启动即检测已翻译实例、刷新重注、关闭逐窗口还原）；在「界面语言」页签落地开关、自定义翻译编辑器、一键恢复原文、关于汉化与 GitHub 链接，并补齐 mock CDP 全生命周期与 GPUI UI 测试。
4. **Phase 4（已完成）**：完成 Antigravity 2.38.0 真实 DOM/CSS 变量（`--background` / `--sidebar` / `--shell-canvas` / `--card` / `.surface-composer-card` / `[data-testid="autoscroll-viewport"]`）与隔离边界实测；新增 `antigravity/themes.rs`（独立 `antigravity-theme-state.json` 持久化、主题包/图片/本地视频/Wallpaper Engine 视频载荷与指纹计算、单层半透明 CSS、上翻遮挡监听与独立还原脚本）与 `antigravity/framing_window.rs`（独立画面构图与效果调整窗）；将主题通道接入统一 `AntigravitySession` 单连接协调器；并在 `media_library/ui/` 提炼共享主题 UI 公共层与 `ThemeTarget` / `TargetCapabilities` 能力抽象，由 Codex 与 Antigravity 共同驱动四库几何布局、拖放导入、工具栏、编辑主题、五滑块效果栏与素材卡片/列表行，消除两套主题页的视觉与交互分叉。后续可按需在 Phase 4.2 将 `web_wallpaper` 离屏渲染上提以支持 Antigravity 使用 Web/Scene 壁纸。

## 同步 Hans 资源

运行以下命令拉取 GitHub 默认分支的最新提交。可以用 `--ref` 指定 tag 或提交，或用 `--repo /path/to/Antigravity-Hans` 读取本地克隆所选提交。

```sh
node tools/sync-antigravity-hans.mjs
```

按提交保存到 `vendor/antigravity-hans/<commit>/`。快照含主 overlay、对应引擎和规则、词库、来源及 SHA-256。脚本解析 JSON、检查主 overlay 的 JS 语法，并在全部文件通过检查后写入快照。当前计划通过内嵌方式集成，后续若上游许可证变动再按需调整。
