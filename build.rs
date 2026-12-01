//! Embeds the application icon and version info into procforge.exe on Windows,
//! so Explorer, the taskbar and desktop shortcuts show the ProcForge badge.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icons/procforge.ico");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icons/procforge.ico")
                .set("ProductName", "ProcForge")
                .set("FileDescription", "ProcForge procedural modeler");
            // A missing resource compiler shouldn't break the build; just skip the icon.
            if let Err(e) = res.compile() {
                println!("cargo:warning=could not embed the Windows icon ({e}); the build continues without it");
            }
        }
    }
}
