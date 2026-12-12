//! Version-pinned downloads from GitHub's public release pages.
use super::{MAX_RESPONSE_BYTES, UpdateInfo};
use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use dom_query::Document;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
const ASSET: &str = "codex-switch-macos.dmg";
#[cfg(not(target_os = "macos"))]
const ASSET: &str = "codex-switch-windows.msi";
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct Installer {
    pub path: PathBuf,
    digest: String,
}

impl Installer {
    #[cfg(test)]
    pub(crate) fn fixture(path: PathBuf) -> Self {
        Self {
            path,
            digest: String::new(),
        }
    }
    fn matches(&self) -> Result<bool> {
        let meta = match self.path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err.into()),
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INSTALLER {
            return Ok(false);
        }
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(&self.path)?, &mut hash)?;
        Ok(format!("{:x}", hash.finalize()) == self.digest)
    }

    pub(crate) fn launch(&self) -> Result<()> {
        ensure!(self.matches()?, crate::tr!("update.invalid_installer"));
        #[cfg(target_os = "windows")]
        std::process::Command::new("msiexec.exe")
            .arg("/i")
            .arg(&self.path)
            .spawn()?;
        #[cfg(target_os = "macos")]
        std::process::Command::new("/usr/bin/open")
            .arg(&self.path)
            .spawn()?;
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        anyhow::bail!("Unsupported platform");
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Progress {
    pub bytes: u64,
    pub total: Option<u64>,
}

fn asset_digest(html: &str, path: &str) -> Result<String> {
    let page = Document::from(html);
    for row in page.select("li").iter() {
        if row.select("a").attr("href").as_deref() != Some(path) {
            continue;
        }
        for word in row.text().split_whitespace() {
            if let Some(hash) = word.strip_prefix("sha256:")
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Ok(hash.to_ascii_lowercase());
            }
        }
    }
    anyhow::bail!(crate::tr!("update.missing_asset"))
}

pub(crate) fn run(
    info: UpdateInfo,
    progress: Sender<Progress>,
    cancel: Receiver<()>,
) -> Result<Option<Installer>> {
    until_cancelled(cancel, async {
        let directory = crate::persistence::paths::application_directory()?.join("Downloads");
        download(&info, &directory, progress).await
    })
}

fn until_cancelled<T>(
    cancel: Receiver<()>,
    work: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // Dropping the HTTP future interrupts even a pending connect or stalled body.
    let result = runtime.block_on(futures_lite::future::or(
        async {
            let _ = cancel.recv().await;
            Ok(None)
        },
        async { work.await.map(Some) },
    ));
    runtime.shutdown_background();
    result
}

async fn download(info: &UpdateInfo, dir: &Path, progress: Sender<Progress>) -> Result<Installer> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("codex-switch/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()?;
    let tag = info.url().rsplit('/').next().unwrap();
    let repo = crate::APP_REPOSITORY;
    let url = format!("{repo}/releases/download/{tag}/{ASSET}");
    let mut response = client
        .get(format!("{repo}/releases/expanded_assets/{tag}"))
        .send()
        .await?
        .error_for_status()?;
    let mut html = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            html.len() + chunk.len() <= MAX_RESPONSE_BYTES as usize,
            crate::tr!("update.missing_asset")
        );
        html.extend_from_slice(&chunk);
    }
    let digest = asset_digest(
        std::str::from_utf8(&html)?,
        reqwest::Url::parse(&url)?.path(),
    )?;
    let installer = Installer {
        path: dir.join(ASSET.replace(
            "codex-switch-",
            &format!("codex-switch-{}-", info.version()),
        )),
        digest,
    };
    if installer.matches()? {
        return Ok(installer);
    }
    std::fs::create_dir_all(dir)?;
    let response = client.get(url).send().await?.error_for_status()?;
    save(response, &installer, progress).await?;
    Ok(installer)
}

async fn save(
    mut response: reqwest::Response,
    installer: &Installer,
    progress: Sender<Progress>,
) -> Result<()> {
    let total = response.content_length();
    ensure!(
        total.is_none_or(|len| (1..=MAX_INSTALLER).contains(&len)),
        crate::tr!("update.invalid_installer")
    );
    let mut file = tempfile::NamedTempFile::new_in(installer.path.parent().unwrap())?;
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut last = Instant::now();
    let _ = progress.try_send(Progress { bytes, total });
    while let Some(chunk) = response.chunk().await? {
        bytes += chunk.len() as u64;
        ensure!(
            bytes <= MAX_INSTALLER,
            crate::tr!("update.invalid_installer")
        );
        file.write_all(&chunk)?;
        hash.update(&chunk);
        if last.elapsed() >= Duration::from_millis(80) {
            let _ = progress.try_send(Progress { bytes, total });
            last = Instant::now();
        }
    }
    ensure!(
        bytes > 0
            && total.is_none_or(|len| len == bytes)
            && format!("{:x}", hash.finalize()) == installer.digest,
        crate::tr!("update.invalid_installer")
    );
    file.as_file().sync_all()?;
    file.persist(&installer.path)
        .context(crate::tr!("update.save_failed"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_rejects_same_size_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let installer = Installer {
            path: dir.path().join(ASSET),
            digest: format!("{:x}", Sha256::digest(b"valid")),
        };
        assert!(!installer.matches().unwrap());
        std::fs::write(&installer.path, b"valid").unwrap();
        assert!(installer.matches().unwrap());
        std::fs::write(&installer.path, b"wrong").unwrap();
        assert!(!installer.matches().unwrap());
    }
    #[test]
    fn cancellation_interrupts_a_stalled_body_and_discards_the_partial_file() {
        use std::{net::TcpListener, thread};
        let dir = tempfile::tempdir().unwrap();
        let installer = Installer {
            path: dir.path().join(ASSET),
            digest: String::new(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = async_channel::unbounded::<Progress>();
        let (cancel, stop) = async_channel::bounded(1);
        let server = thread::spawn(move || {
            use std::io::Read;
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut buf = [0; 1024];
            let _ = socket.read(&mut buf).unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\npartial")
                .unwrap();
            assert_eq!(rx.recv_blocking().unwrap().total, Some(1000));
            drop(cancel);
            assert_eq!(socket.read(&mut buf).unwrap_or(0), 0);
        });
        let result = until_cancelled(stop, async {
            let response = reqwest::Client::builder()
                .no_proxy()
                .build()?
                .get(format!("http://{address}"))
                .send()
                .await?;
            save(response, &installer, tx).await
        })
        .unwrap();
        assert!(result.is_none());
        server.join().unwrap();
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    #[ignore = "downloads the public installer into a temporary directory; never launches it"]
    fn live_installer() {
        let info = super::super::check_url(
            &format!("{}/releases/latest", crate::APP_REPOSITORY),
            "0.0.0",
        )
        .unwrap()
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = async_channel::unbounded();
        let installer = runtime.block_on(download(&info, dir.path(), tx)).unwrap();
        assert!(installer.matches().unwrap());
        println!(
            "{} bytes; {} progress messages",
            installer.path.metadata().unwrap().len(),
            rx.len()
        );
        let (tx, rx) = async_channel::unbounded();
        let cached = runtime.block_on(download(&info, dir.path(), tx)).unwrap();
        assert_eq!(cached.path, installer.path);
        assert!(rx.is_empty());
    }
}
