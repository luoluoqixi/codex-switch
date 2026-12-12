//! GitHub release discovery and the once-per-process update check lifecycle.
pub(crate) mod download;
use anyhow::{Context, Result, bail, ensure};
use dom_query::Document;
use semver::Version;
use std::{io::Read, time::Duration};

const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateInfo {
    version: String,
    title: String,
    notes: String,
    url: String,
}

impl UpdateInfo {
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn notes(&self) -> &str {
        &self.notes
    }
    pub fn url(&self) -> &str {
        &self.url
    }
}

#[derive(Default)]
pub(crate) struct UpdateChecker {
    startup_considered: bool,
    checking: bool,
    available: Option<UpdateInfo>,
}

impl UpdateChecker {
    pub fn begin_startup(&mut self, enabled: bool) -> bool {
        if self.startup_considered {
            return false;
        }
        self.startup_considered = true;
        enabled && self.begin()
    }

    pub fn begin(&mut self) -> bool {
        if self.checking {
            return false;
        }
        self.checking = true;
        true
    }

    pub fn is_checking(&self) -> bool {
        self.checking
    }
    pub fn available(&self) -> Option<&UpdateInfo> {
        self.available.as_ref()
    }

    pub fn finish(&mut self, result: &Result<Option<UpdateInfo>>) {
        self.checking = false;
        // A transient network failure does not hide a previously found update.
        if let Ok(available) = result {
            self.available = available.clone();
        }
    }
}

pub(crate) fn check_latest() -> Result<Option<UpdateInfo>> {
    check_url(
        &format!("{}/releases/latest", crate::APP_REPOSITORY),
        crate::APP_VERSION,
    )
}

fn check_url(url: &str, current: &str) -> Result<Option<UpdateInfo>> {
    let client = reqwest::blocking::Client::builder();
    // Local HTTP fixtures must not be routed through the system proxy.
    #[cfg(test)]
    let client = if url.starts_with("http://127.0.0.1:") {
        client.no_proxy()
    } else {
        client
    };
    let response = client
        .user_agent(format!(
            "codex-switch/{version}",
            version = crate::APP_VERSION
        ))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .context(crate::tr!("update.could_not_create_the_update_request"))?
        .get(url)
        .header(reqwest::header::ACCEPT, "text/html")
        .send()
        .context(crate::tr!("update.could_not_connect_to_github"))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        bail!(crate::tr!("update.github_returned_an_error_status"; status = status));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .context(crate::tr!("update.could_not_connect_to_github"))?;
    ensure!(
        bytes.len() as u64 <= MAX_RESPONSE_BYTES,
        crate::tr!("update.github_returned_invalid_release_information")
    );
    parse_release(&bytes, current)
}

pub(crate) fn parse_release(bytes: &[u8], current: &str) -> Result<Option<UpdateInfo>> {
    let html = std::str::from_utf8(bytes).context(crate::tr!(
        "update.github_returned_invalid_release_information"
    ))?;
    let page = Document::from(html);
    // GitHub's latest page redirects to the stable release. Its canonical tag
    // is independent of the editable release title and links in the notes.
    let canonical = page
        .select_single("meta[property='og:url']")
        .attr("content")
        .or_else(|| {
            page.select_single("main a[aria-current='page'][href*='/releases/tag/']")
                .attr("href")
        })
        .context(crate::tr!("update.release_does_not_have_a_version_tag"))?;
    let repository = reqwest::Url::parse(crate::APP_REPOSITORY)?;
    let release = repository.join(&canonical)?;
    let prefix = format!("{}/releases/tag/", repository.path());
    let raw_tag = release
        .path()
        .strip_prefix(&prefix)
        .filter(|tag| {
            release.origin() == repository.origin() && !tag.is_empty() && !tag.contains('/')
        })
        .context(crate::tr!(
            "update.github_returned_invalid_release_information"
        ))?;
    // '+' is the only SemVer character GitHub may escape in the tag path.
    let decoded = raw_tag.replace("%2B", "+").replace("%2b", "+");
    let raw_tag = decoded.as_str();
    let tag = raw_tag.strip_prefix(['v', 'V']).unwrap_or(raw_tag);
    let latest = Version::parse(tag)
        .with_context(|| crate::tr!("update.release_version_is_invalid"; version = tag))?;
    let current =
        Version::parse(current).context(crate::tr!("update.current_version_is_invalid"))?;
    if !latest.pre.is_empty() || !latest.cmp_precedence(&current).is_gt() {
        return Ok(None);
    }
    let title = page.select_single("main h1").text();
    let title = if title.trim().is_empty() {
        tag
    } else {
        title.trim()
    }
    .to_owned();
    let body = page.select_single("main [data-test-selector='body-content'], main .markdown-body");
    let notes = body
        .nodes()
        .first()
        .map(|node| node.md(None).trim().to_owned())
        .unwrap_or_default();
    // Construct the download destination from the configured repository, never
    // navigate to an arbitrary URL supplied by a release response.
    let mut url = reqwest::Url::parse(&format!("{}/releases/tag/", crate::APP_REPOSITORY))?;
    url.path_segments_mut()
        .expect("repository URL is hierarchical")
        .pop_if_empty()
        .push(raw_tag);
    Ok(Some(UpdateInfo {
        version: tag.to_string(),
        title,
        notes,
        url: url.into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, thread};

    fn release(tag: &str) -> Vec<u8> {
        format!(r#"<!doctype html><meta property="og:url" content="/luoluoqixi/codex-switch/releases/tag/{tag}">
        <main><h1>Release &amp; notes</h1><div class="markdown-body" data-test-selector="body-content">
        <h2>Changes</h2><ul><li>Fixed a bug</li></ul></div></main>"#).into_bytes()
    }

    #[test]
    fn stable_release_comparison_and_details() {
        for (tag, current, newer) in [
            ("v0.1.10", "0.1.5", true),
            ("V1.0.0", "0.9.99", true),
            ("0.1.5", "0.1.5", false),
            ("0.1.4", "0.1.5", false),
            ("0.1.5+build.2", "0.1.5+build.1", false),
            ("0.1.5%2Bbuild.2", "0.1.5", false),
            ("1.0.0-beta.1", "0.1.5", false),
            ("0.1.5", "0.1.5-beta.1", true),
        ] {
            let info = parse_release(&release(tag), current).unwrap();
            assert_eq!(info.is_some(), newer, "{tag} vs {current}");
            if let Some(info) = info {
                assert_eq!(info.title(), "Release & notes");
                assert!(info.notes().contains("Fixed a bug"));
                assert_eq!(
                    info.url(),
                    format!("{}/releases/tag/{tag}", crate::APP_REPOSITORY)
                );
            }
        }
    }

    #[test]
    fn malformed_pages_and_missing_optional_details() {
        for html in [
            "invalid",
            "<h1>Login</h1>",
            "<meta property='og:url' content='https://example.org/luoluoqixi/codex-switch/releases/tag/v2.0.0'>",
            "<meta property='og:url' content='/other/project/releases/tag/v2.0.0'>",
            "<meta property='og:url' content='/luoluoqixi/codex-switch/releases/tag/latest'>",
        ] {
            assert!(parse_release(html.as_bytes(), "0.1.5").is_err());
        }
        let page = br#"<main><a aria-current="page" href="/luoluoqixi/codex-switch/releases/tag/v1.0.0"></a></main>"#;
        let info = parse_release(page, "0.1.5").unwrap().unwrap();
        assert_eq!(info.title(), "1.0.0");
        assert!(info.notes().is_empty());
    }

    #[test]
    fn startup_is_once_per_process_and_manual_checks_remain_available() {
        let mut checker = UpdateChecker::default();
        assert!(checker.begin_startup(true));
        assert!(!checker.begin());
        assert!(!checker.begin_startup(true));
        let available = parse_release(&release("1.0.0"), "0.1.5").unwrap();
        checker.finish(&Ok(available.clone()));
        assert!(!checker.is_checking());
        assert!(!checker.begin_startup(true));
        assert!(checker.begin());
        checker.finish(&Err(anyhow::anyhow!("network unavailable")));
        assert_eq!(checker.available(), available.as_ref());
        assert!(checker.begin());
        checker.finish(&Ok(None));
        assert!(checker.available().is_none());

        let mut disabled = UpdateChecker::default();
        assert!(!disabled.begin_startup(false));
        assert!(!disabled.begin_startup(true));
        assert!(disabled.begin());
    }

    #[test]
    fn http_release_success_missing_release_and_rate_limit() {
        for (status, body) in [
            ("200 OK", release("v1.0.0")),
            ("404 Not Found", b"{}".to_vec()),
            ("403 Forbidden", b"{}".to_vec()),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
                assert!(request.starts_with("get /releases/latest "));
                assert!(request.contains("user-agent: codex-switch/"));
                assert!(request.contains("accept: text/html"));
                assert!(!request.contains("x-github-api-version"));
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            });
            let result = check_url(&format!("http://{address}/releases/latest"), "0.1.5");
            server.join().unwrap();
            match status {
                "200 OK" => assert_eq!(result.unwrap().unwrap().version(), "1.0.0"),
                "404 Not Found" => assert!(result.unwrap().is_none()),
                _ => assert!(result.is_err()),
            }
        }
    }

    #[test]
    #[ignore = "requires access to the public GitHub release page"]
    fn live_release_page() {
        let info = check_url(
            &format!("{}/releases/latest", crate::APP_REPOSITORY),
            "0.0.0",
        )
        .unwrap()
        .unwrap();
        println!(
            "{} {} {}",
            info.version(),
            info.title(),
            info.notes().chars().take(100).collect::<String>()
        );
        assert!(info.url().starts_with(crate::APP_REPOSITORY));
    }
}
