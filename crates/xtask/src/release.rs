//! 發行前確認 tag 和套件的版本號對得上。
//!
//! 發行流程由 `v` 開頭的 tag 觸發。tag 打錯（忘了改版本號、多打一段、指到別的版本）時要在建置之前就停下，
//! 否則會做出一個名稱寫著某一版、exe 裡卻是另一版的 Release。

use std::path::Path;

use serde_json::Value;

use crate::cargo_output;

/// 主程式的套件名稱。發行的版本就是它的版本。
const APP_PACKAGE: &str = "forgotshift-app";

/// 版本號有幾段：主、次、修訂。
const VERSION_PARTS: usize = 3;

/// 從 tag 取出版本號：`v` 加上三段數字，例如 `v1.0.0`。其他寫法都不接受。
pub fn version_from_tag(tag: &str) -> Result<&str, String> {
    let problem = || format!("tag 要是 v 加上三段數字，例如 v1.0.0；收到的是「{tag}」。");
    let version = tag.strip_prefix('v').ok_or_else(problem)?;
    // 每一段只能是數字，而且不能在開頭多一個 0（Cargo 不接受那種版本號）。
    let is_number = |part: &str| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) && (part.len() == 1 || !part.starts_with('0'))
    };
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() == VERSION_PARTS && parts.iter().all(|part| is_number(part)) { Ok(version) } else { Err(problem()) }
}

/// tag 和套件的版本號要相同。
pub fn check_versions(tag: &str, package_version: &str) -> Result<(), String> {
    let version = version_from_tag(tag)?;
    if version == package_version {
        return Ok(());
    }
    Err(format!("tag 是 {tag}，{APP_PACKAGE} 的版本卻是 {package_version}。先把版本號改好並合併，再打 tag。"))
}

/// 從 `cargo metadata` 的結果裡找出主程式的版本。
fn app_version(metadata: &Value) -> Option<&str> {
    metadata["packages"].as_array()?.iter().find(|package| package["name"] == APP_PACKAGE)?["version"].as_str()
}

/// 確認 `tag` 和這個 repo 裡主程式的版本一致。
pub fn check(root: &Path, tag: &str) -> Result<(), String> {
    // 先看 tag 的寫法：寫錯的話不用問 cargo 就知道。
    version_from_tag(tag)?;
    let text = cargo_output(root, &["metadata", "--format-version", "1", "--no-deps", "--locked"])?;
    let metadata: Value =
        serde_json::from_str(&text).map_err(|error| format!("看不懂 cargo metadata 的輸出：{error}"))?;
    let version = app_version(&metadata).ok_or_else(|| format!("cargo metadata 裡找不到 {APP_PACKAGE} 的版本。"))?;
    check_versions(tag, version)?;
    println!("tag {tag} 和 {APP_PACKAGE} 的版本 {version} 一致。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_v_followed_by_three_numbers() {
        assert_eq!(version_from_tag("v1.0.0"), Ok("1.0.0"));
        assert_eq!(version_from_tag("v0.1.0"), Ok("0.1.0"));
        assert_eq!(version_from_tag("v10.20.30"), Ok("10.20.30"));
        let rejected = [
            "",
            "v",
            "1.0.0",
            "V1.0.0",
            "v1.0",
            "v1.0.0.0",
            "v1.0.0-rc1",
            "v1.0.x",
            "v1..0",
            // 開頭多一個 0 的寫法 Cargo 不接受，版本號不可能長這樣。
            "v01.0.0",
            "v1.0.0 ",
            "release-1.0.0",
        ];
        for tag in rejected {
            assert!(version_from_tag(tag).is_err(), "{tag}");
        }
    }

    #[test]
    fn the_tag_has_to_match_the_package_version() {
        assert!(check_versions("v1.0.0", "1.0.0").is_ok());
        // 忘了改版本號就打 tag：訊息要同時寫出兩邊的數字。
        let problem = check_versions("v1.0.1", "1.0.0").unwrap_err();
        assert!(problem.contains("v1.0.1") && problem.contains("1.0.0"), "{problem}");
        // 版本號對了，但 tag 的寫法不對，一樣不接受。
        assert!(check_versions("1.0.0", "1.0.0").is_err());
    }

    #[test]
    fn the_version_comes_from_the_app_package() {
        let metadata = serde_json::json!({
            "packages": [
                { "name": "xtask", "version": "9.9.9" },
                { "name": "forgotshift-app", "version": "1.2.3" }
            ]
        });
        assert_eq!(app_version(&metadata), Some("1.2.3"));
        assert_eq!(app_version(&serde_json::json!({ "packages": [] })), None);
        assert_eq!(app_version(&serde_json::json!({})), None);
    }

    #[test]
    fn this_workspace_accepts_a_tag_for_its_own_version_only() {
        // 所有套件共用同一個版本號，所以這個工具自己的版本就是主程式的版本。
        let root = crate::workspace_root();
        assert_eq!(check(&root, concat!("v", env!("CARGO_PKG_VERSION"))), Ok(()));
        assert!(check(&root, "v0.0.0").is_err());
    }
}
