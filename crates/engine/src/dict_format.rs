//! 內建詞庫的精簡二進位格式：常數與寫入端。
//!
//! 這個檔案同時被 `build.rs` 以 `#[path]` 引入，所以只能用 `super::` 參照同層模組。
//!
//! 所有數值都是小端序。配置如下：
//!
//! ```text
//! MAGIC                                8 位元組
//! 合法音節數 N                         u32
//! 合法音節編碼，由小到大               u16 × N
//! 各詞長的預設分數（詞長 1 到 6）      i16 × 6
//! 各詞長的讀音鍵數 K1..K6              u32 × 6
//! 詞長 1 的讀音鍵，由小到大            u16 × 1 × K1
//! 詞長 1 的候選位移                    u32 × (K1 + 1)
//! ……詞長 2 到 6 依此類推……
//! 候選區長度                           u32
//! 候選區                               每筆：i16 分數、u8 字元單位數、UTF-16LE 字元
//! ```
//!
//! 同一個讀音鍵的候選連續存放，依分數由高到低排列。候選位移是相對於候選區開頭的位元組數。

/// 檔頭識別碼。最後兩個位元組是格式版本 1。
pub const MAGIC: [u8; 8] = *b"FSDICT\x01\x00";

/// 內建詞庫收錄的最長詞長（詞長上限 6 字）。
pub const MAX_WORD_LEN: usize = 6;

/// 分數以千分之一為單位存成整數。上游分數是以 10 為底的對數機率，範圍約 -8.0 到 -1.8。
pub const SCORE_SCALE: f64 = 1000.0;

/// 某個詞長完全沒有詞的時候使用的預設分數。只會出現在測試用的小詞庫。
const FALLBACK_DEFAULT_SCORE: i16 = -6000;

/// 寫入詞庫的一筆資料。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// 讀音，每個音節一個編碼（`Syllable::code`）。
    pub key: Vec<u16>,
    /// 中文詞，字數必須和音節數相同。
    pub phrase: String,
    /// 分數乘以 [`SCORE_SCALE`]。
    pub score_milli: i16,
}

/// 把上游的對數機率換成存檔用的整數分數。
pub fn quantize_score(log_probability: f64) -> i16 {
    let scaled = (log_probability * SCORE_SCALE).round();
    scaled.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

/// 把詞條轉成詞庫的二進位內容。
///
/// 詞長超過 [`MAX_WORD_LEN`]、讀音是空的、或字數超過一個位元組能表示的長度的詞條會被略過。
/// 相同讀音與相同詞重複出現時，只保留分數最高的一筆。
pub fn build_blob(mut entries: Vec<Entry>) -> Vec<u8> {
    entries.retain(|e| {
        !e.key.is_empty() && e.key.len() <= MAX_WORD_LEN && e.phrase.encode_utf16().count() <= usize::from(u8::MAX)
    });
    entries.sort_by(|a, b| {
        a.key
            .len()
            .cmp(&b.key.len())
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| b.score_milli.cmp(&a.score_milli))
            .then_with(|| a.phrase.cmp(&b.phrase))
    });
    // 同一個讀音下，相同的詞只留第一筆（分數最高的）。
    let mut unique: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        let duplicate =
            unique.iter().rev().take_while(|kept| kept.key == entry.key).any(|kept| kept.phrase == entry.phrase);
        if !duplicate {
            unique.push(entry);
        }
    }

    // 合法音節是詞庫裡出現過的每一個讀音，包含只出現在多字詞裡的：
    // 「人家」的 ㄐㄧㄚ˙、「便當」的 ㄉㄤ˙ 都沒有對應的單字。
    let mut syllables: Vec<u16> = unique.iter().flat_map(|e| e.key.iter().copied()).collect();
    syllables.sort_unstable();
    syllables.dedup();

    let mut blob = Vec::new();
    blob.extend_from_slice(&MAGIC);
    blob.extend_from_slice(&(syllables.len() as u32).to_le_bytes());
    for code in &syllables {
        blob.extend_from_slice(&code.to_le_bytes());
    }

    let mut previous_default = FALLBACK_DEFAULT_SCORE;
    for len in 1..=MAX_WORD_LEN {
        let mut scores: Vec<i16> = unique.iter().filter(|e| e.key.len() == len).map(|e| e.score_milli).collect();
        scores.sort_unstable();
        // 取中位數；偶數筆時取中間偏高的那一筆。
        let default = scores.get(scores.len() / 2).copied().unwrap_or(previous_default);
        previous_default = default;
        blob.extend_from_slice(&default.to_le_bytes());
    }

    let mut values: Vec<u8> = Vec::new();
    let mut tables: Vec<(u32, Vec<u8>, Vec<u8>)> = Vec::with_capacity(MAX_WORD_LEN);
    for len in 1..=MAX_WORD_LEN {
        let mut key_count = 0u32;
        let mut keys: Vec<u8> = Vec::new();
        let mut offsets: Vec<u8> = Vec::new();
        let mut previous_key: Option<&[u16]> = None;
        for entry in unique.iter().filter(|e| e.key.len() == len) {
            if previous_key != Some(entry.key.as_slice()) {
                key_count += 1;
                for code in &entry.key {
                    keys.extend_from_slice(&code.to_le_bytes());
                }
                offsets.extend_from_slice(&(values.len() as u32).to_le_bytes());
                previous_key = Some(entry.key.as_slice());
            }
            let units: Vec<u16> = entry.phrase.encode_utf16().collect();
            values.extend_from_slice(&entry.score_milli.to_le_bytes());
            values.push(units.len() as u8);
            for unit in units {
                values.extend_from_slice(&unit.to_le_bytes());
            }
        }
        // 多一筆結尾位移，讓讀取端可以直接取得最後一個鍵的範圍。
        offsets.extend_from_slice(&(values.len() as u32).to_le_bytes());
        tables.push((key_count, keys, offsets));
    }

    for (key_count, _, _) in &tables {
        blob.extend_from_slice(&key_count.to_le_bytes());
    }
    for (_, keys, offsets) in &tables {
        blob.extend_from_slice(keys);
        blob.extend_from_slice(offsets);
    }
    blob.extend_from_slice(&(values.len() as u32).to_le_bytes());
    blob.extend_from_slice(&values);
    blob
}
