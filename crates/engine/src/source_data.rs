//! 解析小麥注音的 `data.txt`，篩出可以收進內建詞庫的詞條。
//!
//! 這個檔案同時被 `build.rs` 以 `#[path]` 引入，所以只能用 `super::` 參照同層模組。

use super::dict_format::{Entry, MAX_WORD_LEN, quantize_score};
use super::syllable::Syllable;

/// 一行 `data.txt` 沒有被收錄的原因。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Skipped {
    /// 註解、空行、標點與符號（以 `_` 開頭的鍵）。
    NotAPhrase,
    /// 日期時間等巨集（值以 `MACRO@` 開頭）。
    Macro,
    /// 欄位數不是 3，或分數不是數字。
    Malformed,
    /// 讀音不是合法的注音文字。
    BadReading,
    /// 字數和音節數不同。
    LengthMismatch,
    /// 含有中文字以外的字元，例如注音符號本身、帶圈數字。
    NotChinese,
    /// 詞長超過內建詞庫的上限。
    TooLong,
}

/// 是否為中文字（表意文字）。
///
/// 範圍取自 Unicode 的區段定義：中日韓統一表意文字與擴充 A 到 H、相容表意文字與其補充，
/// 以及當作數字零使用的 `〇`（U+3007）。
pub fn is_chinese_character(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3007
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2EBEF
            | 0x2F800..=0x2FA1F
            | 0x30000..=0x323AF
    )
}

/// 解析 `data.txt` 的一行。格式是「讀音 詞 分數」，讀音的音節以 `-` 分隔。
pub fn parse_line(line: &str) -> Result<Entry, Skipped> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() || line.starts_with('#') || line.starts_with('_') {
        return Err(Skipped::NotAPhrase);
    }
    let mut fields = line.split(' ');
    let (Some(reading), Some(phrase), Some(score), None) = (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(Skipped::Malformed);
    };
    if phrase.starts_with("MACRO@") {
        return Err(Skipped::Macro);
    }
    let score: f64 = score.parse().map_err(|_| Skipped::Malformed)?;
    if !score.is_finite() {
        return Err(Skipped::Malformed);
    }
    let mut key = Vec::new();
    for part in reading.split('-') {
        key.push(Syllable::parse_zhuyin(part).ok_or(Skipped::BadReading)?.code());
    }
    if phrase.chars().count() != key.len() {
        return Err(Skipped::LengthMismatch);
    }
    if !phrase.chars().all(is_chinese_character) {
        return Err(Skipped::NotChinese);
    }
    if key.len() > MAX_WORD_LEN {
        return Err(Skipped::TooLong);
    }
    Ok(Entry { key, phrase: phrase.to_owned(), score_milli: quantize_score(score) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(readings: &[&str]) -> Vec<u16> {
        readings.iter().map(|r| Syllable::parse_zhuyin(r).unwrap().code()).collect()
    }

    #[test]
    fn parses_single_characters_and_phrases() {
        assert_eq!(
            parse_line("ㄋㄧˇ 你 -2.96926417\n"),
            Ok(Entry { key: codes(&["ㄋㄧˇ"]), phrase: "你".into(), score_milli: -2969 })
        );
        assert_eq!(
            parse_line("ㄇㄧㄥˊ-ㄊㄧㄢ 明天 -3.99123893"),
            Ok(Entry { key: codes(&["ㄇㄧㄥˊ", "ㄊㄧㄢ"]), phrase: "明天".into(), score_milli: -3991 })
        );
    }

    #[test]
    fn skips_lines_that_are_not_chinese_phrases() {
        assert_eq!(parse_line("# format org.openvanilla.mcbopomofo.sorted"), Err(Skipped::NotAPhrase));
        assert_eq!(parse_line(""), Err(Skipped::NotAPhrase));
        assert_eq!(parse_line("_ctrl_punctuation_! ！ 0.0"), Err(Skipped::NotAPhrase));
        assert_eq!(parse_line("ㄇㄧㄥˊ-ㄊㄧㄢ MACRO@DATE_TOMORROW_SHORT -8"), Err(Skipped::Macro));
        assert_eq!(parse_line("ㄅ ㄅ -5.99023147"), Err(Skipped::NotChinese));
        assert_eq!(parse_line("ㄅㄚ ⑧ -8"), Err(Skipped::NotChinese));
        assert_eq!(parse_line("ˇ ˇ -5.92177409"), Err(Skipped::BadReading));
        assert_eq!(parse_line("ㄅㄚ 八八 -8"), Err(Skipped::LengthMismatch));
        assert_eq!(parse_line("ㄅㄚ 八"), Err(Skipped::Malformed));
        assert_eq!(parse_line("ㄅㄚ 八 abc"), Err(Skipped::Malformed));
        assert_eq!(parse_line("ㄅㄚ 八 NaN"), Err(Skipped::Malformed));
        assert_eq!(parse_line("ㄅㄚ 八 -3 extra"), Err(Skipped::Malformed));
    }

    #[test]
    fn skips_phrases_longer_than_the_builtin_limit() {
        let line = "ㄧ-ㄧ-ㄧ-ㄧ-ㄧ-ㄧ-ㄧ 一一一一一一一 -5";
        assert_eq!(parse_line(line), Err(Skipped::TooLong));
    }

    #[test]
    fn counts_characters_not_bytes_for_rare_characters() {
        // 𠀀（U+20000）在 UTF-8 佔 4 個位元組、UTF-16 佔 2 個單位，但只算一個字。
        let entry = parse_line("ㄏㄜ 𠀀 -7.9").unwrap();
        assert_eq!(entry.phrase, "𠀀");
        assert_eq!(entry.key.len(), 1);
    }
}
