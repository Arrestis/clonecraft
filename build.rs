fn main() {
    #[cfg(windows)]
    if std::path::Path::new("assets/icon.ico").exists() {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        let _ = r.compile();
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
