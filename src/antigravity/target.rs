//! Antigravity CDP target classification and loopback web-origin verification.
//!
//! Mirrors `Antigravity-Hans`'s `target.go` + `normal_app.go`:
//! - Accepts desktop main pages (`http(s)://127.0.0.1:<port>/...`) ONLY when
//!   the listening port belongs to Antigravity's own installation tree (e.g.
//!   `Antigravity.exe`, `resources/bin/language_server.exe`, or `~/.gemini/bin/agy`).
//! - Accepts splash/loading pages (`data:text/html...`).
//! - Accepts built-in Swarm board iframes (`plugin://swarm--swarm_board-<id>/`).
//! - Rejects arbitrary user dev servers opened in Antigravity's browser pane.
use crate::cdp::PageTarget;
use crate::platform::process_port::{self, ListenerBind};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TargetKind {
    /// Antigravity desktop main UI served from a verified internal loopback port.
    MainPage { origin: String },
    /// Early splash / loading `data:text/html` document.
    DataPage,
    /// Built-in Swarm board plugin iframe (`plugin://swarm--swarm_board-.../`).
    SwarmFrame { host: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClassifiedTarget {
    pub(crate) target: PageTarget,
    pub(crate) kind: TargetKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CandidateKind {
    LoopbackPage {
        host: String,
        port: u16,
        origin: String,
    },
    DataPage,
    SwarmFrame {
        host: String,
    },
}

/// Filter and verify Antigravity CDP targets on `debug_port`.
pub(crate) fn filter_targets(
    targets: Vec<PageTarget>,
    debug_port: u16,
    app_executable: Option<&Path>,
) -> Vec<ClassifiedTarget> {
    let install_root = app_executable.and_then(install_root_for_executable);
    let extra_allowed = extra_allowed_agy_binary();
    filter_targets_with(
        targets,
        debug_port,
        install_root.as_deref(),
        extra_allowed.as_deref(),
        |port| process_port::port_listeners(port).unwrap_or_default(),
    )
}

pub(crate) fn filter_targets_with(
    targets: Vec<PageTarget>,
    debug_port: u16,
    install_root: Option<&Path>,
    extra_allowed: Option<&Path>,
    mut listeners_for_port: impl FnMut(u16) -> Vec<(ListenerBind, Option<PathBuf>)>,
) -> Vec<ClassifiedTarget> {
    let mut accepted = Vec::new();
    for target in targets {
        let Some(candidate) = classify_candidate(&target) else {
            continue;
        };
        let kind = match candidate {
            CandidateKind::DataPage => TargetKind::DataPage,
            CandidateKind::SwarmFrame { host } => TargetKind::SwarmFrame { host },
            CandidateKind::LoopbackPage { host, port, origin } => {
                if port == 0 || port == debug_port {
                    continue;
                }
                let listeners = listeners_for_port(port);
                if !is_trusted_page_owner(&host, &listeners, install_root, extra_allowed) {
                    continue;
                }
                TargetKind::MainPage { origin }
            }
        };
        accepted.push(ClassifiedTarget { target, kind });
    }
    accepted
}

fn classify_candidate(target: &PageTarget) -> Option<CandidateKind> {
    if matches!(
        target.target_type.as_str(),
        "worker" | "service_worker" | "shared_worker" | "background_page"
    ) {
        return None;
    }
    if target.target_type == "iframe" {
        return parse_swarm_board_host(&target.url).map(|host| CandidateKind::SwarmFrame { host });
    }
    if !target.target_type.is_empty() && target.target_type != "page" {
        return None;
    }
    let raw = target.url.trim();
    if raw.is_empty() {
        return None;
    }
    if raw
        .get(..14)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:text/html"))
    {
        return Some(CandidateKind::DataPage);
    }
    let parsed = reqwest::Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let host_raw = parsed.host_str()?.to_ascii_lowercase();
    let host = match host_raw.as_str() {
        "127.0.0.1" => "127.0.0.1".to_owned(),
        "localhost" => "localhost".to_owned(),
        "::1" | "[::1]" => "::1".to_owned(),
        _ => return None,
    };
    let port = parsed.port_or_known_default()?;
    let origin_host = if host == "::1" {
        "[::1]"
    } else {
        host.as_str()
    };
    let origin = if (parsed.scheme() == "http" && port == 80)
        || (parsed.scheme() == "https" && port == 443)
    {
        format!("{}://{origin_host}", parsed.scheme())
    } else {
        format!("{}://{origin_host}:{port}", parsed.scheme())
    };
    Some(CandidateKind::LoopbackPage { host, port, origin })
}

fn parse_swarm_board_host(raw_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw_url.trim()).ok()?;
    if parsed.scheme() != "plugin"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || !(parsed.path().is_empty() || parsed.path() == "/")
        || parsed.fragment().is_some()
    {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let suffix = host.strip_prefix("swarm--swarm_board-")?;
    if suffix.is_empty()
        || suffix.len() > 16
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    Some(host)
}

fn install_root_for_executable(executable: &Path) -> Option<PathBuf> {
    let canonical = fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());
    #[cfg(target_os = "macos")]
    {
        if canonical.extension().is_some_and(|ext| ext == "app") {
            return Some(canonical.join("Contents"));
        }
        if let Some(parent) = canonical.parent()
            && parent
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("MacOS"))
            && let Some(contents) = parent.parent()
            && contents
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("Contents"))
        {
            return Some(contents.to_path_buf());
        }
    }
    canonical.parent().map(Path::to_path_buf)
}

fn extra_allowed_agy_binary() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    let name = if cfg!(target_os = "windows") {
        "agy.exe"
    } else {
        "agy"
    };
    Some(home.join(".gemini").join("bin").join(name))
}

fn is_trusted_page_owner(
    host: &str,
    listeners: &[(ListenerBind, Option<PathBuf>)],
    install_root: Option<&Path>,
    extra_allowed: Option<&Path>,
) -> bool {
    let is_trusted_exe = |exe: &Option<PathBuf>| -> bool {
        let Some(exe) = exe.as_deref() else {
            return false;
        };
        if let Some(root) = install_root
            && path_within_dir(exe, root)
        {
            return true;
        }
        if let Some(allowed) = extra_allowed
            && same_path(exe, allowed)
        {
            return true;
        }
        false
    };

    match host {
        "127.0.0.1" => {
            let mut matched = 0usize;
            for (bind, exe) in listeners {
                match bind {
                    ListenerBind::LoopbackV4 => {
                        if !is_trusted_exe(exe) {
                            return false;
                        }
                        matched += 1;
                    }
                    ListenerBind::WildcardV4 | ListenerBind::WildcardV6 => {
                        if !is_trusted_exe(exe) {
                            return false;
                        }
                    }
                    ListenerBind::LoopbackV6 => {}
                }
            }
            matched > 0
        }
        "::1" => {
            let mut matched = 0usize;
            for (bind, exe) in listeners {
                match bind {
                    ListenerBind::LoopbackV6 => {
                        if !is_trusted_exe(exe) {
                            return false;
                        }
                        matched += 1;
                    }
                    ListenerBind::WildcardV6 => {
                        if !is_trusted_exe(exe) {
                            return false;
                        }
                    }
                    ListenerBind::LoopbackV4 | ListenerBind::WildcardV4 => {}
                }
            }
            matched > 0
        }
        "localhost" => {
            let mut matched = 0usize;
            for (bind, exe) in listeners {
                if !is_trusted_exe(exe) {
                    return false;
                }
                if matches!(bind, ListenerBind::LoopbackV4 | ListenerBind::LoopbackV6) {
                    matched += 1;
                }
            }
            matched > 0
        }
        _ => false,
    }
}

fn path_within_dir(candidate: &Path, root: &Path) -> bool {
    let candidate = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    #[cfg(target_os = "windows")]
    {
        let mut root_str = root.to_string_lossy().to_ascii_lowercase();
        if !root_str.ends_with('\\') && !root_str.ends_with('/') {
            root_str.push('\\');
        }
        let cand_str = candidate.to_string_lossy().to_ascii_lowercase();
        cand_str.starts_with(&root_str) && cand_str.len() > root_str.len()
    }
    #[cfg(not(target_os = "windows"))]
    {
        candidate != root && candidate.starts_with(&root)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let b = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    #[cfg(target_os = "windows")]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(target_os = "windows"))]
    {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, kind: &str, url: &str) -> PageTarget {
        PageTarget {
            id: id.into(),
            target_type: kind.into(),
            title: String::new(),
            url: url.into(),
            ws_url: format!("ws://127.0.0.1:9349/devtools/page/{id}"),
        }
    }

    #[test]
    fn filters_main_page_splash_and_swarm_while_rejecting_external_dev_servers() {
        let temp = tempfile::tempdir().unwrap();
        let install = temp.path().join("Antigravity");
        let lang_server = install
            .join("resources")
            .join("bin")
            .join("language_server.exe");
        std::fs::create_dir_all(lang_server.parent().unwrap()).unwrap();
        std::fs::write(&lang_server, b"").unwrap();
        let dev_server = temp.path().join("node.exe");
        std::fs::write(&dev_server, b"").unwrap();

        let targets = vec![
            target("main", "page", "https://127.0.0.1:10150/c/conv-1"),
            target("dev", "page", "http://127.0.0.1:3000/"),
            target("ext", "page", "https://example.com/"),
            target("cdp", "page", "http://127.0.0.1:9349/"),
            target(
                "splash",
                "page",
                "data:text/html;charset=utf-8,<html></html>",
            ),
            target(
                "swarm",
                "iframe",
                "plugin://swarm--swarm_board-8898/?token=abc&conversationId=1",
            ),
            target("bad-swarm", "iframe", "plugin://other--board-1/"),
            target("worker", "service_worker", "https://127.0.0.1:10150/sw.js"),
        ];

        let filtered =
            filter_targets_with(targets, 9349, Some(&install), None, |port| match port {
                10150 => vec![(ListenerBind::LoopbackV4, Some(lang_server.clone()))],
                3000 => vec![(ListenerBind::LoopbackV4, Some(dev_server.clone()))],
                _ => Vec::new(),
            });

        let ids: Vec<_> = filtered.iter().map(|t| t.target.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "splash", "swarm"]);
        assert_eq!(
            filtered[0].kind,
            TargetKind::MainPage {
                origin: "https://127.0.0.1:10150".into()
            }
        );
        assert_eq!(filtered[1].kind, TargetKind::DataPage);
        assert_eq!(
            filtered[2].kind,
            TargetKind::SwarmFrame {
                host: "swarm--swarm_board-8898".into()
            }
        );
    }

    #[test]
    fn rejects_main_page_when_untrusted_wildcard_listener_conflicts() {
        let temp = tempfile::tempdir().unwrap();
        let install = temp.path().join("Antigravity");
        let lang_server = install.join("language_server.exe");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(&lang_server, b"").unwrap();
        let foreign = temp.path().join("foreign.exe");
        std::fs::write(&foreign, b"").unwrap();

        let filtered = filter_targets_with(
            vec![target("main", "page", "https://127.0.0.1:10150/")],
            9349,
            Some(&install),
            None,
            |_| {
                vec![
                    (ListenerBind::LoopbackV4, Some(lang_server.clone())),
                    (ListenerBind::WildcardV4, Some(foreign.clone())),
                ]
            },
        );
        assert!(filtered.is_empty());
    }
}
