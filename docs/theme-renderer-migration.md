# 主题渲染迁移记录

本次比较对象是本地 Codex-Dream-Skin 与 Codex-Dynamic-Skin 快照，以及 Codex Switch 原有集成。原集成的生成资产来自 Dream Skin 1.5.21；本次采用 Dynamic Skin 的共享源，其 Windows 版本文件标记为 1.9.2。这些版本表示本地来源，不代表在线最新版本。

## 主要差异与落地方式

| 方面 | Codex Switch 原有集成 | Dynamic Skin 的改进及本次实现 |
| --- | --- | --- |
| 资源组织 | 两个平台共用 Windows 生成资产 | 保留共享源，通过同一生成器输出 Windows 与 macOS 资产，Rust 按目标平台选择 |
| 新版类名 | MainContentSurface、ComposerLayoutRoot 等选择器依赖旧下划线形式 | 使用不依赖下划线及完整 hash 的模块名子串，兼容旧、新形式 |
| 顶栏 | 旧装饰锚点可能影响结构检查 | 补充 header.h-toolbar / header.draggable 兜底；顶栏设为非必需，缺失时只降级装饰 |
| 会话与输入框 | 旧版壳、工具栏及渐变处理 | 同步主表面、输入框 Root/Footer、消息语义边界与顶部渐变适配 |
| 顶部渐变 | 简单属性匹配可能误伤路由容器 | 属性形式限定无子元素的遮罩，避免隐藏会话或输入框 |
| 侧边对话 | 缺少新版浮动面板锚点 | 增加 app-shell-panel-background 令牌类匹配，覆盖浮动停靠面板 |
| 主题模式 | 以完整主题样式为主 | 支持 full 与 wallpaper-only，默认关闭完整主题样式；效果设置全局保存 |
| 壁纸与面板透明度 | 只有面板表面 alpha | 两个独立滑条；静态壁纸以独立背景遮罩调节浓度，壁纸模式仍在 #root 单层绘制面板 alpha |
| DOM 更新恢复 | 原有监听与重试 | 采用分叉版恢复心跳及相关生命周期处理；显式关闭主题时额外停止心跳，避免关闭后自行恢复 |
| CDP 就绪检测 | 独立维护旧选择器 | 从同一 selectors.json 生成 probe.js，避免探测与实际渲染失配 |

选择器来源中的 Codex 版本与验证证据保留在 assets/dreamskin/source/selectors.json。分叉版明确记录了部分平台与版本的验证空白；继承这些适配并不等于本工程已完成全部对应实机验证。

## 使用与兼容行为

选择主题后打开“效果…”。“应用完整主题样式”默认关闭，使用 wallpaper-only，仅展示壁纸及透明表面，保留 Codex 原生配色、字体与布局；主动勾选后使用 full。两个滑条在两种模式中均可使用：壁纸浓度 0% 隐藏壁纸、100% 显示原始壁纸；面板透明度 0% 为不透明表面、100% 为透明表面。

2026-12-05 按用户要求改为全局效果偏好：默认完整样式关闭、壁纸浓度 100%、面板透明度 30%。点击“应用”后保存，切换主题、关闭主题、重新开启及重启 Switch 都沿用这些值。作者的 ui、面板 alpha 或 media.opacity 不覆盖用户的效果设置。

偏好写入原有 theme-state.json 的 effects 对象，包含 fullUi、panelTransparency、wallpaperReveal。首次读取旧版状态时，把当时选中主题的显式 fullUi / transparency 偏好迁移为全局设置；没有显式值时使用新默认值，不从其他主题随机挑选。旧配置中用户明确保存过的开启状态会保留。调整效果不会修改主题包的 theme.json 或 theme.css。

壁纸浓度由 media.opacity 传入共享渲染器。静态图片在原背景层内添加原生/主题底色遮罩，覆盖比例为 1 - 浓度；同时保留原图的定位与缩放槽位。此遮罩不修改面板 alpha、文本 opacity 或交互控件。媒体层参数在初始化和恢复时同步，双端生成资产保持一致。

wallpaper-only 不加载作者自定义 CSS，避免自定义配色或布局覆盖原生界面。完整主题模式继续沿用原有作者 CSS 编译流程。本次没有改变 ZIP 校验、主题库或导入策略。

## 本地适配与范围

- 保留 Codex Switch 原有的 macOS 原生背景层清理。
- 壁纸模式清理新版输入框底色，同时保留其原生边框、圆角与几何；没有照搬分叉版固定深色填充、强制圆角和阴影。
- 资源卡片与 diff 表面同样避免额外深色叠层；用户消息的轻微底色基于原生文本颜色。
- 内置兼容覆盖映射为空。本次没有接入远程兼容 profile：本地分叉快照中的远程配置选择器落后于共享源，不应覆盖已经更新的内置选择器。
- 保留回环 CDP 与进程身份校验。Windows 从系统监听表发现属于已识别 Codex 的调试端口，兼容本工具的 9347、Dynamic Skin 的 9335 及其避让端口；连接后按会话固定端口。macOS 保留 9347，并兼容 9335。
- Windows 启动时优先直接运行已校验的 EXE。Dynamic Skin 已记录新版 Store 包激活可能把调试参数转换为 codex:// 导航；原先优先 ActivateApplication 的路径不能可靠开启调试口。仅没有可用 EXE 路径时保留包激活回退，启动后仍须验证端口。
- 静态图片不需要分叉版为视频流增加的 CSP bypass 或 reload，本次不添加这两项操作。
- 此次覆盖静态图片与主题 CSS。视频导入、MP4/WebM 本地流服务、Wallpaper Engine 场景管理需要独立的媒体基础设施，不在此次实现中。

## 源码与维护

共享源在 assets/dreamskin/source/。日常修改入口是 renderer-inject.js、dream-skin.css、selectors.json 与 probe.js。运行：

    node tools/dreamskin/sync.mjs
    node tools/dreamskin/sync.mjs --check
    node tools/dreamskin/test.mjs

生成器统一替换选择器、CSS 谓词缓存与内置兼容映射。Windows 生成文件位于 assets/dreamskin/，macOS 生成文件位于 assets/dreamskin/macos/；不要手工维护两份不同的渲染器。Node 仅用于开发阶段的生成与测试，用户运行 Codex Switch 不需要 Node。

Rust 入口为 src/codex/themes/payload.rs（平台资源、模式及清理）、src/codex/themes.rs（状态与偏好）、src/codex/themes/cdp.rs（共享就绪探测）和 src/codex/themes/image_import.rs（图片默认模式）。效果界面位于 src/codex/view/theme_controls.rs。

## 验证记录

- Windows 与 macOS 生成结果均通过同步检查。
- 两个平台均运行渲染器 VM/模拟 DOM 回归套件，以及 Codex Switch 额外集成测试；覆盖 full → wallpaper-only → full、透明度与配色释放、adoptedStyleSheets 与 style 节点回退、缺失顶栏、关闭后不复活及重新开启。
- Rust 自动测试：81 通过、4 个实机/预览测试默认忽略、0 失败。新增测试以模拟 worker 验证全局设置在切换主题、关闭主题、服务重建及首次快照前直接选择时保留；覆盖旧配置迁移、错误值、磁盘/传输失败回退及两个 payload 参数独立。模拟 worker 不创建 CDP runtime。
- 先前端口修复的只读发现测试已单独通过，确认本机实际端口 9335，应用状态检测同样返回可用；仅请求 HTTP 版本与目标清单，不执行脚本或重启。
- 先前单滑条版本在临时配置目录验证过复选框切换、应用、40% 透明度保留、偏好落盘、主题作者文件未改及重新打开弹窗。此次双滑条通过独立原生预览检查正常窗口的文字、控件和按钮布局。自动化助手随后反复报告窗口边界变化，未据此宣称完成键盘交互验证；隔离预览进程已退出，未向实际 Codex 注入主题。
- 尚未验证实际 Codex 中的页面视觉效果；macOS 未做原生构建与实机验证，仅验证了对应生成脚本及模拟 DOM 行为。

后续实机验收建议覆盖首页、长会话、侧栏折叠、输入框、侧边对话、设置页、深浅色切换、主题关闭和 Codex 重启恢复。尤其应核对原生输入框几何、面板是否仍有不透明残留，以及关闭后是否保持官方外观。

### 调试入口状态差异

此前 Codex Switch 的状态检测、HTTP 请求与 WebSocket 校验全部写死 9347；Dynamic Skin 默认启动并连接 9335，因此其界面可显示已连接，而 Codex Switch 仍显示调试入口关闭。状态里的“关”实际表示没有找到本工具支持的入口，不代表 Codex 完全没有开启 CDP。以上端口发现修复同时覆盖状态检测与主题线程，避免只改标签而仍无法注入。

调试端口发现不会启动或重启应用。若 Codex 本身没有任何调试端口，仍需用本工具打开或重新打开一次。多个主题管理器同时控制同一 Codex 会话可能互相覆盖主题，应只保留一个主题控制方。此次未对真实会话执行主题注入或关闭/重启操作，Store 直接启动路径仍待用户主动启动时实机验收。

## 图片／视频库与缩略图补充（2026-12-05）

视频库现已接入纯背景应用、静音循环、窗口隐藏／壁纸浓度为零时暂停、画面位置与缩放、全局透明度及重启恢复。Wallpaper Engine 仍仅支持浏览。启动时根据保存的背景类型选择主题子页签，随后刷新不会重置用户选择。

本地视频借鉴分叉版的 CDP 分块传输，通过页面 Blob 播放。Rust 每次发送最多 256 KiB 原始数据，单文件上限 512 MiB，不把视频数据写入启动脚本；切换前等待首帧解码，失败则保留原背景并恢复后台脚本。效果／构图调整复用已传输的 Blob；切换或关闭时释放 Blob URL、暂停并卸载 video 元素。文件源使用路径、长度与修改时间识别，传输前后校验以拒绝中途替换的文件。没有采用场景直播专用的 CSP bypass 或 reload，也没有引入本地 HTTP 服务。

四个库共用独立的磁盘缩略图模块 src/media_library/thumbnail_cache.rs，最大 480×320，后台生成，缓存键包含源路径及元数据。Windows 使用系统 Shell 的 THUMBNAILONLY 提取真实视频预览，macOS 使用 Quick Look；缺少解码器时回退占位图。缓存位于用户缓存目录的 codex-switch 子目录并按库隔离。重建仅移除指定库旧缓存、重新生成当前资源预览并更新 GPUI 资源版本；设置提供打开缓存目录入口。缓存损坏和源文件替换均会重新生成预览。

新增自动回归覆盖视频恢复、效果偏好保留、主题／图片／视频互切、传输失败回退、首次快照前切换、分块传输及中途文件变更、缩略图持久化／损坏恢复／库隔离，以及双平台渲染器的本地 Blob 生命周期。实机 UI、系统视频解码与缩略图质量由用户验收，未向真实 Codex 会话注入或控制进程。

## 来源

原始项目：Fei-Away/Codex-Dream-Skin。分叉项目：CCDawn/Codex-Dynamic-Skin。保留的 MIT 许可与来源说明见 assets/dreamskin/LICENSE 和 assets/dreamskin/README.md。
