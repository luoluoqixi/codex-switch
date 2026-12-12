use cpui::Bitmap;
use image::{AnimationDecoder, ImageDecoder};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub struct Card {
    pub title: String,
    pub kind: String,
    pub path: PathBuf,
    pub star: bool,
    pub gif: bool,
    created: SystemTime,
}
fn json(p: PathBuf) -> Value {
    fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn files(p: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}
fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn default_workshop() -> PathBuf {
    let prefs = json(
        PathBuf::from(
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .unwrap_or_default(),
        )
        .join(".codex-switch/theme-view.json"),
    );
    prefs["favorites"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(Path::new)
        .filter_map(Path::parent)
        .find(|p| p.ends_with("431960") && p.is_dir())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from("C:/Program Files (x86)/Steam/steamapps/workshop/content/431960")
        })
}
pub fn scan(workshop: &Path) -> Vec<Card> {
    let home = PathBuf::from(
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap(),
    )
    .join(".codex-switch");
    let prefs = json(home.join("theme-view.json"));
    let library = json(home.join("media-library.json"));
    let mut cards = Vec::new();
    let mut add = |id: &Path, path: PathBuf, title: Option<&str>, kind: &str| {
        let canonical = id.canonicalize().unwrap_or_else(|_| id.into());
        let star = prefs["favorites"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|s| s.eq_ignore_ascii_case(&canonical.to_string_lossy()));
        let created = id
            .metadata()
            .and_then(|m| m.created())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let title = title
            .unwrap_or_else(|| id.file_stem().and_then(|s| s.to_str()).unwrap_or("预览"))
            .to_owned();
        cards.push(Card {
            title,
            kind: kind.into(),
            gif: ext(&path) == "gif" && id.is_dir() && id.starts_with(workshop),
            path,
            star,
            created,
        });
    };
    for (root, file) in [
        (workshop.to_owned(), "project.json"),
        (home.join("Themes"), "theme.json"),
    ] {
        for d in files(&root).filter(|p| p.is_dir()) {
            let v = json(d.join(file));
            let we = file == "project.json";
            let name = v[if we { "preview" } else { "image" }]
                .as_str()
                .unwrap_or("");
            let path = files(&d)
                .find(|p| {
                    p.file_name()
                        .unwrap_or_default()
                        .eq_ignore_ascii_case(std::ffi::OsStr::new(name))
                })
                .or_else(|| {
                    files(&d).find(|p| {
                        p.file_stem().is_some_and(|s| {
                            s.eq_ignore_ascii_case(std::ffi::OsStr::new("preview"))
                        })
                    })
                });
            if let Some(path) = path {
                add(
                    &d,
                    path,
                    v[if we { "title" } else { "name" }].as_str(),
                    match v["type"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "scene" => "场景",
                        "web" => "网页",
                        "video" => "视频",
                        _ => "主题",
                    },
                );
            }
        }
    }
    for (key, kind) in [("imageSources", "图片"), ("videoSources", "视频")] {
        for dir in library[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            for p in files(Path::new(dir)).filter(|p| p.is_file()) {
                let suffix = ext(&p);
                if (kind == "图片"
                    && matches!(
                        suffix.as_str(),
                        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
                    ))
                    || (kind == "视频" && matches!(suffix.as_str(), "mp4" | "webm" | "mov" | "mkv"))
                {
                    add(
                        &p,
                        if kind == "视频" {
                            PathBuf::new()
                        } else {
                            p.clone()
                        },
                        None,
                        kind,
                    );
                }
            }
        }
    }
    cards.sort_by_key(|c| std::cmp::Reverse((c.star, c.created)));
    cards
}

pub struct Frames {
    pub images: Vec<Bitmap>,
    pub ends: Vec<u64>,
    pub bytes: usize,
}
impl Frames {
    pub fn decode(path: &Path, side: u32) -> Option<Self> {
        let mut frames = Self {
            images: vec![],
            ends: vec![],
            bytes: 0,
        };
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 * 1024 * 1024);
        let mut push = |buf: image::RgbaImage, delay: u64| {
            frames.bytes += buf.len();
            let (w, h) = buf.dimensions();
            frames
                .images
                .push(Bitmap::from_rgba(w, h, buf.into_raw()).unwrap());
            frames
                .ends
                .push(frames.ends.last().copied().unwrap_or(0) + delay.max(10));
        };
        if side > 0 {
            let mut decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
                fs::File::open(path).ok()?,
            ))
            .ok()?;
            decoder.set_limits(limits).ok()?;
            let mut bytes = 0;
            for (i, f) in decoder.into_frames().enumerate() {
                let f = f.ok()?;
                let delay = std::time::Duration::from(f.delay()).as_millis() as u64;
                let mut buf = f.into_buffer();
                if buf.width().max(buf.height()) > side {
                    buf = image::DynamicImage::ImageRgba8(buf)
                        .thumbnail(side, side)
                        .into_rgba8();
                }
                bytes += buf.len();
                if i == 600 || bytes > 32 * 1024 * 1024 {
                    frames.images.truncate(1);
                    frames.ends.truncate(1);
                    frames.bytes = frames.images.first()?.rgba().len();
                    break;
                }
                push(buf, delay);
            }
        } else {
            let mut reader = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            reader.limits(limits);
            let mut decoder = reader.into_decoder().ok()?;
            let orientation = decoder.orientation().ok()?;
            let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
            img.apply_orientation(orientation);
            push(img.thumbnail(480, 320).into_rgba8(), 100);
        }
        (!frames.images.is_empty()).then_some(frames)
    }
}
