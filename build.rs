use embed_manifest::manifest::DpiAwareness;
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Per-monitor v2 DPI awareness: every coordinate winmgr sees is in
        // physical pixels, on every monitor.
        let manifest = new_manifest("winmgr").dpi_awareness(DpiAwareness::PerMonitorV2);
        embed_manifest(manifest).expect("unable to embed manifest");
        // The exe's icon (resource id 1, which the tray icon loads too) and
        // version details from Cargo.toml.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/winmgr.ico");
        res.compile().expect("unable to embed the icon");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/winmgr.ico");
}
