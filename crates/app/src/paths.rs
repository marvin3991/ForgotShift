//! 程式用到的資料夾。

use std::path::PathBuf;

use crate::phrases;

/// 本程式在 `%APPDATA%` 與 `%LOCALAPPDATA%` 底下的資料夾名稱。
pub const APP_DIR_NAME: &str = "ForgotShift";

/// 記錄檔的子資料夾名稱（`%LOCALAPPDATA%\ForgotShift\logs\`）。
pub const LOGS_DIR_NAME: &str = "logs";

/// 程式用到的資料夾。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Dirs {
    /// 設定檔與不提示清單。
    pub data: PathBuf,
    /// 記錄檔。
    pub logs: PathBuf,
    /// 微軟注音的造詞檔。只讀不寫。找不到 `APPDATA` 時是 `None`。
    pub msime: Option<PathBuf>,
}

/// 決定各個資料夾的位置。
///
/// - `override_dir`：命令列的 `--data-dir`。有指定時設定和記錄檔都放在裡面，不碰使用者的 `%APPDATA%`。
/// - 沒有 `APPDATA` 環境變數時（正常登入的 Windows 不會發生），改用 `fallback`，通常是系統的暫存資料夾。
pub fn resolve(
    appdata: Option<PathBuf>,
    local_appdata: Option<PathBuf>,
    override_dir: Option<PathBuf>,
    fallback: PathBuf,
) -> Dirs {
    let msime = appdata.as_deref().map(phrases::msime_dir);
    if let Some(dir) = override_dir {
        return Dirs { logs: dir.join(LOGS_DIR_NAME), data: dir, msime };
    }
    let data = appdata.unwrap_or(fallback).join(APP_DIR_NAME);
    let logs = local_appdata.map_or_else(|| data.join(LOGS_DIR_NAME), |dir| dir.join(APP_DIR_NAME).join(LOGS_DIR_NAME));
    Dirs { data, logs, msime }
}

/// 依目前的環境變數決定資料夾。
///
/// `--data-dir` 給相對路徑時，在這裡換成絕對路徑：之後工作目錄變了（選檔對話框可能會改它），
/// 設定檔與不提示清單也不會跟著寫到別的地方。換不了時照原樣使用。
pub fn from_env(override_dir: Option<PathBuf>) -> Dirs {
    let override_dir = override_dir.map(|dir| std::path::absolute(&dir).unwrap_or(dir));
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    resolve(var("APPDATA"), var("LOCALAPPDATA"), override_dir, std::env::temp_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn a_relative_override_is_pinned_to_where_the_program_started() {
        // 之後工作目錄變了（例如選檔對話框會改它），設定檔與不提示清單也不能跟著寫到別的地方。
        let dirs = from_env(Some(path(&["local", "data"])));
        assert!(dirs.data.is_absolute(), "{:?}", dirs.data);
        assert!(dirs.logs.is_absolute(), "{:?}", dirs.logs);
        assert!(dirs.data.ends_with(path(&["local", "data"])));
        assert_eq!(dirs.data, std::env::current_dir().unwrap().join(path(&["local", "data"])));
    }

    #[test]
    fn the_default_layout_follows_the_spec() {
        let dirs = resolve(Some(path(&["roaming"])), Some(path(&["local"])), None, path(&["temp"]));
        assert_eq!(dirs.data, path(&["roaming", "ForgotShift"]));
        assert_eq!(dirs.logs, path(&["local", "ForgotShift", "logs"]));
        assert_eq!(dirs.msime, Some(path(&["roaming", "Microsoft", "IME", "15.0", "IMETC"])));
    }

    #[test]
    fn an_override_keeps_everything_in_one_folder_but_still_finds_the_phrase_files() {
        let dirs =
            resolve(Some(path(&["roaming"])), Some(path(&["local"])), Some(path(&["portable"])), path(&["temp"]));
        assert_eq!(dirs.data, path(&["portable"]));
        assert_eq!(dirs.logs, path(&["portable", "logs"]));
        assert_eq!(dirs.msime, Some(path(&["roaming", "Microsoft", "IME", "15.0", "IMETC"])));
    }

    #[test]
    fn missing_environment_variables_fall_back() {
        let dirs = resolve(None, None, None, path(&["temp"]));
        assert_eq!(dirs.data, path(&["temp", "ForgotShift"]));
        assert_eq!(dirs.logs, path(&["temp", "ForgotShift", "logs"]));
        assert_eq!(dirs.msime, None);

        let no_local = resolve(Some(path(&["roaming"])), None, None, path(&["temp"]));
        assert_eq!(no_local.logs, path(&["roaming", "ForgotShift", "logs"]));
    }
}
