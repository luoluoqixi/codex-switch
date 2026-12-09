//! Automatic local proxy detection for launching Antigravity without TUN mode.
//!
//! Inspired by `Antigravity-Hans` issue #36: reads the user's active manual
//! system proxy (Windows `Internet Settings` registry) or proxy environment
//! variables, verifies TCP reachability before restarting Antigravity, and
//! configures both Chromium `--proxy-server` and subprocess proxy environment
//! variables while keeping loopback CDP traffic direct (`NO_PROXY`).
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    process::Command,
    time::Duration,
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LaunchProxy {
    pub(crate) source: String,
    http: String,
    https: String,
    all: String,
    no_proxy: String,
}

impl LaunchProxy {
    pub(crate) fn summary(&self) -> String {
        format!("{} ({})", self.source, self.chromium_rules())
    }

    pub(crate) fn chromium_rules(&self) -> String {
        if self.http.is_empty() && self.https.is_empty() {
            return self.all.clone();
        }
        let mut rules = Vec::new();
        for (name, endpoint) in [
            ("http", &self.http),
            ("https", &self.https),
            ("socks", &self.all),
        ] {
            if !endpoint.is_empty() {
                rules.push(format!("{name}={endpoint}"));
            }
        }
        rules.join(";")
    }

    pub(crate) fn chromium_flag(&self) -> OsString {
        format!("--proxy-server={}", self.chromium_rules()).into()
    }

    pub(crate) fn check_reachable(&self) -> Result<()> {
        let mut checked = BTreeSet::new();
        for endpoint in [&self.http, &self.https, &self.all] {
            if endpoint.is_empty() {
                continue;
            }
            let Some((_, host_port)) = endpoint.split_once("://") else {
                continue;
            };
            if !checked.insert(host_port.to_owned()) {
                continue;
            }
            let addrs: Vec<SocketAddr> = host_port
                .to_socket_addrs()
                .with_context(|| {
                    crate::tr!("antigravity.proxy_unreachable"; source = self.source, endpoint = endpoint)
                })?
                .collect();
            ensure!(
                !addrs.is_empty(),
                crate::tr!("antigravity.proxy_unreachable"; source = self.source, endpoint = endpoint)
            );
            let connected = addrs
                .into_iter()
                .any(|addr| TcpStream::connect_timeout(&addr, PROBE_TIMEOUT).is_ok());
            ensure!(
                connected,
                crate::tr!("antigravity.proxy_unreachable"; source = self.source, endpoint = endpoint)
            );
        }
        Ok(())
    }

    pub(crate) fn apply_to_command(&self, command: &mut Command) {
        let mut bypass = Vec::new();
        for (key, value) in std::env::vars() {
            if key.eq_ignore_ascii_case("NO_PROXY") {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    bypass.push(trimmed.to_owned());
                }
            }
        }
        if !self.no_proxy.is_empty() {
            bypass.push(self.no_proxy.clone());
        }
        for loopback in ["localhost", "127.0.0.1", "::1"] {
            bypass.push(loopback.to_owned());
        }
        let http = if self.http.is_empty() {
            &self.all
        } else {
            &self.http
        };
        let https = if self.https.is_empty() {
            &self.all
        } else {
            &self.https
        };
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            command.env_remove(key);
        }
        if !http.is_empty() {
            command.env("HTTP_PROXY", http);
        }
        if !https.is_empty() {
            command.env("HTTPS_PROXY", https);
        }
        if !self.all.is_empty() {
            command.env("ALL_PROXY", &self.all);
        }
        command.env("NO_PROXY", bypass.join(","));
    }
}

/// Detect the user's active manual system proxy (or proxy env vars) and verify
/// its TCP endpoint is reachable right now.
pub(crate) fn detect_launch_proxy() -> Result<LaunchProxy> {
    let proxy = read_launch_proxy()?;
    proxy.check_reachable()?;
    Ok(proxy)
}

fn read_launch_proxy() -> Result<LaunchProxy> {
    #[cfg(target_os = "windows")]
    {
        read_windows_proxy()
    }
    #[cfg(not(target_os = "windows"))]
    {
        select_launch_proxy("", "", |key| std::env::var(key).ok().unwrap_or_default())
    }
}

#[cfg(target_os = "windows")]
fn read_windows_proxy() -> Result<LaunchProxy> {
    use windows_registry::CURRENT_USER;

    let Ok(key) = CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
    else {
        return select_launch_proxy("", "", |key| std::env::var(key).ok().unwrap_or_default());
    };
    let enabled = key.get_u32("ProxyEnable").unwrap_or(0);
    let manual = if enabled != 0 {
        key.get_string("ProxyServer").unwrap_or_default()
    } else {
        String::new()
    };
    let pac = key.get_string("AutoConfigURL").unwrap_or_default();
    select_launch_proxy(&manual, &pac, |key| {
        std::env::var(key).ok().unwrap_or_default()
    })
}

fn select_launch_proxy(
    manual: &str,
    pac: &str,
    getenv: impl Fn(&str) -> String,
) -> Result<LaunchProxy> {
    let manual = manual.trim();
    if !manual.is_empty() {
        let mut proxy = parse_manual_proxy(manual)?;
        proxy.source = crate::tr!("antigravity.proxy_source_system").into();
        return Ok(proxy);
    }

    let mut proxy = LaunchProxy {
        source: crate::tr!("antigravity.proxy_source_env").into(),
        ..Default::default()
    };
    for (upper, lower, slot) in [
        ("HTTP_PROXY", "http_proxy", &mut proxy.http),
        ("HTTPS_PROXY", "https_proxy", &mut proxy.https),
        ("ALL_PROXY", "all_proxy", &mut proxy.all),
    ] {
        let raw = getenv(upper);
        let raw = if raw.trim().is_empty() {
            getenv(lower)
        } else {
            raw
        };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        *slot = parse_proxy_endpoint(raw, "http")?;
    }
    if !proxy.http.is_empty() || !proxy.https.is_empty() || !proxy.all.is_empty() {
        let np = getenv("NO_PROXY");
        let np = if np.trim().is_empty() {
            getenv("no_proxy")
        } else {
            np
        };
        proxy.no_proxy = np.trim().to_owned();
        return Ok(proxy);
    }
    if !pac.trim().is_empty() {
        bail!(crate::tr!("antigravity.proxy_pac_unsupported"));
    }
    bail!(crate::tr!("antigravity.proxy_not_found"))
}

fn parse_manual_proxy(raw: &str) -> Result<LaunchProxy> {
    if !raw.contains('=') {
        return Ok(LaunchProxy {
            all: parse_proxy_endpoint(raw, "http")?,
            ..Default::default()
        });
    }
    let mut proxy = LaunchProxy::default();
    for entry in raw.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((key, value)) = entry.split_once('=') else {
            bail!(crate::tr!("antigravity.proxy_invalid"));
        };
        let (slot, default_scheme) = match key.trim().to_ascii_lowercase().as_str() {
            "http" => (&mut proxy.http, "http"),
            "https" => (&mut proxy.https, "http"),
            "socks" => (&mut proxy.all, "socks4"),
            "ftp" => continue,
            _ => bail!(crate::tr!("antigravity.proxy_invalid")),
        };
        ensure!(slot.is_empty(), crate::tr!("antigravity.proxy_invalid"));
        *slot = parse_proxy_endpoint(value, default_scheme)?;
    }
    ensure!(
        !proxy.http.is_empty() || !proxy.https.is_empty() || !proxy.all.is_empty(),
        crate::tr!("antigravity.proxy_not_found")
    );
    Ok(proxy)
}

fn parse_proxy_endpoint(raw: &str, default_scheme: &str) -> Result<String> {
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("{default_scheme}://{raw}")
    };
    let parsed = reqwest::Url::parse(&with_scheme)
        .map_err(|_| anyhow::anyhow!(crate::tr!("antigravity.proxy_invalid")))?;
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        crate::tr!("antigravity.proxy_auth_unsupported")
    );
    let scheme = match parsed.scheme() {
        "http" => "http",
        "https" => "https",
        "socks4" => "socks4",
        "socks5" | "socks5h" => "socks5",
        _ => bail!(crate::tr!("antigravity.proxy_invalid")),
    };
    let host = parsed
        .host_str()
        .filter(|h| valid_proxy_host(h))
        .context(crate::tr!("antigravity.proxy_invalid"))?;
    let port = parsed
        .port()
        .filter(|&p| p > 0)
        .context(crate::tr!("antigravity.proxy_invalid"))?;
    ensure!(
        (parsed.path().is_empty() || parsed.path() == "/")
            && parsed.query().is_none()
            && parsed.fragment().is_none(),
        crate::tr!("antigravity.proxy_invalid")
    );
    Ok(format!("{scheme}://{host}:{port}"))
}

fn valid_proxy_host(host: &str) -> bool {
    let stripped = host.trim_start_matches('[').trim_end_matches(']');
    if stripped.parse::<IpAddr>().is_ok() {
        return true;
    }
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn parses_windows_single_and_mapped_manual_proxy_strings() {
        let single = select_launch_proxy("127.0.0.1:7897", "", |_| String::new()).unwrap();
        assert_eq!(single.chromium_rules(), "http://127.0.0.1:7897");

        let mapped = select_launch_proxy(
            "http=127.0.0.1:7897;https=127.0.0.1:7897;socks=127.0.0.1:7898;ftp=127.0.0.1:21",
            "",
            |_| String::new(),
        )
        .unwrap();
        assert_eq!(
            mapped.chromium_rules(),
            "http=http://127.0.0.1:7897;https=http://127.0.0.1:7897;socks=socks4://127.0.0.1:7898"
        );
    }

    #[test]
    fn falls_back_to_env_proxy_and_rejects_pac_only_or_embedded_credentials() {
        let env_proxy = select_launch_proxy("", "", |key| match key {
            "HTTPS_PROXY" => "socks5h://127.0.0.1:10808".into(),
            _ => String::new(),
        })
        .unwrap();
        assert_eq!(env_proxy.chromium_rules(), "https=socks5://127.0.0.1:10808");

        assert!(select_launch_proxy("", "http://127.0.0.1/proxy.pac", |_| String::new()).is_err());
        assert!(
            select_launch_proxy("http://user:pass@127.0.0.1:7897", "", |_| String::new()).is_err()
        );
    }

    #[test]
    fn reachability_check_succeeds_for_active_loopback_port_and_fails_for_closed_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let open_port = listener.local_addr().unwrap().port();
        let proxy =
            select_launch_proxy(&format!("127.0.0.1:{open_port}"), "", |_| String::new()).unwrap();
        proxy.check_reachable().unwrap();

        drop(listener);
        assert!(proxy.check_reachable().is_err());
    }
}
