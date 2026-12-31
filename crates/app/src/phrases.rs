//! 從磁碟讀微軟注音的造詞檔，交給 `userdict` 解析，再放進引擎。
//!
//! 只讀不寫，每次啟動重新讀取，不另外保存副本。檔案不存在、被鎖住或格式不符時回報原因，
//! 程式改用內建詞庫繼續執行。**任何情況都不能因為造詞檔而無法啟動**，所以這裡只回傳錯誤，不會 panic。
//!
//! 造詞的內容不會寫進記錄檔：記錄檔只收 [`LoadError::code`] 這個數字。

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use forgotshift_engine::UserPhrases;
use forgotshift_userdict::{
    Applied, FormatError, Import, LEARNED_FILE_NAME, MANUAL_FILE_NAME, SkipCounts, add_learned, add_manual, hftl,
    parse_exported, upt,
};

/// 微軟注音在 `%APPDATA%` 底下存放造詞檔的資料夾。
const MSIME_DIR: [&str; 4] = ["Microsoft", "IME", "15.0", "IMETC"];

/// 單一造詞檔的大小上限，超過就不讀。
///
/// 本程式自訂的保護值，避免選錯檔案時把整個大檔讀進記憶體。
/// 2026-12-27 核對的實際檔案都不到 1 MiB，遠小於這個上限。
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// 第一次執行時列出前幾筆給使用者確認（前 20 筆）。
pub const PREVIEW_COUNT: usize = 20;

/// 微軟注音存放造詞檔的資料夾。`appdata` 是 `%APPDATA%` 的路徑。
pub fn msime_dir(appdata: &Path) -> PathBuf {
    MSIME_DIR.iter().fold(appdata.to_path_buf(), |path, part| path.join(part))
}

/// 造詞檔讀不進來的原因。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LoadError {
    /// 檔案不存在。
    NotFound,
    /// 檔案打不開或讀到一半失敗，例如沒有權限、被其他程式鎖住。
    Unreadable(io::ErrorKind),
    /// 檔案超過 [`MAX_FILE_BYTES`]。
    TooLarge { bytes: u64 },
    /// 內容不合格式。
    Format(FormatError),
}

impl LoadError {
    /// 寫進記錄檔的原因代碼。只分大類，不含檔案內容。
    pub fn code(&self) -> i64 {
        match self {
            LoadError::NotFound => 1,
            LoadError::Unreadable(_) => 2,
            LoadError::TooLarge { .. } => 3,
            LoadError::Format(_) => 4,
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::NotFound => f.write_str("找不到檔案"),
            LoadError::Unreadable(kind) => write!(f, "檔案讀不出來，可能被其他程式鎖住或沒有權限（{kind}）"),
            LoadError::TooLarge { bytes } => {
                write!(f, "檔案有 {bytes} 位元組，超過上限 {MAX_FILE_BYTES} 位元組，不像是造詞檔")
            }
            LoadError::Format(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<FormatError> for LoadError {
    fn from(error: FormatError) -> LoadError {
        LoadError::Format(error)
    }
}

impl From<io::Error> for LoadError {
    fn from(error: io::Error) -> LoadError {
        match error.kind() {
            io::ErrorKind::NotFound => LoadError::NotFound,
            kind => LoadError::Unreadable(kind),
        }
    }
}

/// 把整個檔案讀進記憶體，以唯讀方式開啟。超過大小上限就不讀。
pub fn read_file(path: &Path) -> Result<Vec<u8>, LoadError> {
    let file = File::open(path)?;
    let declared = file.metadata()?.len();
    if declared > MAX_FILE_BYTES {
        return Err(LoadError::TooLarge { bytes: declared });
    }
    // 檔案可能在讀取途中變大，所以另外限制實際讀到的量。
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(LoadError::TooLarge { bytes: bytes.len() as u64 });
    }
    Ok(bytes)
}

/// 造詞的三種來源。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// `TCEUDP.UPT`：手動造詞。
    Manual,
    /// `TCHFTL.DAT`：自動學習的詞。
    Learned,
    /// 造詞工具匯出的文字檔。
    Exported,
}

/// 讀一個來源並解析。`decode_big5` 只在匯出檔是 Big5 時用到。
pub fn read_source(
    source: Source,
    path: &Path,
    decode_big5: &dyn Fn(&[u8]) -> Option<String>,
) -> Result<Import, LoadError> {
    let bytes = read_file(path)?;
    Ok(match source {
        Source::Manual => upt::parse(&bytes)?,
        Source::Learned => hftl::parse(&bytes)?,
        Source::Exported => parse_exported(&bytes, decode_big5)?,
    })
}

/// 一個來源讀取後的數字，給設定頁顯示（顯示略過幾筆和原因）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts {
    /// 檔案裡共有幾筆。
    pub records: usize,
    /// 通過篩選的筆數。
    pub accepted: usize,
    pub skipped: SkipCounts,
    /// 通過篩選、但和先讀的來源重複，所以沒有再加一次的筆數。
    pub already_present: usize,
}

/// 一個來源目前的狀態。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SourceState {
    /// 使用者沒有啟用這個來源，或沒有選匯出檔。沒有讀任何檔案。
    Off,
    /// 找不到存放造詞檔的資料夾（沒有 `APPDATA` 環境變數）。
    NoFolder,
    Loaded(Counts),
    /// 讀取失敗，這個來源一筆都沒有用。
    Failed(LoadError),
}

/// 一個來源的讀取結果。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourceReport {
    /// 讀的是哪個檔案。來源沒有啟用時也會填，讓設定頁可以顯示位置。
    pub path: Option<PathBuf>,
    pub state: SourceState,
}

/// 要讀哪些來源。
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Config {
    /// 微軟注音存放造詞檔的資料夾，見 [`msime_dir`]。
    pub msime_dir: Option<PathBuf>,
    pub use_manual: bool,
    pub use_learned: bool,
    /// 使用者選的匯出檔。有選就會讀，優先度和手動造詞相同。
    pub exported: Option<PathBuf>,
}

impl Config {
    /// 這個來源的檔案位置。
    pub fn path_of(&self, source: Source) -> Option<PathBuf> {
        match source {
            Source::Manual => self.msime_dir.as_ref().map(|dir| dir.join(MANUAL_FILE_NAME)),
            Source::Learned => self.msime_dir.as_ref().map(|dir| dir.join(LEARNED_FILE_NAME)),
            Source::Exported => self.exported.clone(),
        }
    }

    fn enabled(&self, source: Source) -> bool {
        match source {
            Source::Manual => self.use_manual,
            Source::Learned => self.use_learned,
            Source::Exported => self.exported.is_some(),
        }
    }
}

/// 所有來源讀完的結果。
#[derive(Clone, Debug)]
pub struct Loaded {
    /// 放進引擎的造詞。讀取失敗的來源不在裡面。
    pub user: UserPhrases,
    pub manual: SourceReport,
    pub learned: SourceReport,
    pub exported: SourceReport,
}

impl Loaded {
    pub fn report(&self, source: Source) -> &SourceReport {
        match source {
            Source::Manual => &self.manual,
            Source::Learned => &self.learned,
            Source::Exported => &self.exported,
        }
    }
}

fn load_one(
    config: &Config,
    source: Source,
    user: &mut UserPhrases,
    decode_big5: &dyn Fn(&[u8]) -> Option<String>,
) -> SourceReport {
    let path = config.path_of(source);
    let state = match (&path, config.enabled(source)) {
        (_, false) => SourceState::Off,
        (None, true) => SourceState::NoFolder,
        (Some(path), true) => match read_source(source, path, decode_big5) {
            Ok(import) => {
                let Applied { not_added, .. } = match source {
                    Source::Manual | Source::Exported => add_manual(user, &import),
                    Source::Learned => add_learned(user, &import),
                };
                SourceState::Loaded(Counts {
                    records: import.records,
                    accepted: import.phrases.len(),
                    skipped: import.skipped,
                    already_present: not_added,
                })
            }
            Err(error) => SourceState::Failed(error),
        },
    };
    SourceReport { path, state }
}

/// 依設定讀取所有來源。任何來源失敗都不影響其他來源，也不會 panic。
pub fn load(config: &Config, decode_big5: &dyn Fn(&[u8]) -> Option<String>) -> Loaded {
    let mut user = UserPhrases::new();
    // 手動造詞先讀，匯出檔是它的備援，兩者重複的詞只算一次。
    let manual = load_one(config, Source::Manual, &mut user, decode_big5);
    let exported = load_one(config, Source::Exported, &mut user, decode_big5);
    let learned = load_one(config, Source::Learned, &mut user, decode_big5);
    Loaded { user, manual, learned, exported }
}

/// 把數字加上千分位，例如 `1,562`。
pub fn group_digits(number: usize) -> String {
    const GROUP: usize = 3;
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / GROUP);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(GROUP) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// 設定頁上顯示的一行說明。
pub fn describe(state: &SourceState) -> String {
    match state {
        SourceState::Off => "未啟用".to_owned(),
        SourceState::NoFolder => "找不到微軟注音的資料夾，目前只用內建詞庫".to_owned(),
        SourceState::Failed(error) => format!("讀取失敗：{error}。目前不使用這個來源"),
        SourceState::Loaded(counts) => {
            let mut text = format!("收錄 {} 筆", group_digits(counts.accepted));
            if counts.skipped.total() > 0 {
                let reasons: Vec<String> = counts
                    .skipped
                    .iter()
                    .map(|(reason, count)| format!("{} {}", reason.description(), group_digits(count)))
                    .collect();
                text.push_str(&format!("，略過 {} 筆（{}）", group_digits(counts.skipped.total()), reasons.join("、")));
            }
            if counts.already_present > 0 {
                text.push_str(&format!("，其中 {} 筆和其他來源重複", group_digits(counts.already_present)));
            }
            text
        }
    }
}

/// 前 `count` 筆，每筆一行「詞　注音」，給第一次執行的確認畫面用。
pub fn preview_lines(import: &Import, count: usize) -> Vec<String> {
    import
        .phrases
        .iter()
        .take(count)
        .map(|phrase| {
            let reading: Vec<String> = phrase.reading.iter().map(ToString::to_string).collect();
            format!("{}　{}", phrase.text, reading.join(" "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;
    use forgotshift_engine::Syllable;
    use forgotshift_userdict::SkipReason;
    use forgotshift_userdict::fixture::{Record, export_line, hftl_file, upt_file, utf16le_with_bom};

    fn no_big5(_: &[u8]) -> Option<String> {
        None
    }

    fn sample() -> Vec<Record> {
        vec![Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"]), Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])]
    }

    fn reading(parts: &[&str]) -> Vec<Syllable> {
        parts.iter().map(|part| Syllable::parse_zhuyin(part).unwrap()).collect()
    }

    fn loaded(report: &SourceReport) -> Counts {
        match &report.state {
            SourceState::Loaded(counts) => *counts,
            other => panic!("expected a loaded source, got {other:?}"),
        }
    }

    #[test]
    fn builds_the_microsoft_ime_folder_path() {
        let dir = msime_dir(Path::new("appdata"));
        let parts: Vec<_> = dir.iter().map(|part| part.to_string_lossy().into_owned()).collect();
        assert_eq!(parts, ["appdata", "Microsoft", "IME", "15.0", "IMETC"]);
    }

    #[test]
    fn reads_each_kind_of_file() {
        let dir = TempDir::new();
        let manual = dir.write(MANUAL_FILE_NAME, &upt_file(&sample()));
        let learned = dir.write(LEARNED_FILE_NAME, &hftl_file(&sample()));
        let exported = dir.write("匯出.txt", &utf16le_with_bom(&[export_line("懶人包", &["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])]));

        assert_eq!(read_source(Source::Manual, &manual, &no_big5).unwrap().phrases.len(), 2);
        assert_eq!(read_source(Source::Learned, &learned, &no_big5).unwrap().phrases.len(), 2);
        let import = read_source(Source::Exported, &exported, &no_big5).unwrap();
        assert_eq!(import.phrases.len(), 1);
        assert_eq!(import.phrases[0].text, "懶人包");
    }

    #[test]
    fn reports_a_missing_file() {
        let dir = TempDir::new();
        let missing = dir.join(MANUAL_FILE_NAME);
        for source in [Source::Manual, Source::Learned, Source::Exported] {
            assert_eq!(read_source(source, &missing, &no_big5), Err(LoadError::NotFound));
        }
    }

    #[test]
    fn reports_a_path_that_is_not_a_readable_file() {
        // 把資料夾當成檔案來讀：各平台回報的錯誤種類不同，但一定是「讀不出來」，不會 panic。
        let dir = TempDir::new();
        assert!(matches!(read_source(Source::Manual, dir.path(), &no_big5), Err(LoadError::Unreadable(_))));
    }

    #[test]
    fn reports_the_wrong_kind_of_file() {
        let dir = TempDir::new();
        let manual = dir.write(MANUAL_FILE_NAME, &upt_file(&sample()));
        let learned = dir.write(LEARNED_FILE_NAME, &hftl_file(&sample()));
        let empty = dir.write("empty", &[]);

        assert_eq!(read_source(Source::Learned, &manual, &no_big5), Err(LoadError::Format(FormatError::BadMagic)));
        assert_eq!(read_source(Source::Manual, &learned, &no_big5), Err(LoadError::Format(FormatError::BadMagic)));
        assert_eq!(read_source(Source::Manual, &empty, &no_big5), Err(LoadError::Format(FormatError::TooSmall)));
        assert_eq!(read_source(Source::Learned, &empty, &no_big5), Err(LoadError::Format(FormatError::TooSmall)));
        // 空的文字檔是合法的，只是沒有任何詞。
        assert_eq!(read_source(Source::Exported, &empty, &no_big5).unwrap(), Import::default());
    }

    #[test]
    fn refuses_a_file_over_the_size_limit() {
        let dir = TempDir::new();
        let path = dir.join("huge");
        // 只設定檔案長度，不實際寫入內容。
        File::create(&path).unwrap().set_len(MAX_FILE_BYTES + 1).unwrap();
        assert_eq!(read_file(&path), Err(LoadError::TooLarge { bytes: MAX_FILE_BYTES + 1 }));
    }

    #[test]
    fn load_errors_explain_themselves_and_have_distinct_codes() {
        assert_eq!(LoadError::NotFound.to_string(), "找不到檔案");
        assert!(LoadError::TooLarge { bytes: 99 }.to_string().contains("99"));
        assert_eq!(LoadError::Format(FormatError::BadMagic).to_string(), FormatError::BadMagic.to_string());
        let codes = [
            LoadError::NotFound.code(),
            LoadError::Unreadable(io::ErrorKind::PermissionDenied).code(),
            LoadError::TooLarge { bytes: 1 }.code(),
            LoadError::Format(FormatError::BadMagic).code(),
        ];
        assert_eq!(codes, [1, 2, 3, 4]);
    }

    #[test]
    fn nothing_is_read_until_a_source_is_enabled() {
        let dir = TempDir::new();
        dir.write(MANUAL_FILE_NAME, &upt_file(&sample()));
        dir.write(LEARNED_FILE_NAME, &hftl_file(&sample()));
        let config = Config { msime_dir: Some(dir.path().to_path_buf()), ..Config::default() };
        let result = load(&config, &no_big5);
        assert!(result.user.is_empty());
        assert_eq!(result.manual.state, SourceState::Off);
        assert_eq!(result.learned.state, SourceState::Off);
        assert_eq!(result.exported, SourceReport { path: None, state: SourceState::Off });
        assert_eq!(
            result.manual.path,
            Some(dir.join(MANUAL_FILE_NAME)),
            "the path is shown even when the source is off"
        );
    }

    #[test]
    fn sources_are_switched_separately() {
        let dir = TempDir::new();
        dir.write(MANUAL_FILE_NAME, &upt_file(&sample()));
        dir.write(LEARNED_FILE_NAME, &hftl_file(&[Record::new("肉尼", &["ㄖㄡˋ", "ㄋㄧˊ"])]));
        let base = Config { msime_dir: Some(dir.path().to_path_buf()), ..Config::default() };

        let manual_only = load(&Config { use_manual: true, ..base.clone() }, &no_big5);
        assert_eq!((manual_only.user.manual_count(), manual_only.user.learned_count()), (2, 0));
        assert_eq!(manual_only.learned.state, SourceState::Off);

        let learned_only = load(&Config { use_learned: true, ..base.clone() }, &no_big5);
        assert_eq!((learned_only.user.manual_count(), learned_only.user.learned_count()), (0, 1));

        let both = load(&Config { use_manual: true, use_learned: true, ..base }, &no_big5);
        assert_eq!((both.user.manual_count(), both.user.learned_count()), (2, 1));
        assert_eq!(loaded(both.report(Source::Manual)).accepted, 2);
        assert_eq!(loaded(both.report(Source::Learned)).accepted, 1);
    }

    #[test]
    fn a_broken_source_does_not_stop_the_others() {
        let dir = TempDir::new();
        let mut broken = upt_file(&sample());
        broken.truncate(broken.len() / 2);
        dir.write(MANUAL_FILE_NAME, &broken);
        dir.write(LEARNED_FILE_NAME, &hftl_file(&sample()));
        let config = Config {
            msime_dir: Some(dir.path().to_path_buf()),
            use_manual: true,
            use_learned: true,
            exported: Some(dir.join("沒有這個檔案.txt")),
        };
        let result = load(&config, &no_big5);
        assert!(matches!(result.manual.state, SourceState::Failed(LoadError::Format(_))), "{:?}", result.manual);
        assert_eq!(result.exported.state, SourceState::Failed(LoadError::NotFound));
        assert_eq!(loaded(&result.learned).accepted, 2);
        assert_eq!((result.user.manual_count(), result.user.learned_count()), (0, 2));
    }

    #[test]
    fn the_exported_file_backs_up_manual_phrases_without_counting_twice() {
        let dir = TempDir::new();
        dir.write(MANUAL_FILE_NAME, &upt_file(&sample()));
        let exported = dir.write(
            "export.txt",
            &utf16le_with_bom(&[
                export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]),
                export_line("懶人包", &["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]),
            ]),
        );
        let config = Config {
            msime_dir: Some(dir.path().to_path_buf()),
            use_manual: true,
            use_learned: false,
            exported: Some(exported),
        };
        let result = load(&config, &no_big5);
        assert_eq!(result.user.manual_count(), 3);
        assert_eq!(result.user.manual(&reading(&["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])), ["懶人包".to_owned()]);
        let counts = loaded(&result.exported);
        assert_eq!((counts.records, counts.accepted, counts.already_present), (2, 2, 1));
    }

    #[test]
    fn an_enabled_source_without_a_folder_says_so() {
        let result = load(&Config { use_manual: true, use_learned: true, ..Config::default() }, &no_big5);
        assert_eq!(result.manual, SourceReport { path: None, state: SourceState::NoFolder });
        assert_eq!(result.learned.state, SourceState::NoFolder);
        assert!(result.user.is_empty());
    }

    #[test]
    fn numbers_are_grouped_by_thousands() {
        let cases = [(0, "0"), (7, "7"), (999, "999"), (1_000, "1,000"), (1_562, "1,562"), (174_710, "174,710")];
        for (number, text) in cases {
            assert_eq!(group_digits(number), text);
        }
        assert_eq!(group_digits(1_234_567), "1,234,567");
    }

    #[test]
    fn the_settings_page_line_lists_counts_and_reasons() {
        assert_eq!(describe(&SourceState::Off), "未啟用");
        let mut skipped = SkipCounts::default();
        let clean = Counts { records: 200, accepted: 200, skipped, already_present: 0 };
        assert_eq!(describe(&SourceState::Loaded(clean)), "收錄 200 筆");

        for _ in 0..10 {
            skipped.add(SkipReason::NotChinese);
        }
        for _ in 0..3 {
            skipped.add(SkipReason::TooLong);
        }
        let mixed = Counts { records: 1_575, accepted: 1_562, skipped, already_present: 4 };
        assert_eq!(
            describe(&SourceState::Loaded(mixed)),
            "收錄 1,562 筆，略過 13 筆（超過 9 個字 3、含有中文字以外的字元 10），其中 4 筆和其他來源重複"
        );
        let failed = describe(&SourceState::Failed(LoadError::NotFound));
        assert!(failed.starts_with("讀取失敗：找不到檔案"), "{failed}");
    }

    #[test]
    fn the_preview_shows_the_first_entries_with_their_readings() {
        let records: Vec<Record> = (0..PREVIEW_COUNT + 5).map(|_| Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])).collect();
        // 重複的只留一筆，所以另外加兩個不同的詞。
        let mut records = records;
        records.push(Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"]));
        let import = upt::parse(&upt_file(&records)).unwrap();
        assert_eq!(preview_lines(&import, PREVIEW_COUNT), ["貓砂　ㄇㄠ ㄕㄚ", "肉泥　ㄖㄡˋ ㄋㄧˊ"]);
        assert_eq!(preview_lines(&import, 1), ["貓砂　ㄇㄠ ㄕㄚ"]);
        assert!(preview_lines(&Import::default(), PREVIEW_COUNT).is_empty());
    }
}
