//! Windows exe resources: the app icon and the version info shown in Explorer's "Properties >
//! Details". Runs only when the target is Windows and the build host is Windows (the `winresource`
//! build dependency is host-gated).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app-icon/icon.ico");
    #[cfg(windows)]
    embed_windows_resources();
}

#[cfg(windows)]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/app-icon/icon.ico")
        .set("ProductName", "ACSWorker")
        .set("FileDescription", "ACSWorker")
        .set("CompanyName", "DHPLab Consulting")
        .set("LegalCopyright", "Copyright (c) 2026 DHPLab Consulting")
        .set("OriginalFilename", "acsworker.exe");
    res.compile().expect("failed to compile the Windows resources (icon.ico, version info)");
}
