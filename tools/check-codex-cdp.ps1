<#
.SYNOPSIS
  检测 Codex 桌面版的 CDP 调试端口，判断是否会触发 Codex Switch 的
  "调试通道已连接，但 Codex 主窗口尚未就绪或页面结构已变化" 报错。

.DESCRIPTION
  复现 Codex Switch (src/codex/themes/cdp.rs) 的判定逻辑：
    1. 找到 Codex(进程名 ChatGPT/Codex) 监听的调试端口，默认 9347 / 9335。
    2. 读取 /json/list，筛选 type=page 且 url 以 app:// 开头的目标。
    3. 对每个目标通过 WebSocket 执行与 assets/dreamskin/probe.js 相同的探测：
       ready  = document.body 存在且 readyState != loading
       codex  = ready 且 (命中主界面选择器 或 pathname 以 /index.html 结尾)
    app://-/detached-window.html 是 Codex 自带的弹出/独立窗口，不是主界面：
    旧版 Codex Switch (<=1.0.0) 会因为它报错，新版只提示“部分窗口未应用”。

.USAGE
  powershell -ExecutionPolicy Bypass -File tools\check-codex-cdp.ps1 [-Port 9347] [-NoProbe] [-Loop]
#>
param(
    [int]$Port = 0,
    [switch]$NoProbe,
    [switch]$Loop
)

$ErrorActionPreference = 'Stop'

function Find-DebugPorts {
    param([int]$Preferred)
    $ports = New-Object System.Collections.Generic.List[int]
    $add = {
        param($p)
        if ($p -gt 0 -and -not $ports.Contains([int]$p)) { $ports.Add([int]$p) }
    }
    if ($Preferred -gt 0) { & $add $Preferred }
    # 由 Codex 桌面版进程（打包名 OpenAI.Codex，主程序 ChatGPT.exe）监听的端口
    $ownerIds = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
        $_.ProcessName -like 'ChatGPT*' -or $_.ProcessName -like 'Codex*'
    } | ForEach-Object { $_.Id })
    $listening = @()
    try {
        $listening = @(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object {
            $ownerIds -contains $_.OwningProcess -and $_.LocalAddress -in @('127.0.0.1', '0.0.0.0', '::1', '::')
        })
    } catch { }
    foreach ($c in ($listening | Sort-Object LocalPort)) { & $add $c.LocalPort }
    & $add 9347   # Codex Switch 默认启动端口
    & $add 9335   # Dream/Dynamic Skin 默认端口
    return $ports
}

function Get-Json {
    param([int]$TcpPort, [string]$Path)
    $response = Invoke-RestMethod -Uri ("http://127.0.0.1:{0}{1}" -f $TcpPort, $Path) -TimeoutSec 3
    foreach ($item in $response) { $item }   # 逐项输出，避免 JSON 数组被当成单个对象
}

# 与 assets/dreamskin/probe.js 相同的判定（保留关键选择器与 /index.html 兜底）
$probeJs = @"
(() => {
  const hit = s => !!document.querySelector(s);
  const url = new URL(location.href);
  const route = url.searchParams.get('initialRoute') || '';
  const excluded = url.pathname.endsWith('/avatar-overlay-composition-surface.html') || route.startsWith('/avatar-overlay');
  const ready = !!document.body && document.readyState !== 'loading';
  const shellMain = hit('main:is(.main-surface, [data-app-shell-main-surface], [class*="MainContentSurface"])');
  const leftPanel = hit('aside.app-shell-left-panel');
  const homeRoute = !!document.querySelector('[role="main"]:has([data-testid="home-icon"])');
  const settings = hit('[data-settings-panel-slug="general-settings"]');
  const testids = hit('[data-testid="theme-preview"], [data-testid="app-shell-header-context-menu-surface"]');
  const indexHtml = url.pathname.endsWith('/index.html');
  const codex = url.protocol === 'app:' && !excluded && ready && Boolean(
    (shellMain && leftPanel) || homeRoute || settings || testids || indexHtml);
  return {
    ready, codex, excluded, indexHtml,
    protocol: url.protocol, pathname: url.pathname, readyState: document.readyState,
    matched: {
      shellMainAndLeftPanel: shellMain && leftPanel, homeRoute, settings, testids, indexHtml
    }
  };
})()
"@

function Invoke-Probe {
    param([string]$WsUrl)
    $ws = New-Object System.Net.WebSockets.ClientWebSocket
    $cts = New-Object System.Threading.CancellationTokenSource
    $cts.CancelAfter(5000)
    try {
        $ws.Options.Proxy = [System.Net.IWebProxy]$null
        $ws.ConnectAsync([Uri]$WsUrl, $cts.Token).GetAwaiter().GetResult()
        $msg = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $probeJs; returnByValue = $true } } | ConvertTo-Json -Depth 5 -Compress
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($msg)
        $seg = New-Object System.ArraySegment[byte] -ArgumentList @(,$bytes)
        $ws.SendAsync($seg, [System.Net.WebSockets.WebSocketMessageType]::Text, $true, $cts.Token).GetAwaiter().GetResult()
        $buffer = New-Object byte[] 65536
        $sb = New-Object System.Text.StringBuilder
        do {
            $segIn = New-Object System.ArraySegment[byte] -ArgumentList @(,$buffer)
            $res = $ws.ReceiveAsync($segIn, $cts.Token).GetAwaiter().GetResult()
            [void]$sb.Append([System.Text.Encoding]::UTF8.GetString($buffer, 0, $res.Count))
        } while (-not $res.EndOfMessage)
        $reply = $sb.ToString() | ConvertFrom-Json
        if ($reply.error) { throw $reply.error.message }
        return $reply.result.result.value
    } finally {
        try { $ws.Dispose() } catch { }
        $cts.Dispose()
    }
}

function Test-Once {
    param([int]$PreferredPort, [bool]$Probe)
    $ports = Find-DebugPorts -Preferred $PreferredPort
    $found = $null
    foreach ($p in $ports) {
        try {
            $version = Get-Json -TcpPort $p -Path '/json/version'
            if ($version.webSocketDebuggerUrl) { $found = @{ Port = $p; Version = $version }; break }
        } catch { }
    }
    if (-not $found) {
        Write-Host "[X] 未发现 Codex 调试端口（已尝试: $($ports -join ', ')）" -ForegroundColor Red
        Write-Host "    -> Codex 未打开调试入口，或 Codex 没有运行。Codex Switch 会显示“等待调试连接”。"
        return @{ Ok = $false; Kind = 'NO_PORT' }
    }
    $port = $found.Port
    Write-Host ("[i] 调试端口: {0}  Browser: {1}" -f $port, $found.Version.Browser) -ForegroundColor Cyan

    $targets = @(Get-Json -TcpPort $port -Path '/json/list')
    $pages = @($targets | Where-Object { $_.type -eq 'page' -and $_.url -like 'app://*' -and $_.url -notlike '*avatar-overlay*' })
    $others = @($targets | Where-Object { -not ($_.type -eq 'page' -and $_.url -like 'app://*') })
    Write-Host ("[i] 调试目标共 {0} 个：app:// 页面 {1} 个，其它(webview/非 app://) {2} 个（Codex Switch 会忽略其它）" -f $targets.Count, $pages.Count, $others.Count)

    if ($pages.Count -eq 0) {
        Write-Host "[X] 没有任何 app:// 页面目标" -ForegroundColor Red
        Write-Host "    -> Codex 主窗口正在启动/重载，或页面结构变化。15 秒后 Codex Switch 会报错。"
        return @{ Ok = $false; Kind = 'NO_PAGE' }
    }

    $bad = New-Object System.Collections.Generic.List[object]
    $extra = New-Object System.Collections.Generic.List[object]
    $detached = New-Object System.Collections.Generic.List[object]
    $index = 0
    foreach ($t in $pages) {
        $index++
        $path = ($t.url -split '[?#]', 2)[0]
        $isMain = $path.EndsWith('/index.html')
        # Codex 自带的弹出/独立窗口页面，不是主界面，也不需要卸载任何东西
        $isDetached = $path.EndsWith('/detached-window.html')
        $tag = if ($isMain) { '主窗口候选' } elseif ($isDetached) { '弹出窗口' } else { '非主窗口' }
        Write-Host ("`n  #{0} [{1}] {2}" -f $index, $tag, $t.title)
        Write-Host ("     url : {0}" -f $t.url)
        if ($isDetached) { $detached.Add($t) }
        $probeResult = $null
        if ($Probe -and $t.webSocketDebuggerUrl) {
            try {
                $r = Invoke-Probe -WsUrl $t.webSocketDebuggerUrl
                Write-Host ("     probe: ready={0} codex={1} readyState={2} pathname={3}" -f $r.ready, $r.codex, $r.readyState, $r.pathname)
                Write-Host ("     matched: shellMain+leftPanel={0} homeRoute={1} settings={2} testids={3} indexHtml={4}" -f $r.matched.shellMainAndLeftPanel, $r.matched.homeRoute, $r.matched.settings, $r.matched.testids, $r.matched.indexHtml)
                $probeResult = $r
                if (-not $r.codex -and -not $isDetached) { $bad.Add($t) }
            } catch {
                Write-Host ("     probe: 失败 - {0}" -f $_.Exception.Message) -ForegroundColor DarkYellow
            }
        }
        # 其它非 /index.html 的页面：只有探测确认它不是 Codex 主界面时才算问题
        if (-not $isMain -and -not $isDetached -and -not ($probeResult -and $probeResult.codex)) { $extra.Add($t) }
    }

    Write-Host ''
    $ok = $true
    if ($bad.Count -gt 0) {
        $ok = $false
        Write-Host ("[X] {0} 个 app:// 页面 probe.codex=false，15 秒后会触发 Codex Switch 报错" -f $bad.Count) -ForegroundColor Red
        foreach ($t in $bad) { Write-Host ("     - {0}  {1}" -f $t.title, $t.url) }
    }
    if ($extra.Count -gt 0) {
        $ok = $false
        Write-Host ("[X] 存在 {0} 个无法识别的 app:// 页面，Codex Switch 会把它当作主窗口并等待其就绪" -f $extra.Count) -ForegroundColor Red
        foreach ($t in $extra) { Write-Host ("     - {0}  {1}" -f $t.title, $t.url) }
    }
    if ($detached.Count -gt 0) {
        Write-Host ("[i] 检测到 {0} 个 Codex 弹出/独立窗口（detached-window.html）。这是 Codex 自带功能，不是需要卸载的程序：" -f $detached.Count) -ForegroundColor Yellow
        Write-Host "    - Codex Switch 1.0.0 及更早版本：会误报“主窗口尚未就绪或页面结构已变化”，但主窗口主题其实已生效；"
        Write-Host "    - 新版 Codex Switch：只提示“已应用到 N 个窗口，另有 M 个暂未应用”，关闭该弹出窗口后提示消失。"
        foreach ($t in $detached) { Write-Host ("     - {0}  {1}" -f $t.title, $t.url) }
    }
    if ($ok) {
        Write-Host ("[OK] 正常：{0} 个主窗口候选，均可识别为 Codex 主界面" -f (@($pages | Where-Object { ($_.url -split '[?#]', 2)[0].EndsWith('/index.html') })).Count) -ForegroundColor Green
    }
    return @{ Ok = $ok; Kind = $(if ($ok) { 'OK' } else { 'BAD' }); Port = $port }
}

do {
    Write-Host ("===== {0} =====" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) -ForegroundColor White
    $result = Test-Once -PreferredPort $Port -Probe (-not $NoProbe)
    if (-not $Loop) { break }
    Start-Sleep -Seconds 3
} while ($true)

if (-not $result.Ok) { exit 1 } else { exit 0 }