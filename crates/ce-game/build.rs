//! Puts the icon, name and version into the Windows exe.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut details = winresource::WindowsResource::new();
    details
        .set_icon("assets/icon.ico")
        .set("ProductName", "Compile Error: Inheritance")
        .set("FileDescription", "Compile Error: Inheritance");
    // Only decoration, so a missing Windows SDK must not stop anyone building the game.
    // tools/package.ps1 checks that it worked.
    if let Err(e) = details.compile() {
        println!("cargo:warning=no icon in the exe: {e}");
    }
}
