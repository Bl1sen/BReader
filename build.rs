fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("FileDescription", "BReader")
            .set("ProductName", "BReader")
            .compile()
            .expect("could not embed the icon");
    }
}
