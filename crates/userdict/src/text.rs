//! 造詞工具匯出的文字檔（手動造詞的備援來源）。
//!
//! 每一行是一個詞：先是詞，空白之後是讀音。造詞工具寫出的讀音每個音節固定四格
//! （聲母、介音、韻母、聲調），沒有的部分用全形空白補，一聲寫成 `ˉ`，音節之間隔一個空白：
//!
//! ```text
//! 貓砂  ㄇ　ㄠˉ ㄕ　ㄚˉ
//! 肉泥  ㄖ　ㄡˋ ㄋㄧ　ˊ
//! ```
//!
//! 這個版面取自第三方的說明（<https://github.com/hiiwave/IME-phonetic-importer>，MIT），
//! **還沒有用實際匯出的檔案核對**。因此解析時盡量寬鬆：全形空白一律忽略，
//! 音節之間有沒有空白、一聲有沒有寫 `ˉ`、輕聲記號寫在前面或後面都接受。
//!
//! 編碼支援 UTF-8、UTF-16（有 BOM）和 Big5。Big5 的對照表很大，這個 crate 不內建，
//! 由呼叫端提供解碼函式（Windows 上用系統的字碼頁 950）。

use forgotshift_engine::syllable::{FINALS, INITIALS, MEDIALS};
use forgotshift_engine::{Syllable, Tone};

use crate::report::{Collector, FormatError, Import, Phrase, SkipReason};
use crate::screen;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16BE_BOM: &[u8] = &[0xFE, 0xFF];
/// 寫在文字開頭的位元組順序記號，解碼後如果還在就拿掉。
const BOM_CHAR: char = '\u{FEFF}';
/// 全形空白。造詞工具用它補滿音節裡沒有的部分。
const FULLWIDTH_SPACE: char = '\u{3000}';
/// 造詞工具用來表示一聲的記號。
const FIRST_TONE_MARK: char = 'ˉ';

/// 檔案開頭判斷出來的編碼。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// 沒有 BOM，內容也不是合法的 UTF-8：當成 Big5。
    Big5,
}

/// 判斷編碼。有 BOM 就依 BOM；沒有的話，內容是合法的 UTF-8 就當 UTF-8，否則當 Big5。
///
/// 沒有 BOM 的 UTF-16 不支援，會被當成 Big5，解不出任何詞。
pub fn detect_encoding(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(UTF8_BOM) {
        Encoding::Utf8
    } else if bytes.starts_with(UTF16LE_BOM) {
        Encoding::Utf16Le
    } else if bytes.starts_with(UTF16BE_BOM) {
        Encoding::Utf16Be
    } else if std::str::from_utf8(bytes).is_ok() {
        Encoding::Utf8
    } else {
        Encoding::Big5
    }
}

/// 把檔案內容解成文字。`decode_big5` 在內容是 Big5 時才會被呼叫，解不出來時回傳 `None`。
pub fn decode(bytes: &[u8], decode_big5: &dyn Fn(&[u8]) -> Option<String>) -> Result<String, FormatError> {
    let text = match detect_encoding(bytes) {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Utf16Le => decode_utf16(bytes, u16::from_le_bytes),
        Encoding::Utf16Be => decode_utf16(bytes, u16::from_be_bytes),
        Encoding::Big5 => decode_big5(bytes).ok_or(FormatError::UnsupportedEncoding)?,
    };
    // 文字檔不會有 NUL。有的話多半是選錯檔案（例如二進位檔）。
    if text.contains('\0') {
        return Err(FormatError::NotText);
    }
    Ok(text.strip_prefix(BOM_CHAR).map(str::to_owned).unwrap_or(text))
}

/// 解 UTF-16。不成對的代理字元換成替代字元，結尾多出來的單一位元組忽略。
fn decode_utf16(bytes: &[u8], to_unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|&pair| to_unit(pair));
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// 解析檔案內容：先判斷編碼，再逐行解析。
pub fn parse_bytes(bytes: &[u8], decode_big5: &dyn Fn(&[u8]) -> Option<String>) -> Result<Import, FormatError> {
    Ok(parse(&decode(bytes, decode_big5)?))
}

/// 逐行解析已經解碼的文字。空白行不算一筆。
pub fn parse(text: &str) -> Import {
    let mut collector = Collector::default();
    for line in text.lines() {
        let line = line.trim_matches(|c: char| c.is_whitespace() || c == BOM_CHAR);
        if line.is_empty() {
            continue;
        }
        collector.push(parse_line(line));
    }
    collector.finish()
}

fn parse_line(line: &str) -> Result<Phrase, SkipReason> {
    let (phrase, reading) = line.split_once(char::is_whitespace).ok_or(SkipReason::Malformed)?;
    if reading.trim().is_empty() {
        return Err(SkipReason::Malformed);
    }
    screen::from_reading(phrase, parse_reading(reading))
}

/// 一個還沒結束的音節。
#[derive(Default)]
struct Pending {
    initial: u8,
    medial: u8,
    final_part: u8,
    /// 輕聲記號寫在音節前面。
    leading_neutral: bool,
}

impl Pending {
    fn has_body(&self) -> bool {
        self.initial != 0 || self.medial != 0 || self.final_part != 0
    }

    /// 結束目前的音節。沒有明確的聲調時，前面有輕聲記號就是輕聲，否則是一聲。
    fn finish(&mut self, tone: Option<Tone>) -> Option<Syllable> {
        let tone = tone.unwrap_or(if self.leading_neutral { Tone::Neutral } else { Tone::First });
        let syllable = Syllable::new(self.initial, self.medial, self.final_part, tone);
        *self = Pending::default();
        syllable
    }
}

fn tone_of(mark: char) -> Option<Tone> {
    match mark {
        FIRST_TONE_MARK => Some(Tone::First),
        'ˊ' => Some(Tone::Second),
        'ˇ' => Some(Tone::Third),
        'ˋ' => Some(Tone::Fourth),
        '˙' => Some(Tone::Neutral),
        _ => None,
    }
}

fn number_in(table: &[char], c: char) -> Option<u8> {
    table.iter().position(|&x| x == c).and_then(|i| u8::try_from(i + 1).ok())
}

/// 把讀音文字切成音節。出現注音符號、聲調記號和空白以外的字元，或聲調記號沒有對應的音節時，回傳 `None`。
///
/// 音節在這些地方結束：聲調記號、空白，以及下一個符號不能接在目前的音節後面
/// （音節內的順序一定是聲母、介音、韻母）。
fn parse_reading(text: &str) -> Option<Vec<Syllable>> {
    let mut syllables = Vec::new();
    let mut pending = Pending::default();

    for c in text.chars() {
        if c == FULLWIDTH_SPACE {
            continue;
        }
        if c.is_whitespace() {
            if pending.has_body() {
                syllables.push(pending.finish(None)?);
            }
            continue;
        }
        if let Some(tone) = tone_of(c) {
            if pending.has_body() {
                // 前面已經寫了輕聲記號，後面又寫聲調，互相矛盾。
                if pending.leading_neutral {
                    return None;
                }
                syllables.push(pending.finish(Some(tone))?);
            } else if tone == Tone::Neutral && !pending.leading_neutral {
                pending.leading_neutral = true;
            } else {
                return None;
            }
            continue;
        }
        if let Some(initial) = number_in(&INITIALS, c) {
            if pending.has_body() {
                syllables.push(pending.finish(None)?);
            }
            pending.initial = initial;
        } else if let Some(medial) = number_in(&MEDIALS, c) {
            if pending.medial != 0 || pending.final_part != 0 {
                syllables.push(pending.finish(None)?);
            }
            pending.medial = medial;
        } else {
            // 不是注音符號、聲調記號或空白：整串讀音不合法。
            let final_part = number_in(&FINALS, c)?;
            if pending.final_part != 0 {
                syllables.push(pending.finish(None)?);
            }
            pending.final_part = final_part;
        }
    }

    if pending.has_body() {
        syllables.push(pending.finish(None)?);
    } else if pending.leading_neutral {
        return None;
    }
    Some(syllables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{export_line, utf16le_with_bom};

    fn no_big5(_: &[u8]) -> Option<String> {
        None
    }

    fn readings(text: &str) -> Option<Vec<String>> {
        parse_reading(text).map(|syllables| syllables.iter().map(ToString::to_string).collect())
    }

    fn texts(import: &Import) -> Vec<&str> {
        import.phrases.iter().map(|p| p.text.as_str()).collect()
    }

    #[test]
    fn fixture_lines_use_the_fixed_four_cell_layout() {
        assert_eq!(export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]), "貓砂  ㄇ\u{3000}ㄠˉ ㄕ\u{3000}ㄚˉ");
        assert_eq!(export_line("一", &["ㄧ"]), "一  \u{3000}ㄧ\u{3000}ˉ");
        assert_eq!(export_line("小確幸", &["ㄒㄧㄠˇ", "ㄑㄩㄝˋ", "ㄒㄧㄥˋ"]), "小確幸  ㄒㄧㄠˇ ㄑㄩㄝˋ ㄒㄧㄥˋ");
    }

    #[test]
    fn reads_the_fixed_four_cell_layout() {
        // 取自第三方說明的範例：每個音節四格，一聲寫成「ˉ」。
        assert_eq!(readings("ㄒㄧㄠˇ ㄑㄩㄝˋ ㄒㄧㄥˋ").unwrap(), ["ㄒㄧㄠˇ", "ㄑㄩㄝˋ", "ㄒㄧㄥˋ"]);
        assert_eq!(readings("ㄍㄨㄛˋ \u{3000}ㄩ\u{3000}ˋ").unwrap(), ["ㄍㄨㄛˋ", "ㄩˋ"]);
        assert_eq!(readings("ㄊㄨㄥˊ ㄌㄧ\u{3000}ˇ ㄒㄧㄣˉ").unwrap(), ["ㄊㄨㄥˊ", "ㄌㄧˇ", "ㄒㄧㄣ"]);
        assert_eq!(
            readings("\u{3000}ㄧ\u{3000}ˇ ㄓ\u{3000}\u{3000}ˉ \u{3000}ㄩㄥˋ ㄏㄨㄛˇ").unwrap(),
            ["ㄧˇ", "ㄓ", "ㄩㄥˋ", "ㄏㄨㄛˇ"]
        );
    }

    #[test]
    fn reads_compact_readings_too() {
        assert_eq!(readings("ㄌㄢˇㄖㄣˊ").unwrap(), ["ㄌㄢˇ", "ㄖㄣˊ"]);
        // 一聲沒有記號：靠空白或下一個聲母分開。
        assert_eq!(readings("ㄇㄠ ㄕㄚ").unwrap(), ["ㄇㄠ", "ㄕㄚ"]);
        assert_eq!(readings("ㄇㄠㄕㄚ").unwrap(), ["ㄇㄠ", "ㄕㄚ"]);
        assert_eq!(readings("ㄌㄢˇ\tㄖㄣˊ\tㄅㄠ").unwrap(), ["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"]);
        // 輕聲記號寫在前面或後面。
        assert_eq!(readings("ㄇㄚ ˙ㄇㄚ").unwrap(), ["ㄇㄚ", "ㄇㄚ˙"]);
        assert_eq!(readings("ㄇㄚ ㄇㄚ˙").unwrap(), ["ㄇㄚ", "ㄇㄚ˙"]);
    }

    #[test]
    fn splits_before_a_symbol_that_cannot_continue_the_syllable() {
        // 韻母後面接介音或韻母：一定是新的音節。
        assert_eq!(readings("ㄢㄧ").unwrap(), ["ㄢ", "ㄧ"]);
        assert_eq!(readings("ㄚㄚ").unwrap(), ["ㄚ", "ㄚ"]);
        assert_eq!(readings("ㄧㄧ").unwrap(), ["ㄧ", "ㄧ"]);
        // 介音加韻母可以是一個音節，就當成一個：要分開必須寫空白。
        assert_eq!(readings("ㄧㄢ").unwrap(), ["ㄧㄢ"]);
        assert_eq!(readings("ㄧ ㄢ").unwrap(), ["ㄧ", "ㄢ"]);
    }

    #[test]
    fn rejects_readings_that_are_not_zhuyin() {
        for text in
            ["mao1 sha1", "ㄖㄡˋ ni", "ㄖㄡˋ,ㄋㄧˊ", "ˇ", "ˋㄖㄡ", "ㄖㄡˋˋ", "˙", "˙˙ㄇㄚ", "˙ㄇㄚˇ", "ㄇㄚ ˙", "貓砂"]
        {
            assert_eq!(readings(text), None, "{text:?}");
        }
        assert_eq!(readings("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn parses_lines_and_reports_skips() {
        let text = [
            export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]),
            String::new(),
            export_line("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"]),
            "   ".to_owned(),
            "只有詞沒有讀音".to_owned(),
            "貓砂 mao1 sha1".to_owned(),
            export_line("肉", &["ㄖㄡˋ"]),
            "懶人包 ㄌㄢˇ ㄖㄣˊ".to_owned(),
            "A4紙 ㄟ ㄙˋ ㄓˇ".to_owned(),
            export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]),
            "懶人包\tㄌㄢˇㄖㄣˊㄅㄠ".to_owned(),
        ]
        .join("\r\n");

        let import = parse(&text);
        assert_eq!(texts(&import), ["貓砂", "肉泥", "懶人包"]);
        assert_eq!(import.records, 9);
        assert_eq!(
            import.skipped.iter().collect::<Vec<_>>(),
            [
                (SkipReason::TooShort, 1),
                (SkipReason::NotChinese, 1),
                (SkipReason::LengthMismatch, 1),
                (SkipReason::BadReading, 1),
                (SkipReason::Malformed, 1),
                (SkipReason::Duplicate, 1),
            ]
        );
    }

    #[test]
    fn empty_text_has_no_records() {
        assert_eq!(parse(""), Import::default());
        assert_eq!(parse("\r\n\r\n  \n"), Import::default());
    }

    #[test]
    fn detects_encodings() {
        assert_eq!(detect_encoding(b""), Encoding::Utf8);
        assert_eq!(detect_encoding("貓砂".as_bytes()), Encoding::Utf8);
        assert_eq!(detect_encoding(&[0xEF, 0xBB, 0xBF, b'a']), Encoding::Utf8);
        assert_eq!(detect_encoding(&[0xFF, 0xFE, 0x93, 0x8C]), Encoding::Utf16Le);
        assert_eq!(detect_encoding(&[0xFE, 0xFF, 0x8C, 0x93]), Encoding::Utf16Be);
        // 「貓砂」的 Big5 編碼不是合法的 UTF-8。
        assert_eq!(detect_encoding(&[0xBF, 0xDF, 0xAC, 0xE2]), Encoding::Big5);
    }

    #[test]
    fn decodes_utf16_little_endian_with_bom() {
        let lines = [export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]), export_line("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])];
        let import = parse_bytes(&utf16le_with_bom(&lines), &no_big5).unwrap();
        assert_eq!(texts(&import), ["貓砂", "肉泥"]);
        assert_eq!(import.records, 2);
    }

    #[test]
    fn decodes_utf16_big_endian_with_bom() {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]).encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(texts(&parse_bytes(&bytes, &no_big5).unwrap()), ["貓砂"]);
    }

    #[test]
    fn decodes_utf8_with_and_without_bom() {
        let line = export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]);
        assert_eq!(texts(&parse_bytes(line.as_bytes(), &no_big5).unwrap()), ["貓砂"]);
        let mut with_bom = UTF8_BOM.to_vec();
        with_bom.extend_from_slice(line.as_bytes());
        assert_eq!(texts(&parse_bytes(&with_bom, &no_big5).unwrap()), ["貓砂"]);
    }

    #[test]
    fn asks_the_caller_to_decode_big5() {
        // 這裡不驗證 Big5 對照表（由 Windows 那一層負責），只驗證有把原始位元組交給呼叫端。
        let big5 = [0xBFu8, 0xDF, 0xAC, 0xE2];
        let decoder = |bytes: &[u8]| {
            assert_eq!(bytes, big5);
            Some(export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"]))
        };
        assert_eq!(texts(&parse_bytes(&big5, &decoder).unwrap()), ["貓砂"]);
        assert_eq!(parse_bytes(&big5, &no_big5), Err(FormatError::UnsupportedEncoding));
    }

    #[test]
    fn rejects_binary_content() {
        // 手動造詞的二進位檔被當成文字檔選進來。
        let upt = crate::fixture::upt_file(&[crate::fixture::Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
        assert_eq!(parse_bytes(&upt, &|_| Some("\0\0".to_owned())), Err(FormatError::NotText));
        assert_eq!(parse_bytes(b"abc\0def", &no_big5), Err(FormatError::NotText));
    }

    #[test]
    fn damaged_utf16_does_not_panic() {
        // 結尾多一個位元組，中間有不成對的代理字元。
        let mut bytes = utf16le_with_bom(&[export_line("貓砂", &["ㄇㄠ", "ㄕㄚ"])]);
        bytes.extend_from_slice(&[0x00, 0xD8, 0x41]);
        let import = parse_bytes(&bytes, &no_big5).unwrap();
        assert_eq!(texts(&import), ["貓砂"]);
        assert_eq!(import.skipped.get(SkipReason::Malformed), 1);
    }
}
