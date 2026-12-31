//! 內建詞庫的讀取端。格式說明見 [`crate::dict_format`]。
//!
//! 讀取時檢查每一個長度和位移，內容不合格式就回傳錯誤，不會越界或當掉。

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::OnceLock;

use crate::dict_format::{MAGIC, MAX_WORD_LEN};
use crate::syllable::{INITIALS, MEDIALS, Syllable};

/// 建置時由 `build.rs` 產生的內建詞庫。
static BUILTIN_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dict.bin"));

const U16_SIZE: usize = 2;
const U32_SIZE: usize = 4;
/// 候選紀錄的固定欄位：i16 分數加上 u8 字元單位數。
const CANDIDATE_HEADER_SIZE: usize = 3;
/// 編碼裡聲調佔用的位元（`聲調 << 2`，三個位元）。清掉之後就是不含聲調的音節。
const TONE_BITS: u16 = 0b1_1100;

/// 詞庫內容不合格式。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DictError {
    /// 開頭不是預期的識別碼。
    BadMagic,
    /// 內容比檔頭記載的短，或長度計算溢位。
    Truncated,
    /// 位移沒有遞增，或指到候選區之外。
    BadOffset,
    /// 檔案結尾有多餘的內容。
    TrailingBytes,
}

impl fmt::Display for DictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            DictError::BadMagic => "詞庫識別碼不符",
            DictError::Truncated => "詞庫內容不完整",
            DictError::BadOffset => "詞庫位移不合法",
            DictError::TrailingBytes => "詞庫結尾有多餘的內容",
        };
        f.write_str(text)
    }
}

impl std::error::Error for DictError {}

/// 一個候選詞與它的分數。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Candidate {
    pub phrase: String,
    /// 分數乘以一千，數字越大越常用。
    pub score_milli: i32,
}

#[derive(Clone, Debug, Default)]
struct Table {
    key_count: usize,
    keys: Range<usize>,
    offsets: Range<usize>,
}

/// 內建詞庫。
#[derive(Clone, Debug)]
pub struct Dictionary {
    blob: Cow<'static, [u8]>,
    syllables: Range<usize>,
    default_scores: [i32; MAX_WORD_LEN],
    tables: [Table; MAX_WORD_LEN],
    values: Range<usize>,
    /// 有哪些聲母出現在合法音節裡。索引 0 表示沒有聲母。
    initials: [bool; INITIALS.len() + 1],
    /// 有哪些「聲母加介音」的組合出現在合法音節裡。
    initial_medials: [[bool; MEDIALS.len() + 1]; INITIALS.len() + 1],
    /// 不含聲調的合法音節，由小到大。
    bases: Vec<u16>,
}

/// 依序讀取位元組，每一步都檢查邊界。
struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<Range<usize>, DictError> {
        let end = self.position.checked_add(len).ok_or(DictError::Truncated)?;
        if end > self.bytes.len() {
            return Err(DictError::Truncated);
        }
        let range = self.position..end;
        self.position = end;
        Ok(range)
    }

    fn u32(&mut self) -> Result<usize, DictError> {
        let range = self.take(U32_SIZE)?;
        Ok(read_u32(self.bytes, range.start) as usize)
    }

    fn i16(&mut self) -> Result<i16, DictError> {
        let range = self.take(U16_SIZE)?;
        Ok(read_u16(self.bytes, range.start) as i16)
    }
}

fn read_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

impl Dictionary {
    /// 包在執行檔裡的內建詞庫。第一次呼叫時解析檔頭，之後重複使用。
    pub fn builtin() -> &'static Dictionary {
        static INSTANCE: OnceLock<Dictionary> = OnceLock::new();
        INSTANCE.get_or_init(|| Dictionary::from_bytes(BUILTIN_BLOB).expect("內建詞庫由 build.rs 產生，格式一定正確"))
    }

    /// 解析詞庫內容。任何不合格式的地方都會回傳錯誤。
    pub fn from_bytes(bytes: impl Into<Cow<'static, [u8]>>) -> Result<Dictionary, DictError> {
        let blob: Cow<'static, [u8]> = bytes.into();
        let mut cursor = Cursor { bytes: &blob, position: 0 };

        let magic = cursor.take(MAGIC.len()).map_err(|_| DictError::BadMagic)?;
        if blob[magic] != MAGIC {
            return Err(DictError::BadMagic);
        }

        let syllable_count = cursor.u32()?;
        let syllables = cursor.take(syllable_count.checked_mul(U16_SIZE).ok_or(DictError::Truncated)?)?;

        let mut default_scores = [0i32; MAX_WORD_LEN];
        for score in &mut default_scores {
            *score = i32::from(cursor.i16()?);
        }

        let mut key_counts = [0usize; MAX_WORD_LEN];
        for count in &mut key_counts {
            *count = cursor.u32()?;
        }

        let mut tables: [Table; MAX_WORD_LEN] = Default::default();
        for (index, table) in tables.iter_mut().enumerate() {
            let word_len = index + 1;
            let key_count = key_counts[index];
            let key_bytes = key_count.checked_mul(word_len * U16_SIZE).ok_or(DictError::Truncated)?;
            let offset_bytes =
                key_count.checked_add(1).and_then(|n| n.checked_mul(U32_SIZE)).ok_or(DictError::Truncated)?;
            table.key_count = key_count;
            table.keys = cursor.take(key_bytes)?;
            table.offsets = cursor.take(offset_bytes)?;
        }

        let values_len = cursor.u32()?;
        let values = cursor.take(values_len)?;
        if cursor.position != blob.len() {
            return Err(DictError::TrailingBytes);
        }

        // 位移必須遞增、不能超出候選區，而且每一段都要能切成完整的候選紀錄。
        let mut previous_end = 0usize;
        for table in &tables {
            for index in 0..=table.key_count {
                let offset = read_u32(&blob, table.offsets.start + index * U32_SIZE) as usize;
                if offset < previous_end || offset > values_len {
                    return Err(DictError::BadOffset);
                }
                if index > 0 {
                    check_candidates(&blob[values.start + previous_end..values.start + offset])?;
                }
                previous_end = offset;
            }
        }

        let mut initials = [false; INITIALS.len() + 1];
        let mut initial_medials = [[false; MEDIALS.len() + 1]; INITIALS.len() + 1];
        let mut bases = Vec::with_capacity(syllable_count);
        for index in 0..syllable_count {
            let code = read_u16(&blob, syllables.start + index * U16_SIZE);
            // 不是合法編碼的音節直接略過，它永遠不會被查到。
            let Some(syllable) = Syllable::from_code(code) else { continue };
            initials[usize::from(syllable.initial())] = true;
            initial_medials[usize::from(syllable.initial())][usize::from(syllable.medial())] = true;
            bases.push(code & !TONE_BITS);
        }
        bases.sort_unstable();
        bases.dedup();

        Ok(Dictionary { blob, syllables, default_scores, tables, values, initials, initial_medials, bases })
    }

    /// 這個帶聲調的音節有沒有出現在詞庫裡：單字的讀音，或多字詞讀音裡的任何一個音節。
    pub fn is_valid_syllable(&self, syllable: Syllable) -> bool {
        let target = syllable.code();
        let count = self.syllables.len() / U16_SIZE;
        let (mut low, mut high) = (0usize, count);
        while low < high {
            let middle = low + (high - low) / 2;
            let code = read_u16(&self.blob, self.syllables.start + middle * U16_SIZE);
            match code.cmp(&target) {
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        false
    }

    /// 還沒打聲調的音節是否可能是某個合法音節的開頭。
    ///
    /// 三個參數是目前已經打出的聲母、介音、韻母編號，0 表示還沒打。
    /// 只打了聲母時，看有沒有任何合法音節用這個聲母；打了聲母和介音時，看這個組合；
    /// 打到韻母時，聲母、介音、韻母都要完全符合某個合法音節（任何聲調都算）。
    pub fn is_valid_prefix(&self, initial: u8, medial: u8, final_part: u8) -> bool {
        let (i, m) = (usize::from(initial), usize::from(medial));
        if i >= self.initials.len() || m > MEDIALS.len() {
            return false;
        }
        if final_part != 0 {
            // 借用任意一個聲調來組出編碼，再把聲調清掉。
            let Some(syllable) = Syllable::new(initial, medial, final_part, crate::syllable::Tone::First) else {
                return false;
            };
            return self.bases.binary_search(&(syllable.code() & !TONE_BITS)).is_ok();
        }
        if medial != 0 {
            return self.initial_medials[i][m];
        }
        initial != 0 && self.initials[i]
    }

    /// 查出一串讀音對應的所有候選詞，依分數由高到低排列。查不到時回傳空的清單。
    pub fn candidates(&self, key: &[Syllable]) -> Vec<Candidate> {
        let Some(range) = self.find(key) else { return Vec::new() };
        let mut result = Vec::new();
        let mut at = range.start;
        while let Some((candidate, next)) = self.read_candidate(at, range.end) {
            result.push(candidate);
            at = next;
        }
        result
    }

    /// 這串讀音分數最高的候選詞。只讀第一筆，不會把所有同音字都解出來。
    pub fn best(&self, key: &[Syllable]) -> Option<Candidate> {
        let range = self.find(key)?;
        self.read_candidate(range.start, range.end).map(|(candidate, _)| candidate)
    }

    /// 從 `at` 讀出一筆候選，回傳候選與下一筆的位置。超出 `end` 就回傳 `None`。
    fn read_candidate(&self, at: usize, end: usize) -> Option<(Candidate, usize)> {
        let text_start = at.checked_add(CANDIDATE_HEADER_SIZE)?;
        if text_start > end {
            return None;
        }
        let score = read_u16(&self.blob, at) as i16;
        let units = usize::from(self.blob[at + 2]);
        let text_end = text_start + units * U16_SIZE;
        if text_end > end {
            return None;
        }
        let utf16: Vec<u16> = (0..units).map(|i| read_u16(&self.blob, text_start + i * U16_SIZE)).collect();
        Some((Candidate { phrase: String::from_utf16_lossy(&utf16), score_milli: i32::from(score) }, text_end))
    }

    /// 指定的詞在這串讀音下的分數。詞庫沒有這個詞就回傳 `None`。
    pub fn score_of(&self, key: &[Syllable], phrase: &str) -> Option<i32> {
        self.candidates(key).into_iter().find(|c| c.phrase == phrase).map(|c| c.score_milli)
    }

    /// 詞庫裡這個詞長的分數中位數，用來替詞庫沒有的詞估一個分數。
    /// 詞長超過內建上限時，沿用最長那一級的數值。
    pub fn default_score(&self, word_len: usize) -> i32 {
        let index = word_len.clamp(1, MAX_WORD_LEN) - 1;
        self.default_scores[index]
    }

    /// 合法音節（帶聲調）的數量。
    pub fn syllable_count(&self) -> usize {
        self.syllables.len() / U16_SIZE
    }

    /// 某個詞長的讀音鍵數量。詞長超出範圍時回傳 0。
    pub fn key_count(&self, word_len: usize) -> usize {
        word_len.checked_sub(1).and_then(|i| self.tables.get(i)).map_or(0, |t| t.key_count)
    }

    /// 以二分搜尋找出讀音鍵，回傳它的候選在整個內容裡的位元組範圍。
    fn find(&self, key: &[Syllable]) -> Option<Range<usize>> {
        let table = key.len().checked_sub(1).and_then(|i| self.tables.get(i))?;
        let record_size = key.len() * U16_SIZE;
        let (mut low, mut high) = (0usize, table.key_count);
        while low < high {
            let middle = low + (high - low) / 2;
            let record = table.keys.start + middle * record_size;
            let ordering = key
                .iter()
                .enumerate()
                .map(|(i, s)| read_u16(&self.blob, record + i * U16_SIZE).cmp(&s.code()))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal);
            match ordering {
                std::cmp::Ordering::Equal => {
                    let start = read_u32(&self.blob, table.offsets.start + middle * U32_SIZE) as usize;
                    let end = read_u32(&self.blob, table.offsets.start + (middle + 1) * U32_SIZE) as usize;
                    return Some(self.values.start + start..self.values.start + end);
                }
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        None
    }
}

/// 確認一段候選區可以完整切成候選紀錄。
fn check_candidates(mut bytes: &[u8]) -> Result<(), DictError> {
    while !bytes.is_empty() {
        if bytes.len() < CANDIDATE_HEADER_SIZE {
            return Err(DictError::BadOffset);
        }
        let record = CANDIDATE_HEADER_SIZE + usize::from(bytes[2]) * U16_SIZE;
        if bytes.len() < record {
            return Err(DictError::BadOffset);
        }
        bytes = &bytes[record..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict_format::{Entry, build_blob};

    fn syllables(readings: &[&str]) -> Vec<Syllable> {
        readings.iter().map(|r| Syllable::parse_zhuyin(r).unwrap()).collect()
    }

    fn entry(readings: &[&str], phrase: &str, score_milli: i16) -> Entry {
        Entry { key: syllables(readings).iter().map(|s| s.code()).collect(), phrase: phrase.into(), score_milli }
    }

    fn small() -> Dictionary {
        Dictionary::from_bytes(build_blob(vec![
            entry(&["ㄋㄧˇ"], "妳", -4091),
            entry(&["ㄋㄧˇ"], "你", -2969),
            entry(&["ㄏㄠˇ"], "好", -2500),
            entry(&["ㄏㄠˋ"], "號", -3900),
            entry(&["ㄋㄧˇ", "ㄏㄠˇ"], "你好", -4200),
            // 同讀音同一個詞重複出現，只保留分數高的。
            entry(&["ㄋㄧˇ", "ㄏㄠˇ"], "你好", -9000),
        ]))
        .unwrap()
    }

    #[test]
    fn candidates_come_back_best_first() {
        let dict = small();
        let found = dict.candidates(&syllables(&["ㄋㄧˇ"]));
        assert_eq!(
            found,
            vec![
                Candidate { phrase: "你".into(), score_milli: -2969 },
                Candidate { phrase: "妳".into(), score_milli: -4091 },
            ]
        );
        assert_eq!(dict.best(&syllables(&["ㄋㄧˇ", "ㄏㄠˇ"])).unwrap().score_milli, -4200);
        assert_eq!(dict.candidates(&syllables(&["ㄋㄧˇ", "ㄏㄠˇ"])).len(), 1);
        assert_eq!(dict.score_of(&syllables(&["ㄋㄧˇ"]), "妳"), Some(-4091));
        assert_eq!(dict.score_of(&syllables(&["ㄋㄧˇ"]), "擬"), None);
    }

    #[test]
    fn unknown_readings_have_no_candidates() {
        let dict = small();
        assert!(dict.candidates(&syllables(&["ㄏㄠˇ", "ㄋㄧˇ"])).is_empty());
        assert!(dict.candidates(&syllables(&["ㄇㄚ"])).is_empty());
        assert!(dict.candidates(&[]).is_empty());
        let too_long = syllables(&["ㄋㄧˇ"; MAX_WORD_LEN + 1]);
        assert!(dict.candidates(&too_long).is_empty());
    }

    #[test]
    fn syllable_validity_includes_the_tone() {
        let dict = small();
        assert!(dict.is_valid_syllable(Syllable::parse_zhuyin("ㄏㄠˇ").unwrap()));
        assert!(dict.is_valid_syllable(Syllable::parse_zhuyin("ㄏㄠˋ").unwrap()));
        assert!(!dict.is_valid_syllable(Syllable::parse_zhuyin("ㄏㄠ").unwrap()));
        assert!(!dict.is_valid_syllable(Syllable::parse_zhuyin("ㄇㄚ").unwrap()));
        assert_eq!(dict.syllable_count(), 3);
    }

    #[test]
    fn a_syllable_that_only_appears_inside_longer_words_is_still_valid() {
        // 「人家」的輕聲 ㄐㄧㄚ˙ 沒有對應的單字，只出現在多字詞裡。
        let dict = Dictionary::from_bytes(build_blob(vec![
            entry(&["ㄖㄣˊ"], "人", -3000),
            entry(&["ㄐㄧㄚ"], "家", -3100),
            entry(&["ㄖㄣˊ", "ㄐㄧㄚ˙"], "人家", -3900),
        ]))
        .unwrap();
        assert!(dict.is_valid_syllable(Syllable::parse_zhuyin("ㄐㄧㄚ˙").unwrap()));
        assert!(!dict.is_valid_syllable(Syllable::parse_zhuyin("ㄐㄧㄚˇ").unwrap()));
        assert_eq!(dict.syllable_count(), 3);
    }

    #[test]
    fn prefix_validity_follows_the_typing_order() {
        let dict = small();
        let n = 7; // ㄋ
        let h = 11; // ㄏ
        let i = 1; // ㄧ
        let ao = 7; // ㄠ
        assert!(dict.is_valid_prefix(n, 0, 0));
        assert!(dict.is_valid_prefix(n, i, 0));
        assert!(dict.is_valid_prefix(h, 0, ao));
        // ㄋㄠ 不在這個小詞庫裡。
        assert!(!dict.is_valid_prefix(n, 0, ao));
        // ㄏㄧ 沒有任何音節。
        assert!(!dict.is_valid_prefix(h, i, 0));
        // 沒有以 ㄅ 開頭的音節。
        assert!(!dict.is_valid_prefix(1, 0, 0));
        // 什麼都沒打不算開頭。
        assert!(!dict.is_valid_prefix(0, 0, 0));
        // 超出範圍的編號。
        assert!(!dict.is_valid_prefix(22, 0, 0));
        assert!(!dict.is_valid_prefix(n, 4, 0));
        assert!(!dict.is_valid_prefix(n, 0, 14));
    }

    #[test]
    fn default_score_is_the_median_for_each_length() {
        let dict = small();
        // 單字分數排序後是 -4091、-3900、-2969、-2500，四筆取第三筆。
        assert_eq!(dict.default_score(1), -2969);
        assert_eq!(dict.default_score(2), -4200);
        // 詞長 3 以上沒有詞，沿用前一級。
        assert_eq!(dict.default_score(3), -4200);
        assert_eq!(dict.default_score(9), -4200);
        assert_eq!(dict.default_score(0), -2969);
    }

    #[test]
    fn rejects_content_with_the_wrong_magic() {
        assert_eq!(Dictionary::from_bytes(Vec::new()).unwrap_err(), DictError::BadMagic);
        assert_eq!(Dictionary::from_bytes(b"FSDICT".to_vec()).unwrap_err(), DictError::BadMagic);
        let mut blob = build_blob(vec![entry(&["ㄋㄧˇ"], "你", -2969)]);
        blob[0] = b'X';
        assert_eq!(Dictionary::from_bytes(blob).unwrap_err(), DictError::BadMagic);
    }

    #[test]
    fn rejects_every_truncation_without_panicking() {
        let blob = build_blob(vec![
            entry(&["ㄋㄧˇ"], "你", -2969),
            entry(&["ㄏㄠˇ"], "好", -2500),
            entry(&["ㄋㄧˇ", "ㄏㄠˇ"], "你好", -4200),
        ]);
        for len in 0..blob.len() {
            assert!(Dictionary::from_bytes(blob[..len].to_vec()).is_err(), "截到 {len} 位元組應該失敗");
        }
        let mut longer = blob.clone();
        longer.push(0);
        assert_eq!(Dictionary::from_bytes(longer).unwrap_err(), DictError::TrailingBytes);
        assert!(Dictionary::from_bytes(blob).is_ok());
    }

    #[test]
    fn corrupted_bytes_never_panic() {
        let blob = build_blob(vec![
            entry(&["ㄋㄧˇ"], "你", -2969),
            entry(&["ㄏㄠˇ"], "好", -2500),
            entry(&["ㄋㄧˇ", "ㄏㄠˇ"], "你好", -4200),
        ]);
        let keys = [syllables(&["ㄋㄧˇ"]), syllables(&["ㄏㄠˇ"]), syllables(&["ㄋㄧˇ", "ㄏㄠˇ"])];
        // 每個位元組都改成幾種不同的值。能成功載入的話，查詢也不可以當掉。
        for position in 0..blob.len() {
            for value in [0x00u8, 0x01, 0x7F, 0x80, 0xFF] {
                let mut damaged = blob.clone();
                damaged[position] = value;
                if let Ok(dict) = Dictionary::from_bytes(damaged) {
                    for key in &keys {
                        let _ = dict.candidates(key);
                        let _ = dict.is_valid_syllable(key[0]);
                    }
                }
            }
        }
    }
}
