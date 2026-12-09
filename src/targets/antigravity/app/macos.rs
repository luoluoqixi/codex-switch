use super::*;
use crate::platform::system_command::output;
use crate::targets::antigravity::proxy::LaunchProxy;
use serde_json::{Value, json};
use std::process::Command;

const DISCOVERY_SCRIPT: &str = r###"ObjC.import('AppKit');
ObjC.import('Foundation');

function run(argv) {
    const spec = JSON.parse(argv[0]);
    const workspace = $.NSWorkspace.sharedWorkspace;
    const running = workspace.runningApplications;
    const fm = $.NSFileManager.defaultManager;
    const unwrap = value => value ? (ObjC.unwrap(value) || '') : '';
    const normalize = path => unwrap($(path).stringByStandardizingPath.stringByResolvingSymlinksInPath);
    const isAntigravityBundle = path => {
        if (!path || !path.endsWith('.app')) return false;
        if (path.toLowerCase().includes('antigravity ide.app')) return false;
        const bundle = $.NSBundle.bundleWithPath(path);
        if (!bundle) return false;
        const id = unwrap(bundle.bundleIdentifier).toLowerCase();
        const name = unwrap(bundle.infoDictionary.objectForKey('CFBundleName')).toLowerCase();
        if (name.includes('antigravity ide')) return false;
        const exec = unwrap(bundle.executablePath);
        return id.includes('antigravity') || name.includes('antigravity')
            || (exec && exec.toLowerCase().endsWith('/antigravity'));
    };
    let path = spec.path ? normalize(spec.path) : '';
    let problem = '';
    if (!path) {
        const candidates = [
            unwrap(workspace.fullPathForApplication('Antigravity')),
            '/Applications/Antigravity.app',
            unwrap($.NSHomeDirectory()) + '/Applications/Antigravity.app'
        ];
        for (const candidate of candidates) {
            if (!candidate || !fm.fileExistsAtPath(candidate)) continue;
            const normalized = normalize(candidate);
            if (!isAntigravityBundle(normalized)) continue;
            path = normalized;
            break;
        }
    }
    if (path && !isAntigravityBundle(path)) {
        problem = 'Invalid Antigravity application. Check Settings.';
    }
    const pids = [];
    for (let i = 0; i < running.count; i++) {
        const app = running.objectAtIndex(i);
        if (app.isTerminated) continue;
        const runningPath = app.bundleURL ? normalize(unwrap(app.bundleURL.path)) : '';
        if (!runningPath) continue;
        if (spec.path) {
            if (runningPath !== path) continue;
        } else if (!isAntigravityBundle(runningPath)) {
            continue;
        }
        pids.push(Number(app.processIdentifier));
        if (!path) path = runningPath;
    }
    return JSON.stringify({ path, pids, problem });
}"###;

fn jxa(script: &str) -> Command {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", script]);
    command
}

pub(super) fn inspect(custom_path: &str) -> Result<AntigravityStatus> {
    let mut command = jxa(DISCOVERY_SCRIPT);
    command.arg(serde_json::to_string(&json!({ "path": custom_path }))?);
    let bytes = output(command)?;
    let value: Value = serde_json::from_slice(&bytes).context(crate::tr!(
        "macos.could_not_parse_macos_application_information"
    ))?;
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
    let problem = value["problem"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|_| {
            crate::tr!("macos.invalid_path_select_the_corresponding_app_in_settings"; arg0 = APP_NAME)
        });
    Ok(AntigravityStatus {
        pids,
        path,
        problem,
        debug_port: None,
    })
}

pub(super) fn close(status: &AntigravityStatus, _custom_path: &str) -> Result<()> {
    const SCRIPT: &str = r#"ObjC.import('AppKit');
function run(argv) {
    const ids = JSON.parse(argv[0]);
    for (const pid of ids) {
        const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(pid);
        if (app && !app.isTerminated && !app.terminate) { throw Error('Application refused to quit.'); }
    }
    return 'ok';
}"#;
    let mut command = jxa(SCRIPT);
    command.arg(serde_json::to_string(&status.pids)?);
    output(command).context(crate::tr!(
        "macos.could_not_request_app_termination_check_for_pending_prompts"
    ))?;
    Ok(())
}

pub(super) fn launch(status: &AntigravityStatus, proxy: Option<&LaunchProxy>) -> Result<()> {
    let path = status
        .path
        .as_ref()
        .context(crate::tr!("antigravity.not_installed_hint"))?;
    let mut command = Command::new("/usr/bin/open");
    command.env_remove("ELECTRON_RUN_AS_NODE");
    command.arg("-a").arg(path).arg("--args");
    command.args(debug_arguments());
    if let Some(proxy) = proxy {
        command.arg(proxy.chromium_flag());
        proxy.apply_to_command(&mut command);
    }
    output(command).context(crate::tr!(
        "macos.could_not_open_the_macos_app_check_the_app"
    ))?;
    Ok(())
}
