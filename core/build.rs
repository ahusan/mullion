fn main() {
    slint_build::compile("../ui/src/main_window.slint").unwrap();
    embed_windows_resources();
}

/// Embeds the app icon (and version metadata) into the exe, so Explorer,
/// the taskbar, Alt-Tab and the installer all show the mark rather than a
/// generic binary icon.
///
/// Keyed off the *target* OS, not `cfg!(windows)`: a build script runs on
/// the host, so `cfg!(windows)` is false for the usual cross-build from
/// WSL - which would silently skip this entirely and ship an icon-less exe.
fn embed_windows_resources() {
    println!("cargo:rerun-if-changed=../assets/mullion.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/mullion.ico");
    res.set("ProductName", "Mullion");
    res.set("FileDescription", "Mullion - Windows system toolkit");
    res.set("LegalCopyright", "MIT licensed");
    if let Err(e) = res.compile() {
        // A missing resource compiler shouldn't break the build; the app
        // runs fine, it just falls back to a default icon in Explorer.
        println!("cargo:warning=could not embed Windows resources: {e}");
    }
}
