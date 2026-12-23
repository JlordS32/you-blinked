fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/icon.ico")
        .set("ProductName", "You Blinked")
        .set("FileDescription", "You Blinked")
        .set("LegalCopyright", "MIT licence");
    resource.compile().expect("the icon and version details could not be added");
}
