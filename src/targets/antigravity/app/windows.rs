use super::*;
use crate::platform::system_command::output;
use crate::targets::antigravity::proxy::LaunchProxy;
use serde_json::{Value, json};
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const DETACHED_PROCESS: u32 = 0x0000_0008;

const DISCOVERY_SCRIPT: &str = r###"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$spec = ConvertFrom-Json $env:ANTIGRAVITY_SWITCH_SPEC
function Test-GuiExecutable([string]$path) {
    $reader = $null
    try {
        $stream = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
        $reader = New-Object IO.BinaryReader($stream)
        if ($stream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5A4D) { return $false }
        $stream.Position = 0x3C
        $offset = $reader.ReadUInt32()
        if ($offset -gt $stream.Length - 94) { return $false }
        $stream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550) { return $false }
        $stream.Position = $offset + 24
        $magic = $reader.ReadUInt16()
        if ($magic -ne 0x10B -and $magic -ne 0x20B) { return $false }
        $stream.Position = $offset + 24 + 68
        return $reader.ReadUInt16() -eq 2
    } catch { return $false }
    finally { if ($reader) { $reader.Dispose() } }
}
$session = (Get-Process -Id $PID).SessionId
$custom = [string]$spec.path
$expected = @()
$problem = ''
if ($custom) {
    if ((Test-Path -LiteralPath $custom -PathType Leaf) -and ([IO.Path]::GetFileName($custom) -ieq 'Antigravity.exe') -and (Test-GuiExecutable $custom)) {
        $expected += [IO.Path]::GetFullPath($custom)
    } else {
        $problem = 'path'
    }
}
if (-not $custom) {
    foreach ($candidate in @($spec.registryPaths)) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf) -and ([IO.Path]::GetFileName($candidate) -ieq 'Antigravity.exe') -and (Test-GuiExecutable $candidate)) {
            $full = [IO.Path]::GetFullPath($candidate)
            if (-not ($expected -icontains $full)) { $expected += $full }
        }
    }
    foreach ($base in @($env:LOCALAPPDATA, $env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if ($base) {
            foreach ($relative in @('Programs\Antigravity\Antigravity.exe', 'Antigravity\Antigravity.exe')) {
                $candidate = Join-Path $base $relative
                if ((Test-Path -LiteralPath $candidate -PathType Leaf) -and (Test-GuiExecutable $candidate)) {
                    $full = [IO.Path]::GetFullPath($candidate)
                    if (-not ($expected -icontains $full)) { $expected += $full }
                }
            }
        }
    }
}
$matched = @()
foreach ($process in @(Get-Process -Name 'Antigravity' -ErrorAction SilentlyContinue)) {
    if ($process.SessionId -ne $session) { continue }
    try { $processPath = [string]$process.Path } catch { $processPath = '' }
    if (-not $processPath) { $problem = 'process'; continue }
    $isDesktop = $expected -icontains $processPath
    if (-not $custom -and -not $isDesktop) {
        $parent = Split-Path -Parent $processPath
        $isDesktop = Test-Path -LiteralPath (Join-Path $parent 'resources\app.asar') -PathType Leaf
    }
    if ($isDesktop) {
        $matched += $process
        if (-not ($expected -icontains $processPath)) { $expected += $processPath }
    }
}
$path = if ($expected.Count) { [string]$expected[0] } else { '' }
[pscustomobject]@{ path = $path; pids = @($matched | ForEach-Object { $_.Id }); problem = $problem } | ConvertTo-Json -Depth 4 -Compress"###;

const GRACEFUL_CLOSE_SCRIPT: &str = r###"$ErrorActionPreference = 'SilentlyContinue'
$pids = ConvertFrom-Json $env:ANTIGRAVITY_CLOSE_PIDS
foreach ($id in $pids) {
    $proc = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($proc -and $proc.MainWindowHandle -ne 0) {
        [void]$proc.CloseMainWindow()
    }
}"###;

fn powershell(script: &str) -> Command {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let mut command = Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]);
    command
}

pub(super) fn inspect(custom_path: &str) -> Result<AntigravityStatus> {
    let registry_paths = if custom_path.is_empty() {
        discover_registry_paths()
    } else {
        Vec::new()
    };
    let mut command = powershell(DISCOVERY_SCRIPT);
    command.env(
        "ANTIGRAVITY_SWITCH_SPEC",
        serde_json::to_string(&json!({
            "path": custom_path,
            "registryPaths": registry_paths,
        }))?,
    );
    let bytes = output(command)?;
    let text = String::from_utf8(bytes).context(crate::tr!(
        "windows.invalid_system_application_information_encoding"
    ))?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}').trim()).context(
        crate::tr!("windows.could_not_parse_system_application_information"),
    )?;
    let pids = value["pids"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_u64().and_then(|n| u32::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default();
    let path = value["path"]
        .as_str()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let problem = match value["problem"].as_str() {
        Some("path") => Some(
            crate::tr!("windows.invalid_path_select_the_desktop_app_s_exe_in"; arg0 = APP_NAME),
        ),
        Some("process") => Some(
            crate::tr!("windows.could_not_verify_the_process_path_for_check_permissions"; arg0 = APP_NAME),
        ),
        _ => None,
    };
    Ok(AntigravityStatus {
        pids,
        path,
        problem,
        debug_port: None,
    })
}

pub(super) fn close(status: &AntigravityStatus, custom_path: &str) -> Result<()> {
    if !status.is_running() {
        return Ok(());
    }
    // Try graceful window close first so Antigravity can flush workspace state.
    let mut graceful = powershell(GRACEFUL_CLOSE_SCRIPT);
    graceful.env(
        "ANTIGRAVITY_CLOSE_PIDS",
        serde_json::to_string(&status.pids)?,
    );
    let _ = output(graceful);

    let grace_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < grace_deadline {
        let after = inspect(custom_path)?;
        if !after.is_running() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }

    // Remaining tray/helper processes must be stopped before relaunching with CDP.
    let remaining = inspect(custom_path)?;
    if !remaining.is_running() {
        return Ok(());
    }
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .context(crate::tr!(
            "windows.could_not_locate_the_windows_system_directory"
        ))?;
    let mut command = Command::new(root.join("System32/taskkill.exe"));
    command.args(["/F", "/T"]);
    for pid in &remaining.pids {
        command.arg("/PID").arg(pid.to_string());
    }
    if let Err(error) = output(command) {
        let after = inspect(custom_path).context(crate::tr!(
            "windows.the_close_command_failed_and_the_app_status_could"
        ))?;
        if after.is_running() || after.problem().is_some() {
            return Err(error).context(crate::tr!(
                "windows.could_not_stop_the_process_tree_check_whether_the";
                arg0 = APP_NAME
            ));
        }
    }
    Ok(())
}

pub(super) fn launch(status: &AntigravityStatus, proxy: Option<&LaunchProxy>) -> Result<()> {
    let path = status
        .path
        .as_ref()
        .context(crate::tr!("antigravity.not_installed_hint"))?;
    let mut command = Command::new(path);
    command.args(debug_arguments());
    // Strip ELECTRON_RUN_AS_NODE so Antigravity never boots as plain Node if
    // inherited from an Electron/IDE host environment.
    command.env_remove("ELECTRON_RUN_AS_NODE");
    if let Some(proxy) = proxy {
        command.arg(proxy.chromium_flag());
        proxy.apply_to_command(&mut command);
    }
    if let Some(parent) = path.parent() {
        command.current_dir(parent);
    }
    command
        .creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Could not start {}", path.display()))?;
    Ok(())
}

/// Mirror `Antigravity-Hans`'s Windows registry discovery (`App Paths` and
/// `Uninstall` entries) so custom installation drives are detected automatically.
fn discover_registry_paths() -> Vec<String> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

    let mut found = Vec::new();
    let mut push_unique = |candidate: PathBuf| {
        if !candidate.is_file() {
            return;
        }
        if !candidate
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("Antigravity.exe"))
        {
            return;
        }
        let text = candidate.to_string_lossy().into_owned();
        if !found
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&text))
        {
            found.push(text);
        }
    };

    for root in [CURRENT_USER, LOCAL_MACHINE] {
        if let Ok(key) =
            root.open(r"Software\Microsoft\Windows\CurrentVersion\App Paths\Antigravity.exe")
            && let Ok(raw) = key.get_string("")
        {
            let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
            if !trimmed.is_empty() {
                push_unique(PathBuf::from(trimmed));
            }
        }
        for uninstall_path in [
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ] {
            let Ok(uninstall) = root.open(uninstall_path) else {
                continue;
            };
            let Ok(keys) = uninstall.keys() else {
                continue;
            };
            for name in keys {
                let Ok(sub) = uninstall.open(&name) else {
                    continue;
                };
                let display = sub.get_string("DisplayName").unwrap_or_default();
                let combined = format!("{display} {name}").to_ascii_lowercase();
                if !combined.contains("antigravity") || combined.contains("antigravity ide") {
                    continue;
                }
                if let Ok(location) = sub.get_string("InstallLocation") {
                    let loc = location.trim().trim_matches('"').trim_matches('\'').trim();
                    if !loc.is_empty() {
                        push_unique(PathBuf::from(loc).join("Antigravity.exe"));
                    }
                }
                if let Ok(icon) = sub.get_string("DisplayIcon") {
                    let icon_path = icon
                        .split(',')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .trim_matches('"')
                        .trim_matches('\'');
                    if !icon_path.is_empty() {
                        push_unique(PathBuf::from(icon_path));
                    }
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_path_validation_accepts_gui_pe_and_rejects_non_pe() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("Antigravity.exe");
        std::fs::write(&exe, b"not a PE").unwrap();
        let invalid = inspect(&exe.to_string_lossy()).unwrap();
        assert!(invalid.problem().is_some());

        // Minimal 64-bit GUI PE header matching Test-GuiExecutable.
        let mut image = vec![0u8; 160];
        image[..2].copy_from_slice(&0x5A4Du16.to_le_bytes());
        image[0x3C..0x40].copy_from_slice(&64u32.to_le_bytes());
        image[64..68].copy_from_slice(&0x4550u32.to_le_bytes());
        image[88..90].copy_from_slice(&0x20Bu16.to_le_bytes());
        image[156..158].copy_from_slice(&2u16.to_le_bytes());
        std::fs::write(&exe, &image).unwrap();
        let valid = inspect(&exe.to_string_lossy()).unwrap();
        assert!(valid.problem().is_none());
        assert_eq!(valid.path(), Some(exe.as_path()));
        assert!(!valid.is_running());
    }
}
