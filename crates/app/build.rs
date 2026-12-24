//! Gives the Windows program its icon. Nothing to do anywhere else.

fn main() {
    println!("cargo:rerun-if-changed=assets/polecat.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/polecat.ico").set("FileDescription", "Polecat").set("ProductName", "Polecat");
        if let Err(e) = r.compile() {
            println!("cargo:warning=The program has no icon: {e}");
        }
    }
}
