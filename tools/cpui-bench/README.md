# CPUI 主题宫格验证程序（Windows x64）

独立 Cargo 工作区，使用 CPUI 0.3.0 和 image 0.25。只读扫描用户目录中的 .codex-switch/Themes、media-library.json 的图片和视频来源、theme-view.json 中的收藏，以及 Steam 的 431960 目录。不启动壁纸、不修改主应用设置。直接启动时优先从收藏识别 431960 目录，否则尝试 Steam 默认目录。也可显式传入目录。

在本目录的 PowerShell 执行：

~~~powershell
cargo build --release --locked
$workshop = 'D:\games\Steam\steamapps\workshop\content\431960'
.\target\release\cpui-bench.exe --workshop $workshop
~~~

交互窗口可改变尺寸、滚动、选择卡片、切换 GIF 和自动滚动。失焦时暂停。普通视频用占位符，创意工坊视频、场景和网页使用 project.json 指定的预览。这里是独立扫描器，仅处理一级目录和解包主题，未复刻 GPUI 的所有侧栏、菜单、图片磁盘缓存、后台服务和多窗口。比较整机占用时应当固定视口、缩放、动图数量和素材。

## 复测

~~~powershell
.\measure.ps1 -Workshop $workshop -Auto
.\measure.ps1 -Workshop $workshop -Auto -Gifs 5
.\measure.ps1 -Workshop $workshop -Auto -Gifs 10
~~~

不指定数量时按收藏、创建时间倒序；指定数量后把 GIF 排到最前，最多让前 N 张播放。以日志实际数量为准。每轮约 36 秒：0–5 秒静态，5–17 秒播放，17–25 秒往返滚动，25–30 秒回到顶部，30–36 秒暂停。自动模式为保持负载，即使失焦也继续执行时间表；测真正失焦用不带 -Auto 的脚本并手动切换窗口。采样时不要操作测试窗口。

结果位于 target 下的 library 或 gif-N 同名 .csv 和 .log，每轮覆盖同名文件。t 是秒，CPU 是进程时间差除以实际经过时间和逻辑处理器数量，privateMiB 是私有工作集，workingMiB 是总工作集。日志中的 ui 是界面构造次数（可能包含多次布局），changes 是各 GIF 换帧次数之和，不是显示器 FPS；pixels 只计算当前预览的 RGBA 数据。排除解码和切换瞬间，建议对比 CSV 中 2–5、7–17、18–25、32–36 秒的样本（不含上界），用日志复核 focused、gif 和 jobs。
