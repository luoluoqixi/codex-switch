fn main() {
    println!("cargo:rerun-if-changed=assets/windows.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("无法编译 Windows 应用图标资源");
    }

    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "src/media_library/live_wallpaper/macos.m";
        println!("cargo:rerun-if-changed={source}");
        for framework in [
            "AppKit",
            "AVFoundation",
            "AVKit",
            "CoreMedia",
            "CoreGraphics",
            "WebKit",
            "UniformTypeIdentifiers",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        // The Objective-C @available checks need Clang's Darwin builtins at link time.
        println!("cargo:rustc-link-arg=-fapple-link-rtlib");
        cc::Build::new()
            .file(source)
            .flag("-fobjc-arc")
            .compile("codex_switch_wallpaper");
    }
}
