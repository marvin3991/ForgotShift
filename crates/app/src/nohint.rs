//! 不提示清單。
//!
//! 使用者按了還原的那段原文會記在這裡，之後同樣的按鍵不再提示。
//! **這是本程式唯一會寫進磁碟的輸入內容**，設定頁可以查看、刪除、全部清空。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::store::{self, Stored};

/// 清單的檔名，和設定檔放在同一個資料夾。
pub const FILE_NAME: &str = "no-hint.json";

/// 清單格式的版本。
pub const FORMAT_VERSION: u32 = 1;

/// 最多記幾筆，超過時丟掉最舊的。
///
/// 實作時訂的。每按一次還原才會多一筆，1,000 筆遠超過正常使用會累積的量，
/// 上限只是避免清單無限制變大。
pub const MAX_ENTRIES: usize = 1_000;

/// 一筆最長幾個字元，更長的不記。
///
/// 實作時訂的。清單記的是一段被誤判的按鍵，正常不會超過一行訊息的長度；
/// 256 個字元以上的原文不記，避免把大段輸入內容寫進磁碟。
pub const MAX_ENTRY_CHARS: usize = 256;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct FileFormat {
    version: u32,
    entries: Vec<String>,
}

/// 清單沒有照常讀進來的原因。不論哪一種，程式都用空的清單照常啟動。
#[derive(Debug)]
pub enum Problem {
    /// 內容不合格式。已經改名保留在 `kept`；改名失敗時是 `None`。
    Corrupt { kept: Option<PathBuf> },
    /// 檔案打不開。
    Unreadable(io::Error),
}

/// 不提示清單。依加入的先後排列。
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct NoHintList {
    entries: Vec<String>,
    lookup: HashSet<String>,
}

impl NoHintList {
    pub fn new() -> NoHintList {
        NoHintList::default()
    }

    /// 從任意來源的字串建立：去掉不能用和重複的，超過上限時留最新的。
    fn from_entries(entries: Vec<String>) -> NoHintList {
        let mut list = NoHintList::new();
        for entry in entries {
            list.add(&entry);
        }
        list
    }

    /// 這段原文是不是在清單裡。
    pub fn contains(&self, text: &str) -> bool {
        self.lookup.contains(text)
    }

    /// 加入一筆。已經有、是空的或太長時不加，回傳 `false`。清單滿了會丟掉最舊的一筆。
    pub fn add(&mut self, text: &str) -> bool {
        if text.is_empty() || text.chars().count() > MAX_ENTRY_CHARS || self.contains(text) {
            return false;
        }
        if self.entries.len() >= MAX_ENTRIES {
            let oldest = self.entries.remove(0);
            self.lookup.remove(&oldest);
        }
        self.entries.push(text.to_owned());
        self.lookup.insert(text.to_owned());
        true
    }

    /// 刪除指定的幾筆（依 [`NoHintList::entries`] 的位置），回傳實際刪掉幾筆。超出範圍的位置略過。
    pub fn remove_at(&mut self, indices: &[usize]) -> usize {
        let doomed: HashSet<usize> = indices.iter().copied().filter(|&index| index < self.entries.len()).collect();
        let mut position = 0;
        self.entries.retain(|entry| {
            let keep = !doomed.contains(&position);
            position += 1;
            if !keep {
                self.lookup.remove(entry);
            }
            keep
        });
        doomed.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.lookup.clear();
    }

    /// 所有項目，最舊的在前。
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 讀取清單。任何情況都會回傳可用的清單。
pub fn load(path: &Path) -> (NoHintList, Option<Problem>) {
    let bytes = match store::read(path) {
        Stored::Missing => return (NoHintList::new(), None),
        Stored::Unreadable(error) => return (NoHintList::new(), Some(Problem::Unreadable(error))),
        Stored::TooLarge => Vec::new(),
        Stored::Bytes(bytes) => bytes,
    };
    match store::parse_object::<FileFormat>(&bytes) {
        Some(file) => (NoHintList::from_entries(file.entries), None),
        None => (NoHintList::new(), Some(Problem::Corrupt { kept: store::set_aside(path) })),
    }
}

/// 清單損毀或讀不到時改名保留的檔案有幾個。查不出來時當成 0。
pub fn kept_copy_count(path: &Path) -> usize {
    store::kept_copies(path).map_or(0, |copies| copies.len())
}

/// 刪掉清單損毀時改名保留的那些檔案（見 [`store::set_aside`]），回傳刪了幾個。
///
/// 那些檔案裡一樣是使用者打過的內容。不提示清單要能刪除，所以「全部清空」時要一併刪掉。
pub fn remove_kept_copies(path: &Path) -> io::Result<usize> {
    let mut removed = 0;
    let mut first_error = None;
    // 一個刪不掉不能擋住其他的：能刪的都刪，最後回報第一個錯誤。
    for copy in store::kept_copies(path)? {
        match fs::remove_file(&copy) {
            Ok(()) => removed += 1,
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(removed), Err)
}

/// 存檔：先寫暫存檔再替換。
pub fn save(path: &Path, list: &NoHintList) -> io::Result<()> {
    let file = FileFormat { version: FORMAT_VERSION, entries: list.entries.clone() };
    let mut bytes = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    bytes.push(b'\n');
    store::write_atomically(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    fn list(entries: &[&str]) -> NoHintList {
        NoHintList::from_entries(entries.iter().map(|&entry| entry.to_owned()).collect())
    }

    #[test]
    fn added_text_is_found_and_repeats_are_ignored() {
        let mut list = NoHintList::new();
        assert!(list.add("su3cl3"));
        assert!(!list.add("su3cl3"));
        assert!(list.add("ji3"));
        assert!(list.contains("su3cl3") && list.contains("ji3"));
        assert!(!list.contains("su3"), "only an exact match counts");
        assert!(!list.contains("SU3CL3"), "typed text is case sensitive");
        assert_eq!(list.entries(), ["su3cl3", "ji3"]);
    }

    #[test]
    fn empty_and_overlong_text_is_not_recorded() {
        let mut list = NoHintList::new();
        assert!(!list.add(""));
        assert!(list.add(&"a".repeat(MAX_ENTRY_CHARS)));
        assert!(!list.add(&"a".repeat(MAX_ENTRY_CHARS + 1)));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn the_oldest_entry_is_dropped_when_the_list_is_full() {
        let mut list = NoHintList::new();
        for i in 0..MAX_ENTRIES {
            assert!(list.add(&format!("entry{i}")));
        }
        assert!(list.add("newest"));
        assert_eq!(list.len(), MAX_ENTRIES);
        assert!(!list.contains("entry0"));
        assert!(list.contains("entry1") && list.contains("newest"));
        assert_eq!(list.entries().last().map(String::as_str), Some("newest"));
    }

    #[test]
    fn removing_by_position_ignores_bad_positions_and_repeats() {
        let mut list = list(&["a1", "b2", "c3", "d4"]);
        assert_eq!(list.remove_at(&[1, 3, 3, 99]), 2);
        assert_eq!(list.entries(), ["a1", "c3"]);
        assert!(!list.contains("b2") && !list.contains("d4"));
        assert_eq!(list.remove_at(&[]), 0);
        assert!(list.add("b2"), "a removed entry can be added again");
    }

    #[test]
    fn copies_kept_from_a_damaged_list_can_be_deleted() {
        // 清單損毀時會改名保留，裡面一樣是打過的內容。「全部清空」要連它們一起刪掉。
        let dir = TempDir::new();
        let path = dir.write("no-hint.json", b"{}");
        let kept_a = dir.write("no-hint.json.corrupt-1767000000", b"su3cl3");
        let kept_b = dir.write("no-hint.json.corrupt-1767000001", b"ji3");
        let settings_copy = dir.write("settings.json.corrupt-1767000000", b"{}");
        let lookalike = dir.write("no-hint.json.backup", b"mine");

        assert_eq!(remove_kept_copies(&path).unwrap(), 2);
        assert!(!kept_a.exists() && !kept_b.exists());
        assert!(path.exists(), "the list itself is not touched");
        assert!(settings_copy.exists() && lookalike.exists(), "only this list's own kept copies are deleted");
        assert_eq!(remove_kept_copies(&path).unwrap(), 0);
    }

    #[test]
    fn one_copy_that_cannot_be_deleted_does_not_keep_the_others() {
        let dir = TempDir::new();
        let path = dir.write("no-hint.json", b"{}");
        // 同名開頭的資料夾刪不掉（它不是檔案）。其餘的保留檔仍然要刪。
        std::fs::create_dir(dir.join("no-hint.json.corrupt-1767000000")).unwrap();
        let kept = dir.write("no-hint.json.corrupt-1767000001", b"su3cl3");
        assert!(remove_kept_copies(&path).is_err(), "the failure is still reported");
        assert!(!kept.exists());
    }

    #[test]
    fn clearing_empties_everything() {
        let mut list = list(&["a1", "b2"]);
        list.clear();
        assert!(list.is_empty());
        assert!(!list.contains("a1"));
    }

    #[test]
    fn a_saved_list_comes_back_in_the_same_order() {
        let dir = TempDir::new();
        let path = dir.join(FILE_NAME);
        let original = list(&["su3cl3", "ji3", "空白 也可以", "quote\"and\\slash"]);
        save(&path, &original).unwrap();
        let (loaded, problem) = load(&path);
        assert!(problem.is_none());
        assert_eq!(loaded, original);
    }

    #[test]
    fn a_missing_file_is_an_empty_list() {
        let dir = TempDir::new();
        let (loaded, problem) = load(&dir.join(FILE_NAME));
        assert!(loaded.is_empty() && problem.is_none());
    }

    #[test]
    fn a_broken_file_is_set_aside_and_the_list_starts_empty() {
        let dir = TempDir::new();
        for broken in [&b"{\"entries\": [\"a\","[..], b"", b"{\"entries\": \"abc\"}", b"[1, 2]", b"[]"] {
            let path = dir.write(FILE_NAME, broken);
            let (loaded, problem) = load(&path);
            assert!(loaded.is_empty(), "{broken:?}");
            let Some(Problem::Corrupt { kept: Some(kept) }) = problem else { panic!("{broken:?}") };
            assert!(!path.exists());
            std::fs::remove_file(kept).unwrap();
        }
    }

    #[test]
    fn a_hand_edited_file_is_cleaned_while_loading() {
        let dir = TempDir::new();
        let too_long = "x".repeat(MAX_ENTRY_CHARS + 1);
        let json = format!(r#"{{"version": 7, "entries": ["a1", "", "a1", "{too_long}", "b2"], "extra": true}}"#);
        let (loaded, problem) = load(&dir.write(FILE_NAME, json.as_bytes()));
        assert!(problem.is_none());
        assert_eq!(loaded.entries(), ["a1", "b2"]);
    }
}
