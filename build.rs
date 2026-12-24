fn main() {
    println!("cargo:rerun-if-changed=myna.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        if std::path::Path::new("myna.ico").is_file() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("myna.ico");
            res.set("ProductName", "Myna");
            res.set(
                "FileDescription",
                "Myna — A lightweight web browser written in Rust",
            );
            res.set("CompanyName", "Myna");
            res.set("LegalCopyright", "MIT License");
            if let Err(err) = res.compile() {
                panic!("Failed to compile Windows icon resource: {err}");
            }
        }
    }
}
