fn main() {
    #[cfg(target_os = "windows")]
    {
        let out_dir = std::env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string());
        let def_path = std::path::Path::new(&out_dir).join("storm_shell_ext.def");
        let _ = std::fs::write(
            &def_path,
            "LIBRARY storm_shell_ext\nEXPORTS\n    DllGetClassObject PRIVATE\n    DllCanUnloadNow PRIVATE\n",
        );
        println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def_path.display());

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
