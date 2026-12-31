//! 設定檔 `%APPDATA%\ForgotShift\settings.json`。
//!
//! 「開機自動啟動」不存在這裡：它的真實狀態是登錄檔裡的啟動項目，存兩份會不一致。

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hotkey;
use crate::store::{self, Stored};

/// 設定檔的檔名。
pub const FILE_NAME: &str = "settings.json";

/// 設定檔格式的版本。欄位的意義改變時才需要加一。
pub const FORMAT_VERSION: u32 = 1;

/// 預設會擋 Enter 的程式。
pub const DEFAULT_BLOCK_ENTER_APPS: [&str; 3] = ["LINE.exe", "chrome.exe", "msedge.exe"];

/// 程式清單最多幾筆。
///
/// 本程式自訂的保護值，避免手改的設定檔讓每次切換視窗都要比對過長的清單。
pub const MAX_APPS_PER_LIST: usize = 200;

/// 檔名裡不能出現的字元，取自 Microsoft 的命名規則
/// （<https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file>）。
const INVALID_NAME_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// 使用者的設定。欄位缺少時用預設值，多出來的欄位略過，新舊版本可以互相讀。
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    /// 使用者已經在第一次執行的畫面按過確認。
    pub first_run_done: bool,
    /// 擋 Enter 的程式（執行檔名稱）。
    pub block_enter_apps: Vec<String>,
    /// 完全停用的程式（執行檔名稱）。
    pub disabled_apps: Vec<String>,
    /// 使用微軟注音的手動造詞。第一次執行確認後才會是 `true`。
    pub use_manual_phrases: bool,
    /// 使用微軟注音自動學習的詞。
    pub use_learned_phrases: bool,
    /// 使用者選的造詞匯出檔。
    pub exported_phrases_path: Option<PathBuf>,
    /// 還原快捷鍵，例如 `Ctrl+Alt+U`。
    pub undo_hotkey: String,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: FORMAT_VERSION,
            first_run_done: false,
            block_enter_apps: DEFAULT_BLOCK_ENTER_APPS.map(String::from).to_vec(),
            disabled_apps: Vec::new(),
            use_manual_phrases: false,
            use_learned_phrases: false,
            exported_phrases_path: None,
            undo_hotkey: hotkey::default_text(),
        }
    }
}

/// 設定檔沒有照常讀進來的原因。不論哪一種，程式都用預設值照常啟動。
#[derive(Debug)]
pub enum Problem {
    /// 內容不是合法的設定。已經改名保留在 `kept`；改名失敗時是 `None`。
    Corrupt { kept: Option<PathBuf> },
    /// 檔案打不開，例如沒有權限或被鎖住。檔案留在原處；之後存檔時會先把它改名保留，
    /// 移不開就不存（見 [`store::write_atomically`]），不會直接蓋掉。
    Unreadable(io::Error),
}

/// [`load`] 的結果。
#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    pub problem: Option<Problem>,
}

/// 把使用者輸入的程式名稱整理成執行檔名稱。不能用的回傳 `None`。
///
/// 可以貼上完整路徑（只取檔名）、帶引號、不寫副檔名（補上 `.exe`）。
/// 名稱裡有句點時分不出有沒有寫副檔名（`WhatsApp.Root` 沒有，`game.bin` 有），所以照原樣保留，
/// 由 [`contains_app`] 在比對時兩種都試。
pub fn normalize_app_name(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_matches('"').trim();
    let name = trimmed.rsplit(['\\', '/']).next()?.trim();
    // Windows 會去掉檔名結尾的句點和空白，這樣的名稱不會出現在執行中的程式上。
    if name.is_empty() || name.ends_with('.') || name.contains(INVALID_NAME_CHARS) || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(if name.contains('.') { name.to_owned() } else { format!("{name}.exe") })
}

/// 清單裡有沒有這個執行檔。Windows 的檔名不分大小寫。
///
/// 清單裡的名稱補上 `.exe` 之後相同也算：檔案總管預設不顯示副檔名，
/// 使用者照著輸入 `WhatsApp.Root` 時，執行檔其實是 `WhatsApp.Root.exe`。
pub fn contains_app(list: &[String], exe_name: &str) -> bool {
    let wanted = exe_name.to_lowercase();
    let without_exe = wanted.strip_suffix(".exe");
    list.iter().any(|name| {
        let name = name.to_lowercase();
        name == wanted || without_exe == Some(name.as_str())
    })
}

/// 整理一份程式清單：名稱正規化、去掉不能用和重複的、限制筆數。順序不變。
fn clean_apps(list: &[String]) -> Vec<String> {
    let mut cleaned: Vec<String> = Vec::new();
    for name in list.iter().filter_map(|name| normalize_app_name(name)) {
        if cleaned.len() < MAX_APPS_PER_LIST && !contains_app(&cleaned, &name) {
            cleaned.push(name);
        }
    }
    cleaned
}

impl Settings {
    /// 把手改過或舊版留下的內容整理成程式可以直接用的樣子。
    pub fn normalized(mut self) -> Settings {
        self.version = FORMAT_VERSION;
        self.block_enter_apps = clean_apps(&self.block_enter_apps);
        self.disabled_apps = clean_apps(&self.disabled_apps);
        // 快捷鍵寫錯時回到預設值，並統一寫法。
        self.undo_hotkey = hotkey::parse(&self.undo_hotkey)
            .and_then(|parsed| hotkey::format(&parsed))
            .unwrap_or_else(hotkey::default_text);
        self.exported_phrases_path = self.exported_phrases_path.filter(|path| !path.as_os_str().is_empty());
        self
    }

    /// 把一個程式加進清單。名稱不能用、已經在清單裡或清單已滿時回傳 `false`。
    pub fn add_app(list: &mut Vec<String>, input: &str) -> bool {
        match normalize_app_name(input) {
            Some(name) if list.len() < MAX_APPS_PER_LIST && !contains_app(list, &name) => {
                list.push(name);
                true
            }
            _ => false,
        }
    }
}

/// 讀取設定。任何情況都會回傳可用的設定（檔案損毀時回到預設值並照常啟動）。
pub fn load(path: &Path) -> Loaded {
    let bytes = match store::read(path) {
        Stored::Missing => return Loaded { settings: Settings::default(), problem: None },
        Stored::Unreadable(error) => {
            return Loaded { settings: Settings::default(), problem: Some(Problem::Unreadable(error)) };
        }
        Stored::TooLarge => Vec::new(),
        Stored::Bytes(bytes) => bytes,
    };
    match store::parse_object::<Settings>(&bytes) {
        Some(settings) => Loaded { settings: settings.normalized(), problem: None },
        None => {
            let kept = store::set_aside(path);
            Loaded { settings: Settings::default(), problem: Some(Problem::Corrupt { kept }) }
        }
    }
}

/// 存檔：先寫暫存檔再替換。
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
    bytes.push(b'\n');
    store::write_atomically(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    #[test]
    fn defaults_match_the_spec_table() {
        let settings = Settings::default();
        assert_eq!(settings.block_enter_apps, ["LINE.exe", "chrome.exe", "msedge.exe"]);
        assert!(settings.disabled_apps.is_empty());
        assert!(!settings.use_manual_phrases && !settings.use_learned_phrases, "phrases need the first-run consent");
        assert!(!settings.first_run_done);
        assert_eq!(settings.undo_hotkey, "Ctrl+Alt+U");
        assert_eq!(settings.exported_phrases_path, None);
        assert_eq!(settings.clone().normalized(), settings, "defaults are already in normal form");
    }

    #[test]
    fn a_missing_file_gives_defaults_without_a_problem() {
        let dir = TempDir::new();
        let loaded = load(&dir.join(FILE_NAME));
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.problem.is_none());
    }

    #[test]
    fn saved_settings_come_back_the_same() {
        let dir = TempDir::new();
        let path = dir.join(FILE_NAME);
        let settings = Settings {
            first_run_done: true,
            block_enter_apps: vec!["LINE.exe".into(), "Teams.exe".into()],
            disabled_apps: vec!["KeePass.exe".into()],
            use_manual_phrases: true,
            use_learned_phrases: false,
            exported_phrases_path: Some(PathBuf::from(r"D:\文件\造詞.txt")),
            undo_hotkey: "Ctrl+Shift+F9".into(),
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        let loaded = load(&path);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings, settings);
    }

    #[test]
    fn a_broken_file_is_set_aside_and_defaults_are_used() {
        let dir = TempDir::new();
        for broken in
            [&b"{ \"version\": 1, "[..], b"", b"[]", b"\"text\"", b"{\"block_enter_apps\": 5}", b"\xff\xfe\x00"]
        {
            let path = dir.write(FILE_NAME, broken);
            let loaded = load(&path);
            assert_eq!(loaded.settings, Settings::default(), "{broken:?}");
            let Some(Problem::Corrupt { kept: Some(kept) }) = loaded.problem else {
                panic!("expected the file to be set aside: {broken:?}");
            };
            assert!(!path.exists(), "the broken file must not stay in place");
            assert_eq!(std::fs::read(&kept).unwrap(), broken);
            std::fs::remove_file(kept).unwrap();
        }
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let dir = TempDir::new();
        let path = dir.write(FILE_NAME, br#"{"first_run_done": true, "added_in_a_later_version": [1, 2]}"#);
        let loaded = load(&path);
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings, Settings { first_run_done: true, ..Settings::default() });
    }

    #[test]
    fn hand_edited_values_are_cleaned_up() {
        let dir = TempDir::new();
        let json = r#"{
            "version": 99,
            "block_enter_apps": ["  line.EXE ", "LINE.exe", "", "C:\\Program Files\\Chat\\chat.exe", "notepad", "a|b.exe"],
            "disabled_apps": ["\"game.exe\""],
            "undo_hotkey": "alt+ctrl+z",
            "exported_phrases_path": ""
        }"#;
        let loaded = load(&dir.write(FILE_NAME, json.as_bytes()));
        assert!(loaded.problem.is_none());
        assert_eq!(loaded.settings.version, FORMAT_VERSION);
        assert_eq!(loaded.settings.block_enter_apps, ["line.EXE", "chat.exe", "notepad.exe"]);
        assert_eq!(loaded.settings.disabled_apps, ["game.exe"]);
        assert_eq!(loaded.settings.undo_hotkey, "Ctrl+Alt+Z");
        assert_eq!(loaded.settings.exported_phrases_path, None);
    }

    #[test]
    fn an_unusable_hotkey_falls_back_to_the_default() {
        for text in ["", "U", "Shift+U", "Win+U", "Ctrl+Enter"] {
            let settings = Settings { undo_hotkey: text.into(), ..Settings::default() }.normalized();
            assert_eq!(settings.undo_hotkey, "Ctrl+Alt+U", "{text:?}");
        }
    }

    #[test]
    fn app_names_are_normalized() {
        assert_eq!(normalize_app_name("LINE.exe").as_deref(), Some("LINE.exe"));
        assert_eq!(normalize_app_name("  notepad  ").as_deref(), Some("notepad.exe"));
        assert_eq!(normalize_app_name(r#""C:\Tools\My App\app.exe""#).as_deref(), Some("app.exe"));
        assert_eq!(normalize_app_name("C:/Tools/app.exe").as_deref(), Some("app.exe"));
        assert_eq!(normalize_app_name("記事本.exe").as_deref(), Some("記事本.exe"));
        // 名稱裡有句點時分不出有沒有副檔名（`WhatsApp.Root` 沒有、`game.bin` 有），所以照原樣保留，
        // 比對時兩種都試（見 `contains_app`）。
        assert_eq!(normalize_app_name("WhatsApp.Root").as_deref(), Some("WhatsApp.Root"));
        assert_eq!(normalize_app_name("game.bin").as_deref(), Some("game.bin"));
        for bad in ["", "   ", "\"\"", r"C:\Tools\", "a*b.exe", "what?.exe", "name.", "tab\tname.exe"] {
            assert_eq!(normalize_app_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn matching_an_app_ignores_case() {
        let list = vec!["LINE.exe".to_owned(), "記事本.EXE".to_owned()];
        assert!(contains_app(&list, "line.exe"));
        assert!(contains_app(&list, "LINE.EXE"));
        assert!(contains_app(&list, "記事本.exe"));
        assert!(!contains_app(&list, "LINE"));
        assert!(!contains_app(&[], "line.exe"));

        // 檔案總管預設不顯示副檔名，使用者照著看到的名稱輸入。名稱中間有句點時沒有補 `.exe`，比對時補上再試一次。
        let dotted = vec!["WhatsApp.Root".to_owned(), "game.bin".to_owned()];
        assert!(contains_app(&dotted, "whatsapp.root.exe"));
        assert!(contains_app(&dotted, "game.bin"), "a program whose file really ends in something else still matches");
        assert!(contains_app(&dotted, "WhatsApp.Root"));
        assert!(!contains_app(&dotted, "Root.exe"));
    }

    #[test]
    fn adding_an_app_rejects_repeats_bad_names_and_overflow() {
        let mut list = vec!["LINE.exe".to_owned()];
        assert!(Settings::add_app(&mut list, "Teams"));
        assert!(!Settings::add_app(&mut list, "teams.EXE"), "already there");
        assert!(!Settings::add_app(&mut list, "  "));
        assert_eq!(list, ["LINE.exe", "Teams.exe"]);

        let mut full: Vec<String> = (0..MAX_APPS_PER_LIST).map(|i| format!("app{i}.exe")).collect();
        assert!(!Settings::add_app(&mut full, "one-more.exe"));
        assert_eq!(full.len(), MAX_APPS_PER_LIST);
        let over: Vec<String> = (0..MAX_APPS_PER_LIST + 5).map(|i| format!("app{i}.exe")).collect();
        assert_eq!(clean_apps(&over).len(), MAX_APPS_PER_LIST);
    }

    #[test]
    fn an_oversized_file_counts_as_corrupt() {
        let dir = TempDir::new();
        let path = dir.join(FILE_NAME);
        std::fs::File::create(&path).unwrap().set_len(store::MAX_STORE_BYTES + 1).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.settings, Settings::default());
        assert!(matches!(loaded.problem, Some(Problem::Corrupt { kept: Some(_) })));
    }
}
