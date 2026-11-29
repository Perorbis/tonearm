//! Windows: embeds the app icon and version info in the executable. Cross-compiled on Linux
//! (`cargo xwin`), `llvm-rc` compiles the resources.

fn main() {
    println!("cargo:rerun-if-changed=packaging/tonearm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/tonearm.ico");
        res.set("ProductName", "Tonearm");
        res.set("FileDescription", "Tonearm");
        res.set("CompanyName", "Tonearm");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the icon: {e}");
        }
    }
}
