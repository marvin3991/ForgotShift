//! 檢查相依套件裡沒有網路相關的套件（程式完全不連網）。

use std::path::Path;

use serde_json::Value;

use crate::cargo_output;

/// 禁用的套件：網路用戶端、網路協定實作、TLS，以及會帶進網路功能的非同步執行環境。
///
/// 只要相依清單（包含建置和測試用的套件）裡出現任何一個就失敗。
/// 需要新增或移除時直接改這份清單，並在 PR 說明原因。
pub const DENIED: &[&str] = &[
    "async-io",
    "async-std",
    "attohttpc",
    "curl",
    "curl-sys",
    "grpcio",
    "h2",
    "h3",
    "hickory-resolver",
    "hyper",
    "hyper-util",
    "isahc",
    "lettre",
    "libp2p",
    "minreq",
    "mio",
    "native-tls",
    "openssl",
    "openssl-sys",
    "opentelemetry",
    "quinn",
    "reqwest",
    "rustls",
    "schannel",
    "self_update",
    "sentry",
    "smol",
    "socket2",
    "ssh2",
    "surf",
    "tokio",
    "tokio-tungstenite",
    "tonic",
    "trust-dns-resolver",
    "tungstenite",
    "update-informer",
    "ureq",
    "websocket",
];

/// `windows` 系列套件裡和網路有關的功能開關，開頭符合就算。
///
/// 後面四項走 COM 或 WinRT，不會在 exe 的匯入表留下網路程式庫的名稱，`imports` 的檢查看不到，
/// 只有這裡擋得到：`Web` 是 WinRT 的 HTTP、訂閱來源與網頁檢視，`Win32_Web` 是內嵌瀏覽器，
/// `Win32_Data_Xml_MsXml` 有 `IXMLHTTPRequest`，`Win32_System_Com_Urlmon` 有 `URLDownloadToFile`。
pub const DENIED_WINDOWS_FEATURES: &[&str] = &[
    "Win32_Networking",
    "Win32_NetworkManagement",
    "Networking",
    "Web",
    "Win32_Web",
    "Win32_Data_Xml_MsXml",
    "Win32_System_Com_Urlmon",
    "Win32_Devices_WebServicesOnDevices",
    // 這三個命名空間裡有從網址載入內容的函式，例如 `XmlDocument::LoadFromUriAsync`、
    // `RandomAccessStreamReference::CreateFromUri`。
    "Data_Xml_Dom",
    "Storage_Streams",
    "Media_Core",
];

/// `winapi` 套件裡和網路有關的功能開關，名稱完全相同才算。目前沒有用到這個套件，這是預防。
pub const DENIED_WINAPI_FEATURES: &[&str] =
    &["mswsock", "urlmon", "winhttp", "wininet", "winsock2", "ws2def", "ws2ipdef", "ws2tcpip"];

/// 從 `cargo metadata` 的輸出找出違規的項目。
pub fn offenders(metadata: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let name = package["name"].as_str().unwrap_or_default();
        if DENIED.contains(&name) {
            found.push(format!("{name} {}", package["version"].as_str().unwrap_or_default()));
        }
    }
    for node in metadata["resolve"]["nodes"].as_array().into_iter().flatten() {
        let id = node["id"].as_str().unwrap_or_default();
        // 名稱從套件清單對回來。套件代碼通常是「來源#名稱@版本」，但來源是本機路徑或 git、
        // 最後一段路徑又和套件同名時會省略名稱，不能只靠拆代碼。清單裡找不到時才拆代碼。
        let listed = metadata["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|package| package["id"].as_str() == Some(id))
            .and_then(|package| package["name"].as_str());
        let name = listed.unwrap_or_else(|| {
            let tail = id.rsplit('#').next().unwrap_or_default();
            tail.split('@').next().unwrap_or_default()
        });
        // `windows` 系列的名稱都以 windows 開頭。
        let is_windows = name.starts_with("windows");
        let is_winapi = name == "winapi";
        if !is_windows && !is_winapi {
            continue;
        }
        for feature in node["features"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let denied = if is_windows {
                DENIED_WINDOWS_FEATURES.iter().any(|denied| feature.starts_with(denied))
            } else {
                DENIED_WINAPI_FEATURES.contains(&feature)
            };
            if denied {
                found.push(format!("{id} 的功能 {feature}"));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

pub fn check(root: &Path) -> Result<(), String> {
    let text = cargo_output(root, &["metadata", "--format-version", "1", "--locked"])?;
    let metadata: Value =
        serde_json::from_str(&text).map_err(|error| format!("看不懂 cargo metadata 的輸出：{error}"))?;
    let packages = metadata["packages"].as_array().map_or(0, Vec::len);
    if packages == 0 {
        return Err("cargo metadata 沒有列出任何套件，無法檢查。".to_owned());
    }
    let found = offenders(&metadata);
    if found.is_empty() {
        println!("已檢查 {packages} 個套件，沒有網路相關的套件。");
        return Ok(());
    }
    Err(format!("相依清單裡有網路相關的項目：\n  {}", found.join("\n  ")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn clean_metadata_has_no_offenders() {
        let metadata = json!({
            "packages": [{"name": "serde", "version": "1.0.0"}, {"name": "windows", "version": "0.101.0"}],
            "resolve": {"nodes": [
                {"id": "registry+https://example.invalid#windows@0.101.0", "features": ["Win32_Foundation", "Win32_UI_Shell"]},
            ]},
        });
        assert!(offenders(&metadata).is_empty());
    }

    #[test]
    fn a_denied_crate_is_reported_with_its_version() {
        let metadata = json!({
            "packages": [{"name": "serde", "version": "1.0.0"}, {"name": "reqwest", "version": "0.12.0"}],
            "resolve": {"nodes": []},
        });
        assert_eq!(offenders(&metadata), ["reqwest 0.12.0"]);
    }

    #[test]
    fn a_networking_feature_of_the_windows_crate_is_reported() {
        let metadata = json!({
            "packages": [{"name": "windows", "version": "0.101.0"}],
            "resolve": {"nodes": [
                {"id": "registry+https://example.invalid#windows@0.101.0", "features": ["Win32_Foundation", "Win32_Networking_WinSock"]},
                {"id": "registry+https://example.invalid#serde@1.0.0", "features": ["Networking"]},
            ]},
        });
        let found = offenders(&metadata);
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("Win32_Networking_WinSock"));
    }

    #[test]
    fn http_reachable_through_com_or_winrt_is_reported() {
        // 這些功能不會在 exe 的匯入表留下網路程式庫的名稱，只有這一道檢查擋得到。
        let features = ["Win32_Data_Xml_MsXml", "Web_Syndication", "Web_AtomPub", "Win32_System_Com_Urlmon"];
        for feature in features {
            let metadata = json!({
                "packages": [{"name": "windows", "version": "0.101.0"}],
                "resolve": {"nodes": [
                    {"id": "registry+https://example.invalid#windows@0.101.0", "features": ["Win32_Foundation", feature]},
                ]},
            });
            let found = offenders(&metadata);
            assert_eq!(found.len(), 1, "{feature}");
            assert!(found[0].ends_with(feature), "{feature}");
        }
    }

    #[test]
    fn networking_features_of_the_winapi_crate_are_reported() {
        let metadata = json!({
            "packages": [{"name": "winapi", "version": "0.3.9"}],
            "resolve": {"nodes": [
                {"id": "registry+https://example.invalid#winapi@0.3.9", "features": ["winuser", "winhttp", "wininet", "urlmon", "winsock2"]},
            ]},
        });
        let found = offenders(&metadata);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(!found.iter().any(|item| item.ends_with("winuser")));
    }

    #[test]
    fn a_patched_or_git_copy_of_the_windows_crate_is_still_checked() {
        // 來源是本機路徑或 git、而且最後一段路徑和套件同名時，Cargo 的套件代碼會省略名稱，只剩版本。
        let id = "path+file:///C:/work/vendor/windows#0.101.0";
        let metadata = json!({
            "packages": [{"name": "windows", "version": "0.101.0", "id": id}],
            "resolve": {"nodes": [{"id": id, "features": ["Win32_Foundation", "Win32_Networking_WinHttp"]}]},
        });
        let found = offenders(&metadata);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].ends_with("Win32_Networking_WinHttp"));
    }

    #[test]
    fn downloads_reachable_through_other_winrt_namespaces_are_reported() {
        // 這些命名空間裡有從網址載入的函式（例如 `XmlDocument::LoadFromUriAsync`）。
        for feature in ["Data_Xml_Dom", "Storage_Streams", "Media_Core"] {
            let metadata = json!({
                "packages": [{"name": "windows", "version": "0.101.0"}],
                "resolve": {"nodes": [
                    {"id": "registry+https://example.invalid#windows@0.101.0", "features": [feature]},
                ]},
            });
            assert_eq!(offenders(&metadata).len(), 1, "{feature}");
        }
    }

    #[test]
    fn the_deny_list_is_sorted_and_has_no_duplicates() {
        let mut sorted = DENIED.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, DENIED);
    }
}
