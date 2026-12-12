mod library;
use cpui::{App, Options, Ui};
use library::{Card, Frames};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

struct Gallery {
    cards: Vec<Card>,
    cache: HashMap<(usize, u32), Option<Frames>>,
    jobs: HashMap<(usize, u32), Receiver<Option<Frames>>>,
    top: f32,
    viewport: f32,
    clock: Duration,
    last: Instant,
    elapsed: u64,
    report: Instant,
    started: Instant,
    ticks: u32,
    changes: u32,
    indices: HashMap<usize, usize>,
    animate: bool,
    scroll: bool,
    selected: usize,
    seconds: u64,
    auto: bool,
}
impl App for Gallery {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        let active = ui.window_focused();
        let age = self.started.elapsed().as_secs();
        if self.seconds > 0 && age >= self.seconds {
            ui.close_window();
            return;
        }
        if self.auto {
            self.animate = age >= 5;
            self.scroll = (17..25).contains(&age);
        }
        let delta = now.duration_since(self.last);
        self.last = now;
        let running = if self.auto { age < 30 } else { active };
        if running && (self.animate || self.scroll) {
            self.clock += delta.min(Duration::from_millis(250));
        }
        if running && self.clock.as_millis() as u64 >= self.elapsed + 50 {
            self.elapsed = self.clock.as_millis() as u64;
        }
        self.ticks += 1;
        let (width, height) = ui.window_size();
        let scale = ui.scale_factor();
        let columns = (((width - 36.) / 136.).floor() as usize).max(1);
        let card_w = ((width - 36.) / columns as f32).floor() - 8.;
        let row_h = 104.;
        let side = if (card_w - 6.) * scale <= 192. {
            192
        } else {
            256
        };
        let mut animated = 0;
        let mut count = 0;
        let mut visible_bytes = 0;
        let mut visible = vec![];
        let mut wake = 1000;
        let theme = ui.theme();
        ui.row().w_fill().px(16).py(10).gap(12).children(|ui| {
            ui.heading("主题库");
            ui.text(format_args!("全部  {}", self.cards.len())).muted();
            ui.checkbox(&mut self.animate, "播放 GIF");
            ui.checkbox(&mut self.scroll, "自动滚动");
            ui.text(format_args!("{} 列  ·  {:.0}%", columns, scale * 100.))
                .muted();
        });
        let rows = self.cards.len().div_ceil(columns);
        let list = ui.list(rows).row_height(row_h).fill().show(|ui, row| {
            let y = row as f32 * row_h - self.top;
            if y + row_h - 4. <= 0. || y + 4. >= self.viewport {
                return;
            }
            ui.row()
                .w_fill()
                .h(row_h)
                .px(12)
                .py(4)
                .gap(8)
                .children(|ui| {
                    for i in row * columns..((row + 1) * columns).min(self.cards.len()) {
                        let card = &self.cards[i];
                        let key = (i, if card.gif && self.animate { side } else { 0 });
                        visible.push(key);
                        count += 1;
                        if !self.cache.contains_key(&key)
                            && !card.path.as_os_str().is_empty()
                            && !self.jobs.contains_key(&key)
                            && self.jobs.len() < 4
                        {
                            let (tx, rx) = mpsc::channel();
                            let path = card.path.clone();
                            self.jobs.insert(key, rx);
                            std::thread::spawn(move || {
                                let _ = tx.send(Frames::decode(&path, key.1));
                            });
                        }
                        let color = if i == self.selected {
                            theme.background.mix(theme.accent, 0.28)
                        } else {
                            theme.background.mix(theme.foreground, 0.045)
                        };
                        let (_, response) = ui
                            .column()
                            .w(card_w)
                            .h(row_h - 8.)
                            .p(3)
                            .gap(1)
                            .bg(color)
                            .rounded_md()
                            .bordered()
                            .children_with_response(|ui| {
                                if let Some(Some(frames)) = self.cache.get(&key) {
                                    visible_bytes += frames.bytes;
                                    let mut index = 0;
                                    if frames.images.len() > 1 {
                                        animated += 1;
                                        let t = self.elapsed % frames.ends.last().unwrap();
                                        index = frames.ends.partition_point(|e| *e <= t);
                                        wake = wake.min(frames.ends[index] - t);
                                        if self
                                            .indices
                                            .insert(i, index)
                                            .is_some_and(|prev| prev != index)
                                        {
                                            self.changes += 1;
                                        }
                                    }
                                    ui.image(&frames.images[index]).size(card_w - 8., 68.);
                                } else {
                                    ui.row().h(68).children(|ui| {
                                        ui.text(if card.path.as_os_str().is_empty() {
                                            "▶"
                                        } else {
                                            "…"
                                        });
                                    });
                                }
                                ui.text(format_args!(
                                    "{}{} · {}",
                                    if card.star { "★ " } else { "" },
                                    card.kind,
                                    card.title
                                ))
                                .text_size(12)
                                .w(card_w - 10.)
                                .truncate();
                            });
                        if response.clicked() {
                            self.selected = i;
                        }
                    }
                });
        });
        let (first, offset) = ui.top_row(&list);
        let top = first as f32 * row_h + offset;
        if self.top != top || self.viewport != list.rect().h {
            self.top = top;
            self.viewport = list.rect().h;
            if !self.scroll {
                ui.request_repaint();
            }
        }
        if self.auto && (25..26).contains(&age) {
            ui.set_top_row(&list, 0, 0);
        }
        if self.scroll && running && rows > 0 {
            let range = (rows as f32 * row_h - height + 128.).max(1.);
            let offset = (((self.clock.as_millis() / 16) * 16) as f32 * 0.18) % (2. * range);
            let offset = range - (range - offset).abs();
            ui.set_top_row(&list, (offset / row_h) as usize, offset % row_h);
            ui.request_repaint_after(Duration::from_millis(16));
        }
        self.cache.retain(|key, _| visible.contains(key));
        let mut loaded = false;
        self.jobs.retain(|key, rx| match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => true,
            result => {
                if visible.contains(key) {
                    self.cache.insert(*key, result.ok().flatten());
                    loaded = true;
                }
                false
            }
        });
        let mb = visible_bytes as f64 / 1048576.;
        ui.row().w_fill().px(16).py(10).gap(14).children(|ui| {
            ui.text(format_args!(
                "{} 张卡片   /   {} 张动图   /   {:.1} MiB 像素",
                count, animated, mb
            ));
            ui.text(if self.auto && running {
                "压测中"
            } else if self.auto {
                "已暂停"
            } else if active {
                "前台"
            } else {
                "已暂停"
            })
            .muted();
        });
        if loaded || !self.jobs.is_empty() {
            ui.request_repaint_after(Duration::from_millis(16));
        }
        if running && animated > 0 {
            ui.request_repaint_after(Duration::from_millis(wake.max(50)));
        }
        if self.seconds > 0 {
            ui.request_repaint_after(Duration::from_millis(500));
        }
        if self.report.elapsed() >= Duration::from_secs(1) {
            println!(
                "t={} focused={} scroll={} visible={} gif={} pixels={:.1}MiB jobs={} ui={} changes={} scale={} side={}",
                age,
                active,
                self.scroll,
                count,
                animated,
                mb,
                self.jobs.len(),
                self.ticks,
                self.changes,
                scale,
                side
            );
            self.report = now;
            self.ticks = 0;
            self.changes = 0;
        }
    }
}
fn main() -> Result<(), cpui::Error> {
    let args: Vec<_> = std::env::args().collect();
    let value = |key: &str| args.windows(2).find(|a| a[0] == key).map(|a| a[1].as_str());
    let root = value("--workshop")
        .map(PathBuf::from)
        .unwrap_or_else(library::default_workshop);
    let start = Instant::now();
    let mut cards = library::scan(&root);
    println!(
        "scan_ms={} cards={} gif={} favorites={}",
        start.elapsed().as_millis(),
        cards.len(),
        cards.iter().filter(|c| c.gif).count(),
        cards.iter().filter(|c| c.star).count()
    );
    if let Some(n) = value("--gifs").and_then(|s| s.parse::<usize>().ok()) {
        cards.sort_by_key(|c| !c.gif);
        for card in cards.iter_mut().skip(n) {
            card.gif = false;
        }
    }
    let auto = args.iter().any(|a| a == "--auto");
    let seconds = value("--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(if auto { 36 } else { 0 });
    if seconds > 0 {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds + 1));
            std::process::exit(0);
        });
    }
    let now = Instant::now();
    cpui::run(
        Options::new("CPUI · 主题宫格性能验证").size(1053, 673),
        Gallery {
            top: 0.,
            viewport: 0.,
            clock: Duration::ZERO,
            cards,
            cache: HashMap::new(),
            jobs: HashMap::new(),
            last: now,
            elapsed: 0,
            report: now,
            started: now,
            ticks: 0,
            changes: 0,
            indices: HashMap::new(),
            animate: true,
            scroll: false,
            selected: 0,
            seconds,
            auto,
        },
    )
}
