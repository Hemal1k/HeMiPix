// Embeds the icon and the version info into HeMiPix.exe.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=src");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/HeMiPix.ico")
        .set("FileDescription", "HeMiPix")
        .set("ProductName", "HeMiPix")
        .set("CompanyName", "HeMi")
        .set("LegalCopyright", "© Richard Hemala");
    // the manifest (PerMonitorV2, Common Controls 6) comes from gpui (a second one would be a duplicate resource)
    res.compile().expect("resources");
}
