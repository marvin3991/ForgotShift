//! 設定檔與不提示清單共用的存檔方式：
//! 寫入時先寫暫存檔再替換；檔案損毀時改名保留，回到預設值並照常啟動。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;

/// UTF-8 的位元組順序記號。
const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// 設定類檔案的大小上限，超過就當成損毀。
///
/// 本程式自訂的保護值：正常的設定檔不到 10 KiB，不提示清單有筆數上限，都遠小於 1 MiB。
pub const MAX_STORE_BYTES: u64 = 1024 * 1024;

/// 讀取存檔的結果。
#[derive(Debug)]
pub enum Stored {
    /// 檔案不存在：第一次執行，或被使用者刪掉。
    Missing,
    /// 讀到內容。
    Bytes(Vec<u8>),
    /// 檔案打不開或讀到一半失敗。
    Unreadable(io::Error),
    /// 超過 [`MAX_STORE_BYTES`]。
    TooLarge,
}

/// 這次執行期間讀不到的檔案。
///
/// 讀不到不代表內容不見了：檔案可能只是暫時被別的程式獨占（防毒、備份）。程式這時用預設值照常啟動，
/// 之後存檔如果直接替換，就會把完好的原檔蓋掉。所以 [`write_atomically`] 遇到這裡面的路徑時，
/// 先把原檔改名保留，移不開就不存。
static UNREAD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn mark_unread(path: &Path, unread: bool) {
    let mut list = UNREAD.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|marked| marked != path);
    if unread {
        list.push(path.to_path_buf());
    }
}

fn is_unread(path: &Path) -> bool {
    UNREAD.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|marked| marked == path)
}

/// 讀取整個檔案。不會 panic。
pub fn read(path: &Path) -> Stored {
    let stored = read_file(path);
    mark_unread(path, matches!(stored, Stored::Unreadable(_)));
    stored
}

fn read_file(path: &Path) -> Stored {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Stored::Missing,
        Err(error) => return Stored::Unreadable(error),
    };
    let mut bytes = Vec::new();
    // 多讀一個位元組，才分得出「剛好等於上限」和「超過上限」。
    match file.take(MAX_STORE_BYTES + 1).read_to_end(&mut bytes) {
        Ok(_) if bytes.len() as u64 > MAX_STORE_BYTES => Stored::TooLarge,
        Ok(_) => Stored::Bytes(bytes),
        Err(error) => Stored::Unreadable(error),
    }
}

/// 把 JSON 內容讀成 `T`。最外層必須是物件，否則當成損毀。
///
/// 另外檢查最外層，是因為 serde 也接受用陣列依欄位順序表示的結構，
/// 一個只有 `[]` 的檔案會被當成「全部用預設值」，而它其實不是本程式寫出來的檔案。
pub fn parse_object<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    // 有些編輯工具存 UTF-8 時會在開頭加上位元組順序記號，JSON 的解析不接受它。手改過的檔案不能因此被當成損毀。
    let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}

/// 暫存檔的路徑：和正式檔案同一個資料夾，替換時才不會跨磁碟。
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// 先寫暫存檔再替換正式檔案。資料夾不存在時會建立。
///
/// 寫到一半失敗時正式檔案不受影響，留下的暫存檔會在下次存檔時被覆蓋。
///
/// 這次執行期間讀不到的檔案不會被直接蓋掉：先改名保留（見 [`set_aside`]），移不開就回傳錯誤、什麼都不寫。
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // 這次執行期間讀不到的原檔：先確認查得出它在不在。連這個都查不出來（例如位置暫時連不上）就不寫。
    let unread = is_unread(path);
    let original_exists = if unread {
        match fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        }
    } else {
        false
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = temp_path(path);
    {
        let mut file = File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    // 新的內容已經完整寫在暫存檔裡了，這時才移開讀不到的原檔：前面任何一步失敗，原檔都還在原處。
    let kept = if original_exists {
        let Some(kept) = set_aside(path) else {
            let _ = fs::remove_file(&temp);
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the existing file could not be read and could not be set aside, so it is not overwritten",
            ));
        };
        Some(kept)
    } else {
        None
    };
    if let Err(error) = fs::rename(&temp, path) {
        // 換不上去：把原檔放回原處，不能讓正式的檔名空著。放不回去時它仍然留在保留的檔名底下。
        if let Some(kept) = kept {
            let _ = fs::rename(kept, path);
        }
        return Err(error);
    }
    if unread {
        // 新的內容確實寫進去之後才解除：寫入失敗的話，下一次存檔仍然要先保留原檔。
        mark_unread(path, false);
    }
    Ok(())
}

/// 改名保留的檔案，檔名在原檔名後面接上這一段和 Unix 秒數。
const KEPT_MARK: &str = ".corrupt-";

/// [`set_aside`] 替 `path` 保留下來的所有檔案。資料夾不存在時是空的。
pub fn kept_copies(path: &Path) -> io::Result<Vec<PathBuf>> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else {
        return Ok(Vec::new());
    };
    let prefix = format!("{name}{KEPT_MARK}");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut kept = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|file| file.starts_with(&prefix)) {
            kept.push(entry.path());
        }
    }
    Ok(kept)
}

/// 把損毀或讀不到的檔案改名保留，回傳新的路徑。改名失敗時回傳 `None`，檔案留在原處；
/// 之後存檔時 [`write_atomically`] 會再試一次，仍然移不開就不存，不會把它蓋掉。
///
/// 新檔名是 `<原檔名>.corrupt-<Unix 秒數>`，同一秒內再發生一次時會蓋掉前一份。
pub fn set_aside(path: &Path) -> Option<PathBuf> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
    let mut name = path.file_name()?.to_os_string();
    name.push(format!("{KEPT_MARK}{seconds}"));
    let kept = path.with_file_name(name);
    if fs::rename(path, &kept).is_err() {
        // 現在移不開（例如別的程式正開著它）。記下來，之後存檔時再試一次，不能直接把它蓋掉。
        mark_unread(path, true);
        return None;
    }
    Some(kept)
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// 測試用的暫存資料夾，離開時刪除。
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> TempDir {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!("forgotshift-app-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TempDir;
    use super::*;

    /// 啟動時檔案剛好被別的程式獨占（防毒、備份），讀不到。之後存檔不能把它蓋掉：讀不到不代表內容不見了。
    #[cfg(windows)]
    #[test]
    fn a_file_that_could_not_be_read_is_set_aside_instead_of_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;

        const PRECIOUS: &[u8] = br#"{"precious":true}"#;
        let dir = TempDir::new();
        let path = dir.write("settings.json", PRECIOUS);
        // 不分享任何存取：別人讀不到，也不能改名或刪除。
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(matches!(read(&path), Stored::Unreadable(_)));

        // 還鎖著：存不進去，原檔不動。
        assert!(write_atomically(&path, b"{}").is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), PRECIOUS);

        // 放開之後：原檔改名保留，新的內容才寫進去。
        write_atomically(&path, b"{}").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        let kept = kept_copies(&path).unwrap();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(fs::read(&kept[0]).unwrap(), PRECIOUS);

        // 之後照常存檔，不再多留一份。
        write_atomically(&path, br#"{"again":1}"#).unwrap();
        assert_eq!(kept_copies(&path).unwrap().len(), 1);
    }

    /// 內容損毀、當下又改不了名（別的程式正開著它）的檔案，之後存檔也不能直接蓋掉。
    #[cfg(windows)]
    #[test]
    fn a_damaged_file_that_could_not_be_renamed_is_not_overwritten_later() {
        use std::os::windows::fs::OpenOptionsExt;

        /// 只分享讀取：別人讀得到，但不能改名或刪除。數值是 Windows 的 `FILE_SHARE_READ`。
        const SHARE_READ_ONLY: u32 = 1;
        const HAND_EDITED: &[u8] = b"{ \"oops\": , }";
        let dir = TempDir::new();
        let path = dir.write("settings.json", HAND_EDITED);
        let holder = fs::OpenOptions::new().read(true).share_mode(SHARE_READ_ONLY).open(&path).unwrap();
        assert!(matches!(read(&path), Stored::Bytes(_)));
        assert_eq!(set_aside(&path), None, "it cannot be renamed while the other program holds it");

        // 還被開著：存不進去，手改的內容不動。
        assert!(write_atomically(&path, b"{}").is_err());
        drop(holder);
        assert_eq!(fs::read(&path).unwrap(), HAND_EDITED);

        // 放開之後：先改名保留，才寫新的內容。
        write_atomically(&path, b"{}").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        let kept = kept_copies(&path).unwrap();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(fs::read(&kept[0]).unwrap(), HAND_EDITED);
    }

    /// 讀不到的檔案後來讀得到了（或被使用者刪掉了），就不用再特別處理。
    #[cfg(windows)]
    #[test]
    fn a_file_that_became_readable_again_is_saved_over_as_usual() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = TempDir::new();
        let path = dir.write("no-hint.json", b"{}");
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(matches!(read(&path), Stored::Unreadable(_)));
        drop(lock);
        assert!(matches!(read(&path), Stored::Bytes(_)));

        write_atomically(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(kept_copies(&path).unwrap().is_empty());
    }

    #[test]
    fn a_byte_order_mark_at_the_start_is_accepted() {
        // Windows PowerShell 5.1 的 `Set-Content -Encoding UTF8` 會在檔案開頭加這三個位元組。手改過的設定檔不能因此被當成損毀。
        #[derive(serde::Deserialize, PartialEq, Debug)]
        struct Sample {
            value: u32,
        }
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"value": 7}"#);
        assert_eq!(parse_object::<Sample>(&bytes), Some(Sample { value: 7 }));
        assert_eq!(parse_object::<Sample>(br#"{"value": 7}"#), Some(Sample { value: 7 }));
    }

    #[test]
    fn a_missing_file_is_reported_as_missing() {
        let dir = TempDir::new();
        assert!(matches!(read(&dir.join("nothing.json")), Stored::Missing));
    }

    #[test]
    fn writing_creates_the_folder_and_leaves_no_temp_file() {
        let dir = TempDir::new();
        let path = dir.path().join("nested").join("settings.json");
        write_atomically(&path, b"first").unwrap();
        write_atomically(&path, b"second").unwrap();
        assert!(matches!(read(&path), Stored::Bytes(bytes) if bytes == b"second"));
        let names: Vec<_> =
            fs::read_dir(path.parent().unwrap()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn a_leftover_temp_file_does_not_block_the_next_save() {
        let dir = TempDir::new();
        let path = dir.join("settings.json");
        dir.write("settings.json.tmp", b"half written");
        write_atomically(&path, b"good").unwrap();
        assert!(matches!(read(&path), Stored::Bytes(bytes) if bytes == b"good"));
    }

    #[test]
    fn a_file_at_the_size_limit_is_read_and_one_byte_more_is_not() {
        let dir = TempDir::new();
        let exact = dir.join("exact");
        File::create(&exact).unwrap().set_len(MAX_STORE_BYTES).unwrap();
        assert!(matches!(read(&exact), Stored::Bytes(bytes) if bytes.len() as u64 == MAX_STORE_BYTES));
        let over = dir.join("over");
        File::create(&over).unwrap().set_len(MAX_STORE_BYTES + 1).unwrap();
        assert!(matches!(read(&over), Stored::TooLarge));
    }

    #[test]
    fn a_folder_in_place_of_the_file_is_unreadable_not_a_panic() {
        let dir = TempDir::new();
        assert!(matches!(read(dir.path()), Stored::Unreadable(_)));
    }

    #[test]
    fn only_a_json_object_is_accepted_at_the_top_level() {
        #[derive(serde::Deserialize, Default, PartialEq, Debug)]
        #[serde(default)]
        struct Sample {
            number: u32,
        }
        assert_eq!(parse_object::<Sample>(b"{}"), Some(Sample { number: 0 }));
        assert_eq!(parse_object::<Sample>(br#"{"number": 7, "other": true}"#), Some(Sample { number: 7 }));
        for bad in [&b"[]"[..], b"[7]", b"7", b"null", b"\"text\"", b"", b"{", br#"{"number": "seven"}"#] {
            assert_eq!(parse_object::<Sample>(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn setting_aside_keeps_the_content_under_a_new_name() {
        let dir = TempDir::new();
        let path = dir.write("settings.json", b"{broken");
        let kept = set_aside(&path).unwrap();
        assert!(!path.exists());
        assert!(kept.file_name().unwrap().to_string_lossy().starts_with("settings.json.corrupt-"));
        assert_eq!(fs::read(kept).unwrap(), b"{broken");
        assert_eq!(set_aside(&path), None, "nothing left to set aside");
    }
}
