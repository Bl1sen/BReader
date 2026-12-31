fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("FileDescription", "Manga Reader")
            .set("ProductName", "Manga Reader")
            .compile()
            .expect("could not embed the icon");
    }
}
