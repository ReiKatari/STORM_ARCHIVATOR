fn main() {
    println!("cargo:rerun-if-changed=assets/AppIcon.ico");
    println!("cargo:rerun-if-changed=assets/icon_128.png");
    println!("cargo:rerun-if-changed=assets/guide/explorer.png");
    println!("cargo:rerun-if-changed=assets/guide/pack.png");
    println!("cargo:rerun-if-changed=assets/guide/tools.png");
    println!("cargo:rerun-if-changed=assets/guide/settings.png");
    println!("cargo:rerun-if-changed=ui/index.html");
    println!("cargo:rerun-if-changed=ui/styles.css");
    println!("cargo:rerun-if-changed=ui/i18n.js");
    println!("cargo:rerun-if-changed=ui/charts.js");
    println!("cargo:rerun-if-changed=ui/guide.js");
    println!("cargo:rerun-if-changed=ui/app.js");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(target_os = "windows")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let pkg_ver = env!("CARGO_PKG_VERSION");
        let win_ver = format!("{pkg_ver}.0");
        let mut res = winres::WindowsResource::new();
        if std::path::Path::new("assets/AppIcon.ico").exists() {
            res.set_icon("assets/AppIcon.ico");
        }
        res.set("ProductName", "STORM ARCHIVATOR");
        res.set("FileDescription", "STORM ARCHIVATOR");
        res.set("CompanyName", "STORM TEAM");
        res.set("ProductVersion", pkg_ver);
        res.set("FileVersion", &win_ver);
        let manifest = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{win_ver}" processorArchitecture="*" name="STORM.ARCHIVATOR.App" type="win32"/>
  <description>STORM ARCHIVATOR</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <ws2:longPathAware xmlns:ws2="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</ws2:longPathAware>
    </windowsSettings>
  </application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#
        );
        res.set_manifest(&manifest);
        res.compile().expect("Failed to compile Windows resources");
        if let Ok(out_dir) = std::env::var("OUT_DIR") {
            let res_lib = std::path::Path::new(&out_dir).join("resource.lib");
            if res_lib.exists() {
                println!("cargo:rustc-link-arg-bin=storm_sfx={}", res_lib.display());
            }
        }
    }
}
