//! 記錄檔。
//!
//! 只記時間、模組名稱和錯誤代碼。**不記按鍵、原文、轉換結果、視窗標題或造詞內容**：
//! [`Logger::record`] 的參數型別讓這些東西沒有地方可以放。
//! 單檔上限 512 KB，保留 3 份。
//!
//! 寫記錄檔失敗不影響程式：磁碟滿了或資料夾不能寫時就不記。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// 單一記錄檔的大小上限（512 KB）。
pub const MAX_FILE_BYTES: u64 = 512 * 1024;

/// 保留幾份記錄檔，包含正在寫的那一份（3 份）。
pub const KEPT_FILES: usize = 3;

const FILE_STEM: &str = "forgotshift";
const FILE_EXTENSION: &str = "log";

/// 記錄來自哪個模組。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Module {
    App,
    Hook,
    Platform,
    Overlay,
    Userdict,
    Settings,
}

impl Module {
    pub fn name(self) -> &'static str {
        match self {
            Module::App => "app",
            Module::Hook => "hook",
            Module::Platform => "platform",
            Module::Overlay => "overlay",
            Module::Userdict => "userdict",
            Module::Settings => "settings",
        }
    }
}

/// 記錄的事件。代碼的意義列在 `docs/log-codes.md`，兩邊要一起改。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    /// 程式啟動。
    Started,
    /// 程式正常結束。
    Stopped,
    /// 已經有另一個 ForgotShift 在執行，這一個直接結束。
    AlreadyRunning,
    /// 提示在使用者沒有動作的情況下被收掉。附原因，見 `core::Withdrawn`。
    HintWithdrawn,
    /// 提示顯示期間輸入法狀態暫時查不到，之後恢復成英文模式，提示沒有被收掉。附持續的毫秒數。
    ModeBlipIgnored,
    /// 以測試模式啟動：其他程式送出的模擬按鍵也列入偵測。
    SimulatedKeysAccepted,
    /// 鍵盤或滑鼠攔截安裝失敗。附 Windows 錯誤代碼。
    HookInstallFailed,
    /// 暫存按鍵超過保險時限，攔截端自行放掉並補送。
    HoldTimedOut,
    /// 查詢游標位置的執行緒開不起來。
    ProbeUnavailable,
    /// 監看視窗切換的登記失敗。
    FocusWatchFailed,
    /// 提示框建立失敗。附 Windows 錯誤代碼。
    OverlayCreateFailed,
    /// 提示框畫不出來。
    OverlayShowFailed,
    /// 轉換時按鍵送不出去。
    ConversionFailed,
    /// 轉換後輸入法沒有切到中文模式。
    ImeSwitchFailed,
    /// 還原時按鍵送不出去。
    UndoFailed,
    /// 設定檔損毀，已改名保留並回到預設值。
    SettingsCorrupt,
    /// 設定檔讀不出來。附作業系統錯誤代碼。
    SettingsUnreadable,
    /// 設定檔存檔失敗。附作業系統錯誤代碼。
    SettingsSaveFailed,
    /// 不提示清單損毀，已改名保留並清空。
    NoHintCorrupt,
    /// 不提示清單讀不出來。附作業系統錯誤代碼。
    NoHintUnreadable,
    /// 不提示清單存檔失敗。附作業系統錯誤代碼。
    NoHintSaveFailed,
    /// 手動造詞檔讀取失敗。附原因代碼，見 `phrases::LoadError::code`。
    ManualPhrasesFailed,
    /// 自動學習詞檔讀取失敗。附原因代碼。
    LearnedPhrasesFailed,
    /// 匯出的造詞文字檔讀取失敗。附原因代碼。
    ExportedPhrasesFailed,
    /// 還原快捷鍵註冊失敗（多半是被其他程式佔用）。附 Windows 錯誤代碼。
    HotkeyRegisterFailed,
    /// 系統匣圖示加不上去。附 Windows 錯誤代碼。
    TrayFailed,
    /// 開機自動啟動的登錄失敗。附 Windows 錯誤代碼。
    AutostartFailed,
    /// 視窗建立失敗。
    WindowFailed,
    /// 背景執行緒開不起來，偵測沒有作用。附作業系統錯誤代碼。
    WorkerFailed,
    /// 程式內部出錯（panic），整個程式隨即結束。附出錯的程式行號。
    InternalError,
}

impl Code {
    /// 寫進記錄檔的代碼。`I` 開頭是一般事件，`E` 開頭是錯誤。
    pub fn text(self) -> &'static str {
        match self {
            Code::Started => "I001",
            Code::Stopped => "I002",
            Code::AlreadyRunning => "I003",
            Code::HintWithdrawn => "I004",
            Code::ModeBlipIgnored => "I005",
            Code::SimulatedKeysAccepted => "I006",
            Code::HookInstallFailed => "E101",
            Code::HoldTimedOut => "E102",
            Code::ProbeUnavailable => "E201",
            Code::FocusWatchFailed => "E202",
            Code::OverlayCreateFailed => "E301",
            Code::OverlayShowFailed => "E302",
            Code::ConversionFailed => "E401",
            Code::ImeSwitchFailed => "E402",
            Code::UndoFailed => "E403",
            Code::SettingsCorrupt => "E501",
            Code::SettingsUnreadable => "E502",
            Code::SettingsSaveFailed => "E503",
            Code::NoHintCorrupt => "E511",
            Code::NoHintUnreadable => "E512",
            Code::NoHintSaveFailed => "E513",
            Code::ManualPhrasesFailed => "E601",
            Code::LearnedPhrasesFailed => "E602",
            Code::ExportedPhrasesFailed => "E603",
            Code::HotkeyRegisterFailed => "E701",
            Code::TrayFailed => "E702",
            Code::AutostartFailed => "E703",
            Code::WindowFailed => "E704",
            Code::WorkerFailed => "E705",
            Code::InternalError => "E901",
        }
    }

    /// 所有代碼，測試與文件核對用。
    pub const ALL: [Code; 30] = [
        Code::Started,
        Code::Stopped,
        Code::AlreadyRunning,
        Code::HintWithdrawn,
        Code::ModeBlipIgnored,
        Code::SimulatedKeysAccepted,
        Code::HookInstallFailed,
        Code::HoldTimedOut,
        Code::ProbeUnavailable,
        Code::FocusWatchFailed,
        Code::OverlayCreateFailed,
        Code::OverlayShowFailed,
        Code::ConversionFailed,
        Code::ImeSwitchFailed,
        Code::UndoFailed,
        Code::SettingsCorrupt,
        Code::SettingsUnreadable,
        Code::SettingsSaveFailed,
        Code::NoHintCorrupt,
        Code::NoHintUnreadable,
        Code::NoHintSaveFailed,
        Code::ManualPhrasesFailed,
        Code::LearnedPhrasesFailed,
        Code::ExportedPhrasesFailed,
        Code::HotkeyRegisterFailed,
        Code::TrayFailed,
        Code::AutostartFailed,
        Code::WindowFailed,
        Code::WorkerFailed,
        Code::InternalError,
    ];
}

/// 把 1970-01-01 起算的天數換成西元年月日。
///
/// 演算法是 Howard Hinnant 的 `civil_from_days`
/// （<https://howardhinnant.github.io/date_algorithms.html#civil_from_days>）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    const DAYS_PER_ERA: i64 = 146_097;
    const DAYS_TO_ERA_START: i64 = 719_468;
    let shifted = days + DAYS_TO_ERA_START;
    let era = shifted.div_euclid(DAYS_PER_ERA);
    let day_of_era = shifted.rem_euclid(DAYS_PER_ERA);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    // 月和日的範圍是 1 到 12、1 到 31，一定放得進 u32。
    (year, month as u32, day as u32)
}

const SECONDS_PER_DAY: u64 = 86_400;

/// 把 Unix 秒數格式化成 UTC 時間，例如 `2026-12-27T10:15:02Z`。
pub fn format_utc(unix_seconds: u64) -> String {
    // u64 的秒數除以一天的秒數之後一定放得進 i64。
    let (year, month, day) = civil_from_days((unix_seconds / SECONDS_PER_DAY) as i64);
    let second_of_day = unix_seconds % SECONDS_PER_DAY;
    let (hour, minute, second) = (second_of_day / 3_600, second_of_day % 3_600 / 60, second_of_day % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// 一行記錄的內容：時間、模組、代碼，以及選填的數字（作業系統錯誤代碼或原因代碼）。
pub fn format_line(unix_seconds: u64, module: Module, code: Code, detail: Option<i64>) -> String {
    let mut line = format!("{} {} {}", format_utc(unix_seconds), module.name(), code.text());
    if let Some(detail) = detail {
        line.push_str(&format!(" {detail}"));
    }
    line.push('\n');
    line
}

/// 第 `index` 份記錄檔的路徑。0 是正在寫的那一份，數字越大越舊。
pub fn file_path(dir: &Path, index: usize) -> PathBuf {
    let name = if index == 0 {
        format!("{FILE_STEM}.{FILE_EXTENSION}")
    } else {
        format!("{FILE_STEM}.{index}.{FILE_EXTENSION}")
    };
    dir.join(name)
}

struct Inner {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
}

impl Inner {
    fn open(&mut self) -> Option<&mut File> {
        if self.file.is_none() {
            fs::create_dir_all(&self.dir).ok()?;
            let file = OpenOptions::new().create(true).append(true).open(file_path(&self.dir, 0)).ok()?;
            self.size = file.metadata().ok()?.len();
            self.file = Some(file);
        }
        self.file.as_mut()
    }

    /// 目前這一份滿了：最舊的刪掉，其餘往後挪一格。
    fn rotate(&mut self) {
        self.file = None;
        let _ = fs::remove_file(file_path(&self.dir, KEPT_FILES - 1));
        for index in (0..KEPT_FILES - 1).rev() {
            let _ = fs::rename(file_path(&self.dir, index), file_path(&self.dir, index + 1));
        }
    }

    fn write(&mut self, line: &str) {
        if self.open().is_none() {
            return;
        }
        if self.size + line.len() as u64 > MAX_FILE_BYTES {
            self.rotate();
            if self.open().is_none() {
                return;
            }
        }
        if let Some(file) = self.file.as_mut()
            && file.write_all(line.as_bytes()).is_ok()
        {
            self.size += line.len() as u64;
        }
    }
}

/// 寫記錄檔的入口。可以在任何執行緒上使用。
pub struct Logger {
    inner: Mutex<Inner>,
}

impl Logger {
    /// 記錄檔放在 `dir`。這裡不建立任何檔案，第一次記錄時才開檔。
    pub fn new(dir: PathBuf) -> Logger {
        Logger { inner: Mutex::new(Inner { dir, file: None, size: 0 }) }
    }

    /// 記一筆。`detail` 只能是數字，例如作業系統的錯誤代碼。
    pub fn record(&self, module: Module, code: Code, detail: Option<i64>) {
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
        self.record_at(seconds, module, code, detail);
    }

    fn record_at(&self, unix_seconds: u64, module: Module, code: Code, detail: Option<i64>) {
        let line = format_line(unix_seconds, module, code, detail);
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).write(&line);
    }

    /// 記錄檔所在的資料夾。
    pub fn dir(&self) -> PathBuf {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).dir.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;
    use std::collections::HashSet;

    #[test]
    fn dates_are_converted_correctly() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(86_399), "1970-01-01T23:59:59Z");
        // 2000-02-29 是閏日；951_782_400 = 11_016 天 × 86,400 秒。
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(951_782_400 + 86_400), "2000-03-01T00:00:00Z");
        // 2026-12-27T10:15:02Z = 1_798_366_502（20_814 天又 36,902 秒）。
        assert_eq!(format_utc(1_798_366_502), "2026-12-27T10:15:02Z");
        // 2100 不是閏年：2100-02-28 的隔天是 3 月 1 日。4_107_456_000 = 47_540 天。
        assert_eq!(format_utc(4_107_456_000), "2100-02-28T00:00:00Z");
        assert_eq!(format_utc(4_107_456_000 + 86_400), "2100-03-01T00:00:00Z");
    }

    #[test]
    fn a_line_has_time_module_code_and_an_optional_number() {
        assert_eq!(
            format_line(0, Module::Hook, Code::HookInstallFailed, Some(5)),
            "1970-01-01T00:00:00Z hook E101 5\n"
        );
        assert_eq!(format_line(0, Module::App, Code::Started, None), "1970-01-01T00:00:00Z app I001\n");
        assert_eq!(
            format_line(0, Module::Settings, Code::SettingsSaveFailed, Some(-1)),
            "1970-01-01T00:00:00Z settings E503 -1\n"
        );
    }

    #[test]
    fn every_code_is_listed_once_with_its_own_text() {
        let texts: HashSet<&str> = Code::ALL.iter().map(|code| code.text()).collect();
        assert_eq!(texts.len(), Code::ALL.len());
        for text in texts {
            assert_eq!(text.len(), 4);
            assert!(text.starts_with(['I', 'E']) && text[1..].chars().all(|c| c.is_ascii_digit()), "{text}");
        }
    }

    #[test]
    fn every_code_is_explained_in_the_documentation() {
        let document = include_str!("../../../docs/log-codes.md");
        for code in Code::ALL {
            let row = format!("| `{}` |", code.text());
            assert_eq!(document.matches(&row).count(), 1, "docs/log-codes.md 要剛好有一列 {}", code.text());
        }
        // 文件裡不能有程式沒有的代碼。
        let listed = document.lines().filter(|line| line.starts_with("| `I") || line.starts_with("| `E")).count();
        assert_eq!(listed, Code::ALL.len());
        for module in [Module::App, Module::Hook, Module::Platform, Module::Overlay, Module::Userdict, Module::Settings]
        {
            assert!(document.contains(&format!("`{}`", module.name())), "{}", module.name());
        }
    }

    #[test]
    fn records_are_appended_to_one_file() {
        let dir = TempDir::new();
        let logs = dir.path().join("logs");
        let logger = Logger::new(logs.clone());
        assert!(!logs.exists(), "nothing is created before the first record");
        logger.record_at(0, Module::App, Code::Started, None);
        logger.record_at(1, Module::Hook, Code::HookInstallFailed, Some(1_404));
        drop(logger);
        // 重新開啟後接著寫，不會蓋掉舊的。
        Logger::new(logs.clone()).record_at(2, Module::App, Code::Stopped, None);
        assert_eq!(
            fs::read_to_string(file_path(&logs, 0)).unwrap(),
            "1970-01-01T00:00:00Z app I001\n1970-01-01T00:00:01Z hook E101 1404\n1970-01-01T00:00:02Z app I002\n"
        );
    }

    #[test]
    fn files_rotate_at_the_size_limit_and_only_three_are_kept() {
        let dir = TempDir::new();
        let logger = Logger::new(dir.path().to_path_buf());
        let line_len = format_line(0, Module::App, Code::Started, None).len() as u64;
        let lines_per_file = MAX_FILE_BYTES / line_len;
        // 寫滿 4 份再多一行：最舊的一份應該被刪掉。
        for _ in 0..lines_per_file * 4 + 1 {
            logger.record_at(0, Module::App, Code::Started, None);
        }
        drop(logger);
        let mut names: Vec<String> =
            fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["forgotshift.1.log", "forgotshift.2.log", "forgotshift.log"]);
        for index in 0..KEPT_FILES {
            let size = fs::metadata(file_path(dir.path(), index)).unwrap().len();
            assert!(size <= MAX_FILE_BYTES, "file {index} is {size} bytes");
            assert_eq!(size % line_len, 0, "no line is split across files");
        }
        assert_eq!(fs::metadata(file_path(dir.path(), 0)).unwrap().len(), line_len);
        assert_eq!(fs::metadata(file_path(dir.path(), 1)).unwrap().len(), lines_per_file * line_len);
    }

    #[test]
    fn an_unwritable_folder_is_ignored() {
        let dir = TempDir::new();
        // 用一個檔案佔住資料夾的位置，資料夾就建不起來。
        let blocked = dir.write("logs", b"not a folder");
        let logger = Logger::new(blocked);
        logger.record(Module::App, Code::Started, None);
        logger.record(Module::App, Code::Stopped, None);
    }
}
