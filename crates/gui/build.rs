// Embeds the icon, version info and manifest (per-monitor DPI v2, Windows 10/11)
// into foxtrot-gui.exe.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/rapture.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../assets/rapture.ico")
        .set("FileDescription", "Rapture Foxtrot")
        .set("ProductName", "Rapture Foxtrot")
        .set("CompanyName", "Richard Hemala")
        .set("LegalCopyright", "© 2026 Richard Hemala")
        .set("ProductVersion", &version)
        .set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>"#,
        );
    if let Err(e) = res.compile() {
        // A missing resource compiler must not stop a debug build; the exe
        // then only lacks its icon and manifest.
        println!("cargo:warning=resources not embedded: {e}");
    }
}
