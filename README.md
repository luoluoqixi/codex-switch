# Codex Switch

[English](./README_EN.md)

基于 Rust 和 GPUI Kit 的本地 Codex 与 Antigravity 配置、汉化和背景管理工具，支持 Windows 和 macOS。可备份并切换 Codex 的账号、供应商和模型配置；也可为 Codex 和 Antigravity 桌面版共用同一套主题包、图片、视频及 Wallpaper Engine（Video、Web、Scene）壁纸，并为 Antigravity 提供动态中文界面。

<img src="./docs/profiles-zh.jpg" alt="Codex 配置切换页，展示三条隔离的演示配置" width="1000" />

## 下载与开始使用

从 [GitHub Releases](https://github.com/luoluoqixi/codex-switch/releases/latest) 下载：

| 平台 | 安装包 |
| --- | --- |
| Windows x64 | [MSI](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-windows.msi) |
| macOS（Apple Silicon 和 Intel） | [DMG](https://github.com/luoluoqixi/codex-switch/releases/latest/download/codex-switch-macos.dmg) |

### macOS 首次打开（提示“已损坏”或无法验证开发者）

当前发布流程未使用 Apple Developer ID 签名，也未经过 Apple 公证。首次打开下载的应用时，macOS 可能阻止运行；如果看到“‘Codex Switch.app’已损坏，无法打开。你应该将它移到废纸篓。”等提示，请按以下步骤处理。仅凭此提示无法确认文件是否真的损坏。

1. 打开 DMG，将 `Codex Switch.app` 拖入“应用程序”（`/Applications`），再从“应用程序”中启动。
2. 如果提示无法验证开发者或 Apple 无法检查恶意软件，可在尝试启动后，前往“系统设置 → 隐私与安全性”，找到该应用并点击“仍要打开”（如果显示）。
3. 如果仍提示“已损坏”，**仅在确认应用来自本仓库的 GitHub Releases 且信任该应用时**，打开“终端”，执行：

   ```sh
   xattr -dr com.apple.quarantine "/Applications/Codex Switch.app"
   open "/Applications/Codex Switch.app"
   ```

   第一条命令仅递归移除此应用的下载隔离标记，不会验证或修复文件完整性。若安装在其他位置，请替换两条命令中的路径；路径包含空格，需保留引号。

如果出现 `No such file or directory`，请检查应用是否已复制到上述路径。如果仍无法启动，请删除这份应用并从 Releases 重新下载；再次失败时，请提交 Issue 并附上 macOS 版本、应用版本及完整提示。

Apple 对这些提示及“仍要打开”的说明见[在 Mac 上安全地打开 App](https://support.apple.com/zh-cn/102445)。

### 开始使用

1. 启动后，左侧栏可在 Codex 与 Antigravity 之间切换。Codex：在“配置切换”中为当前的 `config.toml` 和 `auth.json` 新建一个命名备份。
2. 选中其他配置，点击切换或双击该项；确认后切换前会自动备份当前文件。
3. 在“主题”中选择资源库，双击背景或使用应用按钮。主题需要应用的本机调试连接；未连接时，通过本工具打开或重新打开 Codex 或 Antigravity。
4. Antigravity：在“界面语言”页开启中文界面，在“主题”页选择与 Codex 共用的主题、图片、视频或 Wallpaper Engine 壁纸。详见下文 [Antigravity](#antigravity)。

默认配置目录为用户目录下的 `.codex`。需要管理其他目录时，可使用 `codex-switch --codex-dir "配置目录"` 启动。

## 配置管理

- **命名备份**：查看供应商、模型、当前使用状态，按名称或备份时间排序；支持多选删除、右键菜单和打开目录。
- **历史版本**：查看、还原或删除指定版本，默认保留最新 10 个，可在设置中更改。
- **配置编辑**：默认打开“可视化”，可编辑默认模型、审查模型、推理强度、联网搜索及常用功能开关，管理多个服务商及请求头。高级字段在 `config.toml` 页签编辑。`auth.json` 单独保存。可视化与源码共用草稿，点击保存或按 Ctrl+S（macOS 为 ⌘S）才会写入当前文件。
- **获取模型列表** 使用当前草稿中的地址、令牌和请求头，只有点击按钮才发起请求。Codex 使用同源的 `model_catalog_url` 或在 `base_url` 后追加 `/models`。Antigravity 按协议请求 `/v1beta/models` 或 `/v1/models`。远程地址使用 HTTPS，本机回环地址也可使用 HTTP。获取失败仍可手动填写模型。
- **密钥保护** 配置和备份可能含明文令牌，请妥善保管，避免分享或提交到版本库。
- **应用控制**：查看 ChatGPT 运行状态、打开、关闭、重启或定位安装目录；关闭和重启需确认。
- **托盘**：显示主窗口、全局静音、设置，以及 `Codex` 与 `Antigravity` 两个子菜单。`Codex` 子菜单可管理 ChatGPT、切换配置、打开配置目录，并切换主题、图片、视频和 Wallpaper Engine。

## Antigravity

<img src="./docs/antigravity.png" alt="Antigravity 界面效果截图" width="1000" />

左侧栏点击 Antigravity 图标进入。顶部显示运行状态与调试端口，可打开、关闭、重启（带调试连接）或定位安装目录；关闭和重启需确认。重启时可选自动识别本机代理（设置中开启），并保留原用户数据目录，不影响登录和工作区。

- **配置切换** 可新建命名备份、查看历史和恢复版本，支持托盘切换。切换前自动备份，整份恢复 `~/.gemini/config/config.json`，包括插件和权限。不会切换 Google 登录凭据。保存或切换后请手动重启 Antigravity。
- **可视化编辑** 开启模型网关后可填写地址、API Key、协议（默认 `genai`，可选 `openai`）和请求头，获取或手动添加模型并设置默认模型。关闭网关会保留已填写的配置。管理员策略或已有的 `AGY_LLM_GATEWAY_*` 环境变量可能覆盖文件设置。
- **界面语言**：内嵌 [Antigravity-Hans](https://github.com/yuexps/Antigravity-Hans) 动态汉化，启动时自动识别已翻译实例，开关立即生效，关闭时逐窗口还原英文。可选“选项名保留英文”、自定义翻译名单（`原文 = 译文` 覆盖，单独 `原文` 强制保留英文）并一键恢复英文原文。Antigravity 窗口内自带的浮动入口已隐藏，统一在本工具中管理。
- **主题**：与 Codex 共用同一套资源库、来源管理、排序和缩略图缓存（含 Wallpaper Engine 的 Video、Web、Scene），页面布局、键盘操作（方向键、Enter 应用、Delete 删除、Space 勾选、Ctrl/Command+A 全选、F2 编辑或调整画面）与 Codex 保持一致。Antigravity 单独保存当前背景和效果，支持面板、主题、模糊、输入框透明度，以及播放控制（上一个／下一个、暂停、进度、倍速、音量）。
- **同步**：在任一端导入或删除图片、视频、主题后，另一端的列表和托盘菜单立即刷新。
- **托盘**：`Antigravity` 子菜单支持重启、关闭、开关中文界面，并切换主题、图片、视频和 Wallpaper Engine（含“关闭主题”）。
- Windows 和 macOS 均可使用 Web 与 Scene 动态壁纸，渲染方式与 Codex 相同。

<img src="./docs/antigravity-language-zh.jpg" alt="Antigravity 界面语言页" width="1000" />

<img src="./docs/antigravity-themes-zh.jpg" alt="Antigravity 主题页，与 Codex 共用素材库" width="1000" />

<details>
<summary>查看 Antigravity 的 Wallpaper Engine 库截图</summary>

<img src="./docs/antigravity-wallpaper-engine-zh.jpg" alt="Antigravity 的 Wallpaper Engine 库" width="1000" />

</details>

## 主题与媒体库

主题页包含四个资源库：

| 资源库 | 来源与支持范围 | 管理能力 |
| --- | --- | --- |
| 主题库 | DreamSkin 主题包，支持 ZIP 导入、背景图片导入和手动放入主题目录 | 切换、编辑主题（基本信息、颜色、CSS）、打开目录、多选删除 |
| 图片库 | PNG、JPEG、WebP、BMP 静态图片 | 应用、调整画面、编辑样式、打开目录、多选删除源文件 |
| 视频库 | MP4、WebM、MKV、MOV、M4V、AVI；实际播放取决于 Codex 解码器 | 应用、调整画面、编辑样式、静音、打开目录、多选删除源文件 |
| Wallpaper Engine | 读取 Steam 创意工坊项目，macOS 还可读取 Wallpaper Machine 主题库；Windows 和 macOS 均支持 Video、Web 和 Scene | 按类型筛选、应用、调整画面、编辑样式、打开目录；不提供删除或多选 |

<img src="./docs/themes-zh.jpg" alt="主题库宫格视图与背景效果控件" width="1000" />

<details>
<summary>查看 Wallpaper Engine 库截图</summary>

<img src="./docs/wallpaper-engine-zh.jpg" alt="Wallpaper Engine 库宫格视图与类型筛选" width="1000" />

</details>

### 浏览、排序与删除

- 可将主题 ZIP 或背景图片拖入主题库导入，也可将图片或视频拖入对应库；工具栏的“导入…”按钮也可选择文件。文件会复制到该库的默认目录，不覆盖原有文件。图片库和视频库可按来源文件夹筛选。主题库的“下载主题”打开 [DreamSkin 主题库](https://dreamskin.cc/gallery)。
- 四个库共用列表／宫格切换和大小滑条，默认宫格；展示方式、两种视图的大小和排序选择会保留到下次启动。库标题旁的问号图标悬停显示拖放导入提示。
- 排序支持名称升序／降序、修改时间新到旧／旧到新、创建时间新到旧／旧到新。主题修改时间取 `theme.json`，Wallpaper Engine 取 `project.json`；创建时间取主题或项目目录，普通媒体取文件时间。无法读取的时间排在末尾。
- “定位当前背景”会切换到正在使用的背景所属库，选中并滚动到对应项；“关闭主题”图标按钮恢复默认外观。启动时子页签也会跟随当前背景。
- 主题库、图片库和视频库点击大小滑条左侧的“选择”图标进入多选，图标变为对勾（完成），同时出现可切换的“全选／取消全选”按钮；支持批量删除，也可右键删除单项。列表获得焦点时，Ctrl/Command+A 全选，空格切换勾选，Delete 发起删除，Enter 应用，F2 编辑或调整画面。
- 右键菜单的应用项在四个库统一显示为“应用”。
- **图片和视频删除会永久删除来源目录中的源文件，需二次确认；正在使用的文件会先关闭背景。** 移除“来源”只停止读取该目录，不删除文件。Wallpaper Engine 文件由外部程序管理，本工具不提供删除入口。
- 视频库和 Wallpaper Engine video 的卡片悬停详情、列表及提示中显示原视频分辨率和大小（MB，按 1024² 字节折算），读取不到的元数据会省略。

### 来源管理

主题、图片和视频默认读取 `~/.codex-switch/` 下的 `Themes`、`ThemeImages` 和 `ThemeVideos`。可在设置中查看、打开或更改默认路径，也可在图片库和视频库的“来源管理…”中添加、移除、更改或打开额外目录。默认来源不可移除。目录递归扫描，重叠来源中的文件只显示一次。

Windows 程序旁的同名目录及 macOS 旧版 `~/Library/Application Support/Codex Switch/` 下的资源目录仍会作为只读来源扫描，无需搬动已有文件。macOS 不自动扫描程序旁的目录。正在使用的主题如果无法写入改动，可以临时应用，切换主题或退出后失效。

Wallpaper Engine 主题库会通过 Steam 安装目录和 `libraryfolders.vdf` 发现创意工坊项目；macOS 还会自动读取 `~/Library/Application Support/WallpaperMachine/Library`。可单独配置主题库默认目录，或添加额外来源；支持识别 video、web、scene 和非数字名称的项目文件夹。

macOS 的“打开 Wallpaper Engine”会自动发现并启动 Wallpaper Machine；未安装时，会在应用内提示并提供下载链接。设置中的“Wallpaper Engine 程序路径”可覆盖自动发现，仅影响此启动按钮，与主题库目录独立。

video、scene 和 web 播放控制区位于底部操作栏右侧：上一个／下一个壁纸、暂停／继续、音量（悬停 0.1 秒弹出音量层，点击静音）；视频还提供倍速按钮（默认显示“倍速”，其他倍速显示如 1.2×，弹出层内可一键还原 1.0×）和进度条。手动暂停保留当前画面，切换窗口不会自动继续。scene、web 没有固定时长，不显示可拖动的时间轴。

默认允许后台播放，包括 Codex 全屏后切换到其他桌面时继续播放视频声音。在「设置 → 性能」开启“后台暂停播放”可降低后台开销：窗口不可见时暂停，返回后继续；该设置不会覆盖手动暂停。

### Wallpaper Engine 的 Web 与 Scene

Windows 和 macOS 都可直接应用 Web 和 Scene 项目。Windows 使用 WebView2，macOS 使用系统 WKWebView，均在后台运行随程序附带的 WebWallGL。Web 壁纸使用沙箱 iframe，Scene 读取本地 `.pkg`。渲染画面传到 Codex，无需额外的可见窗口，也不修改 Codex 的 CSP。Windows 上若启动 WebView2 失败，错误弹窗会提供[微软官方下载或更新入口](https://developer.microsoft.com/microsoft-edge/webview2/#download)。其他背景模式无需 WebView2。

「设置 → 性能」可选择 540p、720p、1080p 或 4K 画质预设，并将帧率上限设为 15、20、24、30、45 或 60 FPS。默认使用均衡预设（720p、30 FPS）。Scene 还可单独调整粒子、后处理、视频纹理缩放和抗锯齿。保存影响当前壁纸的渲染设置时会重新加载壁纸。

壁纸支持鼠标悬停和点击、按项目保存的画面调整，以及与视频库共用的静音和音量。Web 壁纸在鼠标离开后可能保留悬停状态。当前不加载远程资源或 Wallpaper Engine 共享素材，也不执行 SceneScript，因此部分项目可能显示不完整。

### 背景效果与画面调整

<img src="./docs/codex.jpg" alt="Codex 桌面应用使用自定义背景后的效果" width="1000" />

- **完整主题样式默认关闭**，使用壁纸模式，保留 Codex 原生配色、字体和布局，不加载主题自定义 CSS。主题库、图片库、视频库和 Wallpaper Engine 的全部类型（Video、Web、Scene）都可开启完整样式。主题共用一个开关；图片、视频和壁纸各自独立，并通过“编辑样式…”维护自己的 `theme.json` 扩展字段和 `theme.css`，它们保存在 `~/.codex-switch/` 下而不是媒体文件旁边，文件移动或重命名后失效。
- 面板、主题、模糊和输入框以紧凑按钮显示当前数值（如“面板 100%”），点击弹出滑条调节；输入框同时包含默认和上翻两档透明度。在按钮上滚动鼠标滚轮可微调（面板和主题 ±5%，模糊 ±1px），停止滚动约 0.5 秒后再应用。面板 0% 不透明、100% 透明；背景浓度 0% 隐藏、100% 为原始画面。松手后应用。效果与完整样式偏好保存在本地，切换背景及重启后保留，不修改主题包。
- 仅修改透明度时直接更新现有渲染状态，不重新读取背景或重建主题样式、播放器；切换完整主题样式时仍需重新应用。
- 编辑器只提供“基本信息”和 `theme.css` 两个页签：名称、背景、外观、安全区域、任务模式、焦点以及 10 个调色板颜色（背景、面板、强调色、文字等，用颜色选择器点选，点 × 清除后由壁纸自动推导）都在基本信息里直接填写，`theme.json` 由程序维护，不再手动编辑。“重置”对主题包会放弃未保存的修改、恢复为上次保存的文件；对图片、视频和壁纸则恢复默认颜色与样式表。
- “调整画面…”支持填满窗口／完整显示、缩放、水平和垂直位置，以及左右翻转。切换显示方式保留三个滑条的值。
- 切换显示方式或松开滑条后自动保存。**调整正在使用的背景会同步应用；调整未应用的背景只保存参数，不切换当前背景。** 编辑未应用的主题也只保存主题文件。
- 图片／视频调整记录只跟随文件路径，重启或替换同路径文件后仍保留；“重置画面”会删除该路径的记录。主题包的调整则保存在自己的 `theme.json` 中。
- 视频默认静音。取消静音后可独立调节音量（0–100%，默认 100%），松开滑条时保存并应用；静音与音量偏好由视频库和 Wallpaper Engine 共用，重启后保留。启用声音可能受到 Codex 自动播放策略限制。
- 主窗口左下角的喇叭图标悬停显示全局音量（点击切换静音），顶部右侧另有同一全局静音的快捷按钮；全局音量与各壁纸自己的音量相乘生效。托盘菜单也可切换“全局静音”，一次关闭所有壁纸的声音。
- 当前视频可拖动进度条跳转，也可按 0.1× 步进调整 0.1×–3.0× 播放倍速。进度默认每秒刷新一次，可在设置中调整，最低 0.5 秒。播放位置不写入本地设置。
- 调整当前视频的画面、透明度、静音或音量时，会沿用原播放器与播放进度；更换视频文件或恢复异常播放时会重新加载。

主题编辑器提供基础参数、JSON 和 CSS 编辑、打开主题目录，以及默认开启的自动保存：文本停止输入约 1 秒保存，选项切换及滑条松手后保存。仅编辑当前正在使用的主题时重新应用。

### 缩略图缓存

主题库、图片库和视频库的预览按需在后台生成磁盘缓存。图片按比例缩至最大 480 × 320，不随卡片尺寸反复生成；视频预览依赖平台缩略图提供程序，缺少解码器时显示占位图。Wallpaper Engine 直接读取项目自带的预览，不生成磁盘缓存；GIF 默认自动播放，可在「设置 → 性能」改为仅悬停时播放。

在「设置 → 缓存」中可打开缓存目录、清除所有缩略图缓存、计算占用空间，或重建所有缩略图。缓存操作不删除源文件；清除后浏览时会按需重新生成。

右上角刷新按钮及 Ctrl+R（macOS 为 ⌘R）／F5 统一刷新当前面板：配置页刷新配置，主题页刷新当前库的资源列表。Antigravity 的刷新按钮刷新当前页签。

## 设置与本地数据

设置支持中英文、界面外观（跟随系统／浅色／深色）、启动页面、各应用的默认页签、动画效果（跟随系统／启用／关闭）、开机启动、隐藏到托盘、窗口关闭行为、应用路径（含 Antigravity）、本机代理和库目录。启动页面只能选 Codex 或 Antigravity，也可右键左侧栏图标快速设置；默认页签（Codex：配置切换／主题；Antigravity：配置切换／界面语言／主题）决定每次启动后首次进入该页面时显示的页签，可右键对应页签设置，运行中切换其他页面再回来会保留上次所在页签。界面外观和动画效果默认跟随系统。设置窗口可用 Ctrl+S（macOS 为 ⌘S）保存。主窗口大小在调整停止后记录，下次恢复；设置中可重置默认大小。独立窗口共用 GPUI Kit 标题栏。

首次启动按系统语言选择简体中文或英文，之后沿用保存的选择。配置及主题管理数据保存在本地：

| 内容 | 默认位置 |
| --- | --- |
| 当前 Codex 配置 | `~/.codex/config.toml`、`~/.codex/auth.json` |
| 配置备份与设置 | 配置目录下的 `backups/`；包含 `settings.json` 和各配置备份 |
| 主题与媒体状态 | `~/.codex-switch/` 下的 `theme-state.json`、`theme-view.json`、`media-library.json`、`window-state.json`；每次写入前把上一份有效内容保留为同名 `.bak`，文件损坏时自动回退 |
| Antigravity 配置和备份 | `~/.gemini/config/config.json`、`~/.gemini/config/backups/` |
| Antigravity 状态 | `~/.codex-switch/` 下的 `antigravity-theme-state.json`、`antigravity-theme-view.json`、`antigravity-custom-translations.txt` |
| 媒体完整样式 | `~/.codex-switch/media-styles/` 下按媒体路径存放的 `theme.css`；对应的 `theme.json` 扩展字段记录在 `media-library.json` 中 |
| 默认资源库 | `~/.codex-switch/` 下的 `Themes/`、`ThemeImages/`、`ThemeVideos/` |
| Windows 缩略图缓存 | `%LOCALAPPDATA%/codex-switch/Cache/thumbnails/` |
| macOS 缩略图缓存 | `~/Library/Caches/codex-switch/thumbnails/` |

`~` 表示用户主目录；使用 `--codex-dir` 时，配置备份和 `settings.json` 随指定配置目录保存，主题与媒体状态仍保存在 `~/.codex-switch/`。旧版本存放在 `backups/` 中的状态文件会在首次启动时自动迁移。来源目录中的图片、视频和主题包保留在各自目录中。

## 兼容与视频性能

主题通过本机 CDP 调试连接应用。Windows 会识别属于 Codex 进程的现有端口，兼容 Dynamic Skin 默认端口；没有连接时需通过本工具打开或重新打开 Codex。多个主题管理器同时控制同一会话可能互相覆盖。

本地视频默认通过 `DirectFile` 从原文件播放：Codex 根据本地文件生成 Blob URL，再使用 HTML video 循环播放。无需等完整文件传输，Codex Switch 也不设文件大小门槛。调整同一个未变化的视频时可复用现有来源。

- 推荐 H.264 MP4 或 VP9 WebM；其他编码能否播放取决于 Codex。
- 如果 Codex 启动时阻止有声自动播放，视频会先静音播放。点击 Codex 窗口或在窗口内按键后，会尝试按保存的音量恢复声音，保留播放进度。Web 和 Scene 的音频由后台渲染器输出。
- 开发者可将 `VIDEO_PLAYBACK` 切回 `ChunkedCdp`。旧方式以 1 MiB 分块经 CDP 发送，传完才播放；仅此方式会在切换到超过 512 MiB 的视频时请求确认，仍可继续应用。
- 应用期间可点击“取消应用”，中断传输或播放等待并恢复原主题选择；原视频和调整记录保留。
- 传输层不写完整视频临时副本，也不把原视频放入缩略图缓存。Chromium 自行管理 Blob 存储，不能保证始终只在内存中。

## 开发与构建

本项目使用 Rust。以下命令与发布工作流一样使用 nightly。Windows 需要 MSVC 编译环境，macOS 需要 Xcode 命令行工具。

```sh
cargo +nightly run
cargo +nightly clippy --bin codex-switch --tests -- -D warnings
cargo +nightly test --bin codex-switch
cargo +nightly build --release
```

管理测试用配置目录：

```sh
cargo +nightly run -- --codex-dir "测试配置目录"
```

使用 cargo-bundle 打包：

```sh
cargo install cargo-bundle --version 0.12.0 --locked
# Windows
cargo +nightly bundle --release --format wxsmsi
# macOS
cargo +nightly bundle --release
open "target/release/bundle/osx/Codex Switch.app"
```

`cargo build --release` 只生成可执行文件，macOS 的 `.app` 需通过打包命令生成。

### 发布新版本

先提交要发布的改动，确保当前分支的工作区干净，再用 Node.js 指定新版本：

```sh
node tools/release.mjs 1.1.0
```

脚本会同步更新 `Cargo.toml` 和 `Cargo.lock`，创建版本提交及 `v1.1.0` 标签，并打印推送命令。确认后手动执行。推送版本标签会触发 GitHub Actions；Windows x64 MSI 和 macOS 通用 DMG（Apple Silicon 和 Intel）都打包成功后，工作流会创建 Release、生成发布说明，并附上两个安装包。macOS 安装包未经过 Apple 公证。

如果发布失败，需要用同一个版本号重新打包，先提交修复并确保工作区干净，然后运行：

```sh
node tools/release.mjs --retag 1.1.0
```

脚本会校验两个版本文件均为 `1.1.0`，删除已有的本地 `v1.1.0` 标签，并在当前提交上重新创建标签。它不会修改版本文件或创建新提交。请先手动删除远端旧标签（如果存在），再运行脚本打印的推送命令。

## 致谢与维护

主题功能源于 [Codex Dream Skin](https://github.com/Fei-Away/Codex-Dream-Skin)，并集成 [Codex Dynamic Skin](https://github.com/CCDawn/Codex-Dynamic-Skin) 的共享渲染器、新版兼容处理及壁纸模式。Antigravity 汉化来自 [Antigravity-Hans](https://github.com/yuexps/Antigravity-Hans)。

- [DreamSkin 主题库](https://dreamskin.cc/gallery)
- [主题渲染迁移记录与维护说明](./docs/theme-renderer-migration.md)
- [WebWallGL、Mediabunny 与 we-scene 的许可及源码](./assets/webwallgl/README.md)（Windows 安装后也可在安装目录下的 `assets/webwallgl` 查看）
- [许可证](./LICENSE)
