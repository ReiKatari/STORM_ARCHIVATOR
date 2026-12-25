fn main() {
    #[cfg(target_os = "windows")]
    {
        let ico = std::path::Path::new("../assets/AppIcon.ico");
        if ico.exists() {
            let mut res = winres::WindowsResource::new();
            res.set_icon(ico.to_str().unwrap_or("../assets/AppIcon.ico"));
            res.set("ProductName", "STORM ARCHIVATOR");
            res.set("FileDescription", "STORM ARCHIVATOR Windows 11 Shell Extension");
            res.set("CompanyName", "STORM TEAM");
            let _ = res.compile();
        }
    }
}
