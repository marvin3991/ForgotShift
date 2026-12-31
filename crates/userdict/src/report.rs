//! 匯入結果：收了哪些詞、略過幾筆、為什麼略過，以及整個檔案不能用時的原因。

use std::collections::HashSet;
use std::fmt;

use forgotshift_engine::Syllable;

/// 一個通過篩選的詞。
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Phrase {
    pub text: String,
    pub reading: Vec<Syllable>,
}

/// 一筆記錄沒有被收錄的原因（只收 2 到 9 個字的中文詞，讀音數和字數必須相同）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SkipReason {
    /// 不到 2 個字。
    TooShort,
    /// 超過 9 個字。
    TooLong,
    /// 含有中文字以外的字元。
    NotChinese,
    /// 讀音數和字數不同。
    LengthMismatch,
    /// 讀音不是合法的注音。
    BadReading,
    /// 文字檔的這一行分不出詞和讀音。
    Malformed,
    /// 同一個檔案裡已經有相同的詞和讀音。
    Duplicate,
}

impl SkipReason {
    /// 所有原因，依顯示順序。
    pub const ALL: [SkipReason; 7] = [
        SkipReason::TooShort,
        SkipReason::TooLong,
        SkipReason::NotChinese,
        SkipReason::LengthMismatch,
        SkipReason::BadReading,
        SkipReason::Malformed,
        SkipReason::Duplicate,
    ];

    /// 顯示給使用者看的說明。
    pub fn description(self) -> &'static str {
        match self {
            SkipReason::TooShort => "不到 2 個字",
            SkipReason::TooLong => "超過 9 個字",
            SkipReason::NotChinese => "含有中文字以外的字元",
            SkipReason::LengthMismatch => "讀音數和字數不同",
            SkipReason::BadReading => "讀音不是合法的注音",
            SkipReason::Malformed => "分不出詞和讀音",
            SkipReason::Duplicate => "重複",
        }
    }

    fn index(self) -> usize {
        match self {
            SkipReason::TooShort => 0,
            SkipReason::TooLong => 1,
            SkipReason::NotChinese => 2,
            SkipReason::LengthMismatch => 3,
            SkipReason::BadReading => 4,
            SkipReason::Malformed => 5,
            SkipReason::Duplicate => 6,
        }
    }
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.description())
    }
}

/// 各種原因各略過幾筆。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct SkipCounts([usize; SkipReason::ALL.len()]);

impl SkipCounts {
    pub fn add(&mut self, reason: SkipReason) {
        self.0[reason.index()] += 1;
    }

    pub fn get(&self, reason: SkipReason) -> usize {
        self.0[reason.index()]
    }

    pub fn total(&self) -> usize {
        self.0.iter().sum()
    }

    /// 有略過的原因和筆數，依 [`SkipReason::ALL`] 的順序。筆數是 0 的不列出。
    pub fn iter(&self) -> impl Iterator<Item = (SkipReason, usize)> + '_ {
        SkipReason::ALL.into_iter().map(|reason| (reason, self.get(reason))).filter(|&(_, count)| count > 0)
    }
}

/// 一個來源讀出來的結果。`phrases.len() + skipped.total()` 一定等於 `records`。
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Import {
    /// 通過篩選的詞，依檔案裡的順序，重複的只留第一個。
    pub phrases: Vec<Phrase>,
    /// 檔案裡共有幾筆記錄。文字檔是非空白的行數。
    pub records: usize,
    pub skipped: SkipCounts,
}

/// 逐筆收集結果，順便去掉重複。
#[derive(Default)]
pub(crate) struct Collector {
    import: Import,
    seen: HashSet<Phrase>,
}

impl Collector {
    pub(crate) fn push(&mut self, record: Result<Phrase, SkipReason>) {
        self.import.records += 1;
        match record {
            Ok(phrase) => {
                if self.seen.insert(phrase.clone()) {
                    self.import.phrases.push(phrase);
                } else {
                    self.import.skipped.add(SkipReason::Duplicate);
                }
            }
            Err(reason) => self.import.skipped.add(reason),
        }
    }

    pub(crate) fn records(&self) -> usize {
        self.import.records
    }

    pub(crate) fn finish(self) -> Import {
        self.import
    }
}

/// 整個檔案不能用的原因。遇到這些情況一筆都不收，程式改用內建詞庫繼續執行。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FormatError {
    /// 檔案比檔頭還短。
    TooSmall,
    /// 開頭的識別碼不是預期的值。
    BadMagic,
    /// 檔頭記載的位移或筆數互相矛盾，或超出檔案範圍。
    BadHeader,
    /// 檔頭記載的檔案大小和實際大小不同，檔案可能不完整。
    SizeMismatch { declared: u64, actual: u64 },
    /// 每筆記錄的大小不是已知的值。
    UnknownRecordSize(u32),
    /// 某一筆記錄的長度或內容超出範圍。`offset` 是那一筆在檔案裡的位置。
    BadRecord { offset: usize },
    /// 實際讀到的筆數和檔頭記載的不同。
    CountMismatch { declared: usize, found: usize },
    /// 內容不是文字。
    NotText,
    /// 文字檔不是 UTF-8 或 UTF-16，這台電腦也沒辦法用 Big5 解讀。
    UnsupportedEncoding,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::TooSmall => f.write_str("檔案太小，不是完整的造詞檔"),
            FormatError::BadMagic => f.write_str("檔案開頭的識別碼不符，不是預期的造詞檔"),
            FormatError::BadHeader => f.write_str("檔頭記載的位置超出檔案範圍"),
            FormatError::SizeMismatch { declared, actual } => {
                write!(f, "檔頭記載的大小是 {declared} 位元組，實際是 {actual} 位元組，檔案可能不完整")
            }
            FormatError::UnknownRecordSize(size) => write!(f, "每筆記錄的大小是 {size} 位元組，不是已知的格式"),
            FormatError::BadRecord { offset } => write!(f, "位置 {offset} 的記錄超出範圍"),
            FormatError::CountMismatch { declared, found } => {
                write!(f, "檔頭記載 {declared} 筆，實際讀到 {found} 筆")
            }
            FormatError::NotText => f.write_str("內容不是文字檔"),
            FormatError::UnsupportedEncoding => f.write_str("無法判斷文字檔的編碼"),
        }
    }
}

impl std::error::Error for FormatError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrase(text: &str, reading: &[&str]) -> Phrase {
        Phrase { text: text.to_owned(), reading: reading.iter().map(|r| Syllable::parse_zhuyin(r).unwrap()).collect() }
    }

    #[test]
    fn collector_counts_every_record_once() {
        let mut collector = Collector::default();
        collector.push(Ok(phrase("貓砂", &["ㄇㄠ", "ㄕㄚ"])));
        collector.push(Err(SkipReason::TooShort));
        collector.push(Ok(phrase("貓砂", &["ㄇㄠ", "ㄕㄚ"])));
        collector.push(Ok(phrase("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])));
        collector.push(Err(SkipReason::TooShort));
        collector.push(Err(SkipReason::NotChinese));
        assert_eq!(collector.records(), 6);

        let import = collector.finish();
        assert_eq!(import.records, 6);
        assert_eq!(import.phrases, [phrase("貓砂", &["ㄇㄠ", "ㄕㄚ"]), phrase("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])]);
        assert_eq!(import.skipped.get(SkipReason::TooShort), 2);
        assert_eq!(import.skipped.get(SkipReason::Duplicate), 1);
        assert_eq!(import.skipped.total(), 4);
        assert_eq!(import.phrases.len() + import.skipped.total(), import.records);
        assert_eq!(
            import.skipped.iter().collect::<Vec<_>>(),
            [(SkipReason::TooShort, 2), (SkipReason::NotChinese, 1), (SkipReason::Duplicate, 1)]
        );
    }

    #[test]
    fn same_text_with_another_reading_is_not_a_duplicate() {
        let mut collector = Collector::default();
        collector.push(Ok(phrase("重量", &["ㄓㄨㄥˋ", "ㄌㄧㄤˋ"])));
        collector.push(Ok(phrase("重量", &["ㄔㄨㄥˊ", "ㄌㄧㄤˋ"])));
        let import = collector.finish();
        assert_eq!(import.phrases.len(), 2);
        assert_eq!(import.skipped.total(), 0);
    }

    #[test]
    fn every_reason_has_its_own_slot_and_description() {
        let mut counts = SkipCounts::default();
        for (i, reason) in SkipReason::ALL.into_iter().enumerate() {
            for _ in 0..=i {
                counts.add(reason);
            }
        }
        for (i, reason) in SkipReason::ALL.into_iter().enumerate() {
            assert_eq!(counts.get(reason), i + 1, "{reason:?}");
            assert!(!reason.description().is_empty());
            assert_eq!(reason.to_string(), reason.description());
        }
        assert_eq!(counts.total(), (1..=SkipReason::ALL.len()).sum::<usize>());
    }

    #[test]
    fn format_errors_explain_themselves_with_their_numbers() {
        assert_eq!(
            FormatError::CountMismatch { declared: 200, found: 3 }.to_string(),
            "檔頭記載 200 筆，實際讀到 3 筆"
        );
        assert!(FormatError::SizeMismatch { declared: 10, actual: 9 }.to_string().contains("10"));
        assert!(FormatError::BadRecord { offset: 128 }.to_string().contains("128"));
        assert!(FormatError::UnknownRecordSize(72).to_string().contains("72"));
    }
}
