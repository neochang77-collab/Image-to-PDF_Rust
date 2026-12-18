fn main() {
    // Embed app.ico as the .exe's file icon (Windows only).
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("app.ico");
        res.set("ProductName", "Image to PDF");
        res.set("FileDescription", "Image to PDF");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
}
