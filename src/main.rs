#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod antigravity;
mod app;
mod cdp;
mod codex;
mod media_library;
mod persistence;
mod platform;

use crate::app::{animation, app_assets, appearance, i18n, logging, shell, single_instance};
use crate::codex::profile_store as store;
use gpui_kit::*;
use std::ffi::OsString;
use std::path::PathBuf;

pub(crate) const APP_NAME: &str = "Codex Switch";
pub(crate) const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const APP_REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub(crate) fn app_title() -> String {
    format!("{APP_NAME} - {APP_VERSION}")
}

#[derive(Default)]
struct StartupOptions {
    config_directory: Option<PathBuf>,
    launched_at_login: bool,
}

impl StartupOptions {
    fn parse(args: impl IntoIterator<Item = OsString>) -> anyhow::Result<Self> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == crate::app::startup::LAUNCH_AT_LOGIN_ARG {
                anyhow::ensure!(
                    !options.launched_at_login,
                    crate::tr!("main.too_many_arguments")
                );
                options.launched_at_login = true;
            } else if arg == "--codex-dir" {
                anyhow::ensure!(
                    options.config_directory.is_none(),
                    crate::tr!("main.too_many_arguments")
                );
                options.config_directory =
                    Some(args.next().map(PathBuf::from).ok_or_else(|| {
                        anyhow::anyhow!(crate::tr!("main.codex_dir_requires_a_directory_argument"))
                    })?);
            } else {
                anyhow::bail!(crate::tr!("main.usage_codex_switch_codex_dir_directory"));
            }
        }
        Ok(options)
    }
}

fn config_directory(directory: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    if let Some(path) = directory {
        return Ok(std::path::absolute(path)?);
    }
    // Use the user's Codex directory unless an explicit directory was supplied.
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .ok_or_else(|| {
            anyhow::anyhow!(crate::tr!(
                "main.could_not_find_your_home_directory_specify_a_directory"
            ))
        })?;
    Ok(PathBuf::from(home).join(".codex"))
}

fn main() -> anyhow::Result<()> {
    logging::init();
    crate::log_info!(
        "{} {} starting{}",
        APP_NAME,
        APP_VERSION,
        std::env::current_exe()
            .ok()
            .map(|path| format!(" from {}", path.display()))
            .unwrap_or_default()
    );
    i18n::set_language(i18n::Language::detect());
    let options = StartupOptions::parse(std::env::args_os().skip(1))?;
    // An older build may have registered this debug executable as a login item.
    if cfg!(debug_assertions) && options.launched_at_login {
        return Ok(());
    }
    let Some(instance) = single_instance::SingleInstance::acquire()? else {
        return Ok(());
    };
    let activation_requests = instance.activation_requests();
    let store = store::Store::new(config_directory(options.config_directory)?);
    i18n::set_language(store.initialize_language()?);
    let animation_effects = store.animation_effects().unwrap_or_default();
    let appearance = store.appearance().unwrap_or_default();
    let startup_page = store.startup_page().unwrap_or_default();
    // Windows otherwise quits when its last window closes, even if a tray icon
    // and application-owned state are still alive. Debug and release share this.
    let app = application()
        .with_assets(app_assets::AppAssets)
        .with_quit_mode(QuitMode::Explicit);
    app.on_reopen(|cx| {
        shell::show_main(cx);
    });
    app.run(move |cx| {
        init(cx);
        animation::apply(animation_effects, cx);
        appearance::apply(appearance, cx);
        #[cfg(target_os = "macos")]
        app_assets::set_macos_application_icon();
        crate::app::settings_window::bind_keys(cx);
        antigravity::custom_rules_window::bind_keys(cx);
        antigravity::framing_window::bind_keys(cx);
        codex::view::bind_keys(cx);
        shell::start(store, options.launched_at_login, startup_page, cx);
        cx.spawn(async move |cx| {
            while activation_requests.recv().await.is_ok() {
                cx.update(|cx| {
                    shell::show_main(cx);
                });
            }
        })
        .detach();
    });
    drop(instance);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::StartupOptions;
    use std::{ffi::OsString, path::PathBuf};

    fn parse(args: &[&str]) -> anyhow::Result<StartupOptions> {
        StartupOptions::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn manual_launch_does_not_set_login_marker() {
        let options = parse(&[]).unwrap();
        assert!(!options.launched_at_login);
        assert!(options.config_directory.is_none());

        let options = parse(&["--codex-dir", "custom codex directory"]).unwrap();
        assert!(!options.launched_at_login);
        assert_eq!(
            options.config_directory,
            Some(PathBuf::from("custom codex directory"))
        );
    }

    #[test]
    fn login_marker_supports_default_and_custom_directories_in_either_order() {
        let marker = crate::app::startup::LAUNCH_AT_LOGIN_ARG;
        let options = parse(&[marker]).unwrap();
        assert!(options.launched_at_login);
        assert!(options.config_directory.is_none());

        for args in [
            [marker, "--codex-dir", "custom codex directory"],
            ["--codex-dir", "custom codex directory", marker],
        ] {
            let options = parse(&args).unwrap();
            assert!(options.launched_at_login);
            assert_eq!(
                options.config_directory,
                Some(PathBuf::from("custom codex directory"))
            );
        }
    }

    #[test]
    fn login_marker_as_directory_value_does_not_mark_a_manual_launch() {
        let marker = crate::app::startup::LAUNCH_AT_LOGIN_ARG;
        let options = parse(&["--codex-dir", marker]).unwrap();
        assert!(!options.launched_at_login);
        assert_eq!(options.config_directory, Some(PathBuf::from(marker)));
    }

    #[test]
    fn startup_options_reject_missing_duplicate_and_unknown_arguments() {
        let marker = crate::app::startup::LAUNCH_AT_LOGIN_ARG;
        for args in [
            vec!["--codex-dir"],
            vec![marker, "--codex-dir"],
            vec![marker, marker],
            vec!["--codex-dir", "first", "--codex-dir", "second"],
            vec!["--unknown"],
            vec!["--codex-dir", "custom", "extra"],
        ] {
            assert!(
                parse(&args).is_err(),
                "accepted invalid arguments: {args:?}"
            );
        }
    }
}
