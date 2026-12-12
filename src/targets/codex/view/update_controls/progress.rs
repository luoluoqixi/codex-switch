use super::*;
use crate::app::{
    shell,
    update::download::{self, Installer},
};
use gpui_kit::component::progress::Progress;

struct DownloadWindow {
    version: String,
    state: download::Progress,
    cancel: Option<async_channel::Sender<()>>,
}

impl Render for DownloadWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = crate::tr!("update.downloading"; version=self.version);
        let download::Progress { bytes, total } = self.state;
        let percent = total.map_or(0., |n| 100. * bytes as f32 / n as f32);
        let mib = |n: u64| n as f64 / 1048576.;
        let detail = match total {
            Some(n) => format!(
                "{:.1} / {:.1} MiB   ·   {:.0}%",
                mib(bytes),
                mib(n),
                percent
            ),
            None if bytes == 0 => crate::tr!("update.preparing").to_string(),
            None => format!("{:.1} MiB", mib(bytes)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .p_4()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(div().font_semibold().child(title.clone()))
                    .child(
                        Progress::new("update-progress")
                            .accessibility_label(title)
                            .loading(total.is_none())
                            .value(percent),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    )
                    .child(
                        Button::new("cancel-update-download")
                            .outline()
                            .label(crate::tr!("native_prompt.cancel"))
                            .on_click(cx.listener(|this, _, window, _| {
                                this.cancel.take();
                                window.remove_window();
                            })),
                    ),
            )
    }
}

pub(super) fn start(owner: WeakEntity<Switcher>, info: UpdateInfo, cx: &mut App) {
    let Some(owner) = owner.upgrade() else { return };
    if let Some(handle) = owner.read(cx).update_download {
        let _ = cx.update_window(handle, |_, window, _| window.activate_window());
        return;
    }
    let (bounds, display_id) =
        crate::app::window::window_placement::centered_on_main(size(px(380.), px(144.)), cx);
    let options = WindowOptions {
        titlebar: None,
        kind: gpui_kit::WindowKind::Floating,
        is_minimizable: false,
        is_resizable: false,
        app_owns_titlebar_drag: true,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        ..Default::default()
    };
    let (cancel, rx) = async_channel::bounded(1);
    let version = info.version().to_owned();
    let opened = open_window(options, cx, |window, cx| {
        crate::app::appearance::watch(window, cx);
        window.on_window_should_close(cx, |_, _| false);
        window.set_window_title(&crate::tr!("update.downloading";version=version));
        cx.new(|_| DownloadWindow {
            version: version.clone(),
            state: Default::default(),
            cancel: Some(cancel),
        })
    });
    let (handle, view) = match opened {
        Ok(pair) => pair,
        Err(err) => {
            show_result(owner, version, Err(format!("{err:#}")), cx);
            return;
        }
    };
    owner.update(cx, |this, cx| {
        this.update_download = Some(handle);
        cx.notify();
    });
    let (tx, events) = async_channel::unbounded();
    let job = cx.background_spawn(async move { download::run(info, tx, rx) });
    cx.spawn(async move |cx| {
        while let Ok(state) = events.recv().await {
            cx.update(|cx| {
                view.update(cx, |view, cx| {
                    view.state = state;
                    cx.notify();
                })
            });
        }
        let result = job.await;
        cx.update(|cx| {
            owner.update(cx, |this, cx| {
                this.update_download = None;
                cx.notify();
            });
            if view.read(cx).cancel.is_none() {
                return;
            }
            let _ = cx.update_window(handle, |_, window, _| window.remove_window());
            match result {
                Ok(None) => (),
                Ok(Some(installer)) => show_result(owner, version, Ok(installer), cx),
                Err(err) => show_result(owner, version, Err(format!("{err:#}")), cx),
            }
        });
    })
    .detach();
}

// The user may close Settings or open another dialog during a download.
fn show_result(
    owner: Entity<Switcher>,
    version: String,
    result: Result<Installer, String>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        loop {
            let shown = cx.update(|cx| {
                if shell::operation_pending(cx) {
                    return false;
                }
                let Some(parent) =
                    crate::platform::native_modal::active(cx).or_else(|| shell::show_main(cx))
                else {
                    return true;
                };
                cx.update_window(parent, |_, window, cx| {
                    if window.has_active_dialog(cx) {
                        return false;
                    }
                    window.activate_window();
                    prompt(owner.clone(), version.clone(), result.clone(), window, cx);
                    true
                })
                .unwrap_or(false)
            });
            if shown {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
        }
    })
    .detach();
}

fn prompt(
    owner: Entity<Switcher>,
    version: String,
    result: Result<Installer, String>,
    window: &mut Window,
    cx: &mut App,
) {
    owner.update(cx, |this, cx| this.set_prompt_open(true, cx));
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let close = owner.clone();
        let alert = alert
            .on_close(move |_, _, cx| close.update(cx, |this, cx| this.set_prompt_open(false, cx)));
        let installer = match &result {
            Err(message) => {
                return alert
                    .title(crate::tr!("update.download_failed"))
                    .description(message.clone())
                    .ok_text(crate::tr!("update.close"));
            }
            Ok(package) => package.clone(),
        };
        let path = installer.path.clone();
        let alert = alert
            .title(crate::tr!("update.install_now"; version = version))
            .child(
                div().flex().child(
                    Button::new("update-reveal-installer")
                        .outline()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label(crate::tr!("media.open_folder"))
                        .on_click(move |_, _, cx| cx.reveal_path(&path)),
                ),
            );
        if owner.read(cx).exit_needs_confirmation(cx) {
            return alert
                .description(crate::tr!("update.unsaved"))
                .ok_text(crate::tr!("update.close"));
        }
        let install_owner = owner.clone();
        alert
            .confirm()
            .description(crate::tr!("update.install_detail";path=installer.path.display()))
            .ok_text(crate::tr!("update.yes"))
            .cancel_text(crate::tr!("update.no"))
            .on_ok(move |_, _, cx| {
                let owner = install_owner.clone();
                let package = installer.clone();
                cx.defer(move |cx| {
                    owner.update(cx, |this, cx| {
                        if !this.exit_needs_confirmation(cx) {
                            this.quit_with_installer(Some(package), cx);
                        }
                    })
                });
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::{DownloadWindow, Installer, download, prompt};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, TestAppContext, WindowOptions, open_window};

    #[gpui_kit::test]
    fn release_dialog_offers_both_download_paths(cx: &mut TestAppContext) {
        use gpui_kit::component::WindowExt;
        let temp = tempfile::tempdir().unwrap();
        let (handle, workspace) =
            super::super::super::workspace_tests::open_workspace(cx, temp.path());
        let owner = cx.read(|cx| workspace.read(cx).codex().downgrade());
        let info=crate::app::update::parse_release(br#"<meta property='og:url' content='/luoluoqixi/codex-switch/releases/tag/v1.1.0'><main><h1>Release</h1></main>"#,"1.0.2").unwrap().unwrap();
        cx.update_window(handle, |_, window, cx| {
            window.open_alert_dialog(cx, move |alert, _, _| {
                super::super::release_dialog(alert, &info, owner.clone())
            });
            window.render_frame(cx);
            assert!(window.find("update-download").visible());
            if cfg!(any(target_os = "windows", target_os = "macos")) {
                assert!(window.find("update-install").visible());
            }
            assert!(window.try_find("ok").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn decline_keeps_installer_and_releases_the_workspace(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fixture.msi");
        std::fs::write(&path, b"fixture").unwrap();
        let (handle, workspace) =
            super::super::super::workspace_tests::open_workspace(cx, temp.path());
        let owner = cx.read(|cx| workspace.read(cx).codex().clone());
        cx.update_window(handle, |_, window, cx| {
            prompt(
                owner.clone(),
                "1.1.0".into(),
                Ok(Installer::fixture(path.clone())),
                window,
                cx,
            );
            window.render_frame(cx);
            assert!(window.find("ok").visible());
            assert!(window.find("update-reveal-installer").visible());
            assert!(owner.read(cx).prompt_open);
            window.click("cancel", cx);
            assert!(!owner.read(cx).operation_pending());
            assert_eq!(std::fs::read(path).unwrap(), b"fixture");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn progress_cancel_interrupts_only_the_download(cx: &mut TestAppContext) {
        let (cancel, rx) = async_channel::bounded(1);
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            open_window(
                WindowOptions {
                    titlebar: None,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| DownloadWindow {
                        version: "1.1.0".into(),
                        state: download::Progress {
                            bytes: 50,
                            total: Some(100),
                        },
                        cancel: Some(cancel),
                    })
                },
            )
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("cancel-update-download", cx);
            assert!(view.read(cx).cancel.is_none());
            assert!(rx.is_closed());
        })
        .unwrap();
    }
}
