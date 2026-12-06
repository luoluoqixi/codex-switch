use super::*;

pub(super) const HOST: &str = "player.wallpaper.test";

pub(super) struct Player {
    pub directory: tempfile::TempDir,
    pub url: reqwest::Url,
}

impl Player {
    pub fn stage(kind: LiveWallpaperKind, entry: &Path) -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("codex-switch-player-")
            .tempdir()?;
        std::fs::write(
            directory.path().join("index.html"),
            include_bytes!("webwallgl.html"),
        )?;
        std::fs::write(
            directory.path().join("player.js"),
            include_bytes!("webwallgl.mjs"),
        )?;
        std::fs::write(
            directory.path().join("webwallgl.js"),
            include_bytes!("../../../../assets/webwallgl/webwallgl.global.min.js"),
        )?;
        std::fs::write(
            directory.path().join("THIRD-PARTY-NOTICES.txt"),
            super::super::WALLPAPER_THIRD_PARTY_NOTICES,
        )?;
        let mut url = reqwest::Url::parse("https://player.wallpaper.test/index.html")?;
        url.query_pairs_mut()
            .append_pair(
                "kind",
                if kind == LiveWallpaperKind::Scene {
                    "scene"
                } else {
                    "web"
                },
            )
            .append_pair("entry", project_url(entry)?.as_str());
        Ok(Self { directory, url })
    }
}

pub(super) fn is_player_blob(uri: &str) -> bool {
    uri.strip_prefix("blob:")
        .is_some_and(|inner| allowed_host(inner, HOST))
}

pub(super) fn wait_for_player(core: &ICoreWebView2, stop: &AtomicBool) -> Result<()> {
    let started = Instant::now();
    let mut stage = String::from("Loading player page");
    while started.elapsed() < Duration::from_secs(23) && !stop.load(Ordering::Relaxed) {
        let (tx, rx) = mpsc::channel();
        unsafe {
            core.ExecuteScript(
                w!("globalThis.wallpaperStartResult ?? {stage: location.origin + ': ' + document.readyState}"),
                &ExecuteScriptCompletedHandler::create(Box::new(move |status, result| {
                    let _ = tx.send((status, result));
                    Ok(())
                })),
            )?;
        }
        let (status, result) = wait(rx, stop)?;
        status?;
        let result: Value = serde_json::from_str(&result)?;
        if let Some(msg) = result["error"].as_str() {
            bail!("WebWallGL: {msg}");
        }
        if result["ready"].as_bool() == Some(true) {
            return Ok(());
        }
        if let Some(value) = result["stage"].as_str() {
            stage = value.to_owned();
        }
        thread::sleep(Duration::from_millis(40));
    }
    bail!("WebWallGL did not finish starting: {stage}")
}
