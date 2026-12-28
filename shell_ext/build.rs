fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../assets/AppIcon.ico");

    #[cfg(target_os = "windows")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = std::env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string());
        let def_path = std::path::Path::new(&out_dir).join("storm_shell_ext.def");
        let _ = std::fs::write(
            &def_path,
            "LIBRARY storm_shell_ext\nEXPORTS\n    DllGetClassObject PRIVATE\n    DllCanUnloadNow PRIVATE\n",
        );
        println!("cargo:rustc-cdylib-link-arg=/DEF:{}", def_path.display());

        let pkg_ver = env!("CARGO_PKG_VERSION");
        let win_ver = format!("{pkg_ver}.0");
        let mut res = winres::WindowsResource::new();
        let ico = std::path::Path::new("../assets/AppIcon.ico");
        if ico.exists() {
            res.set_icon(ico.to_str().unwrap_or("../assets/AppIcon.ico"));
        }
        res.set("ProductName", "STORM ARCHIVATOR");
        res.set("FileDescription", "STORM ARCHIVATOR Windows 11 Shell Extension");
        res.set("CompanyName", "STORM TEAM");
        res.set("ProductVersion", pkg_ver);
        res.set("FileVersion", &win_ver);
        res.compile().expect("Failed to compile shell_ext Windows resources");
    }
}
