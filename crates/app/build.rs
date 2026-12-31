//! 把版本資訊、應用程式資訊清單和圖示放進 exe（關於頁的版本要和 exe 的檔案版本一致）。
//!
//! 版本號取自 Cargo 的套件版本，關於頁顯示的也是同一個值。
//! 資源編譯器只有 Windows 上才有，所以在其他系統上建置時（例如在 Linux 上做型別檢查）跳過這一步。

/// 資訊清單裡要換成版本號的位置。
const MANIFEST_VERSION_SLOT: &str = "{VERSION}";

/// 資訊清單要四段數字的版本。取套件版本的主、次、修訂三段，第四段固定是 0，
/// 和 exe 的檔案版本、關於頁顯示的版本是同一個來源。
fn manifest_version() -> String {
    format!(
        "{}.{}.{}.0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    )
}

/// 讓系統知道本程式自己處理每個螢幕的縮放比例，並使用新版的通用控制項外觀。
/// 不要求系統管理員權限。
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="marvin3991.ForgotShift" version="{VERSION}"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#;

/// 版本資訊的語言：繁體中文（台灣）。
const LANGUAGE_ZH_TW: u16 = 0x0404;

// 圖示的資源編號和檔案位置。執行時載入圖示用的是同一個檔案裡的同一組值。
#[path = "src/icon.rs"]
mod icon;

/// 圖示檔的完整路徑。資源編譯器從哪個資料夾找相對路徑不一定，所以給完整的。
fn icon_path(file: &str) -> String {
    let folder = std::env::var("CARGO_MANIFEST_DIR").expect("Cargo 建置時一定會設定這個環境變數");
    let path = file.split('/').fold(std::path::PathBuf::from(folder), |path, part| path.join(part));
    path.to_str().expect("專案的路徑要是 UTF-8").to_owned()
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    for file in [icon::FILE_NORMAL, icon::FILE_PAUSED] {
        println!("cargo:rerun-if-changed={file}");
    }
    let target_is_windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    if !target_is_windows || !cfg!(windows) {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_manifest(&MANIFEST.replace(MANIFEST_VERSION_SLOT, &manifest_version()))
        .set_language(LANGUAGE_ZH_TW)
        .set("ProductName", "ForgotShift")
        .set("FileDescription", "ForgotShift")
        .set("OriginalFilename", "ForgotShift.exe")
        .set("LegalCopyright", "Copyright (c) 2026 Marvin (marvin3991). MIT License.")
        .set_icon_with_id(&icon_path(icon::FILE_NORMAL), &icon::RESOURCE_NORMAL.to_string())
        .set_icon_with_id(&icon_path(icon::FILE_PAUSED), &icon::RESOURCE_PAUSED.to_string());
    if let Err(error) = resource.compile() {
        // 沒有版本資訊和資訊清單的 exe 不能交付，所以讓建置失敗，不要默默略過。
        panic!("無法編譯 Windows 資源：{error}");
    }
}
