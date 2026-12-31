//! 把解析出來的造詞放進引擎用的 [`UserPhrases`]。
//!
//! 這個 crate 只接受位元組，不碰磁碟。從磁碟讀檔由 app 負責，
//! 讀到的內容交給 [`crate::upt::parse`]、[`crate::hftl::parse`] 或這裡的 [`parse_exported`]。

use forgotshift_engine::UserPhrases;

use crate::report::{FormatError, Import};
use crate::{text, upt};

/// 手動造詞檔的檔名。
pub const MANUAL_FILE_NAME: &str = "TCEUDP.UPT";
/// 自動學習詞檔的檔名。
pub const LEARNED_FILE_NAME: &str = "TCHFTL.DAT";

/// 解析使用者自己選的匯出檔。
///
/// 通常是造詞工具匯出的文字檔。如果使用者選的其實是 `TCEUDP.UPT` 本身，就照二進位格式讀。
/// `decode_big5` 在文字檔是 Big5 時才會被呼叫。
pub fn parse_exported(bytes: &[u8], decode_big5: &dyn Fn(&[u8]) -> Option<String>) -> Result<Import, FormatError> {
    if bytes.starts_with(upt::MAGIC) {
        return upt::parse(bytes);
    }
    text::parse_bytes(bytes, decode_big5)
}

/// 把一個來源放進 [`UserPhrases`] 的結果。`added + not_added` 等於那個來源的詞數。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Applied {
    pub added: usize,
    /// 沒有加入的詞數：同一個詞和讀音已經從別的來源加過。
    pub not_added: usize,
}

/// 把手動造詞加入。同音的詞都會保留，選字時再決定用哪一個。
pub fn add_manual(user: &mut UserPhrases, import: &Import) -> Applied {
    apply(import, |phrase| user.add_manual(&phrase.reading, &phrase.text))
}

/// 把自動學習的詞加入。
pub fn add_learned(user: &mut UserPhrases, import: &Import) -> Applied {
    apply(import, |phrase| user.add_learned(&phrase.reading, &phrase.text))
}

fn apply(import: &Import, mut add: impl FnMut(&crate::report::Phrase) -> bool) -> Applied {
    let added = import.phrases.iter().filter(|phrase| add(phrase)).count();
    Applied { added, not_added: import.phrases.len() - added }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Record, export_line, upt_file, utf16le_with_bom};
    use crate::report::Phrase;
    use forgotshift_engine::Syllable;

    fn no_big5(_: &[u8]) -> Option<String> {
        None
    }

    fn reading(parts: &[&str]) -> Vec<Syllable> {
        parts.iter().map(|p| Syllable::parse_zhuyin(p).unwrap()).collect()
    }

    #[test]
    fn an_exported_text_file_is_parsed_as_text() {
        let bytes = utf16le_with_bom(&[export_line("懶人包", &["ㄌㄢˇ", "ㄖㄣˊ", "ㄅㄠ"])]);
        let import = parse_exported(&bytes, &no_big5).unwrap();
        assert_eq!(import.phrases.len(), 1);
        assert_eq!(import.phrases[0].text, "懶人包");
    }

    #[test]
    fn a_binary_phrase_file_picked_as_the_export_is_read_as_binary() {
        let records = [Record::new("貓砂", &["ㄇㄠ", "ㄕㄚ"]), Record::new("肉泥", &["ㄖㄡˋ", "ㄋㄧˊ"])];
        assert_eq!(parse_exported(&upt_file(&records), &no_big5).unwrap().phrases.len(), 2);
    }

    #[test]
    fn an_empty_export_is_valid_and_has_no_phrases() {
        assert_eq!(parse_exported(&[], &no_big5).unwrap(), Import::default());
    }

    #[test]
    fn manual_phrases_from_two_sources_are_merged_without_repeats() {
        let first = Import {
            phrases: vec![Phrase { text: "貓砂".into(), reading: reading(&["ㄇㄠ", "ㄕㄚ"]) }],
            records: 1,
            ..Import::default()
        };
        let second = Import {
            phrases: vec![
                Phrase { text: "貓砂".into(), reading: reading(&["ㄇㄠ", "ㄕㄚ"]) },
                Phrase { text: "貓沙".into(), reading: reading(&["ㄇㄠ", "ㄕㄚ"]) },
                Phrase { text: "肉泥".into(), reading: reading(&["ㄖㄡˋ", "ㄋㄧˊ"]) },
            ],
            records: 3,
            ..Import::default()
        };

        let mut user = UserPhrases::new();
        assert_eq!(add_manual(&mut user, &first), Applied { added: 1, not_added: 0 });
        assert_eq!(add_manual(&mut user, &second), Applied { added: 2, not_added: 1 });
        assert_eq!(user.manual(&reading(&["ㄇㄠ", "ㄕㄚ"])), ["貓砂".to_owned(), "貓沙".to_owned()]);
        assert_eq!(user.manual(&reading(&["ㄖㄡˋ", "ㄋㄧˊ"])), ["肉泥".to_owned()]);
        assert_eq!(user.manual_count(), 3);
    }

    #[test]
    fn learned_phrases_can_share_a_reading() {
        let import = Import {
            phrases: vec![
                Phrase { text: "肉泥".into(), reading: reading(&["ㄖㄡˋ", "ㄋㄧˊ"]) },
                Phrase { text: "肉尼".into(), reading: reading(&["ㄖㄡˋ", "ㄋㄧˊ"]) },
            ],
            records: 2,
            ..Import::default()
        };
        let mut user = UserPhrases::new();
        assert_eq!(add_learned(&mut user, &import), Applied { added: 2, not_added: 0 });
        assert_eq!(add_learned(&mut user, &import), Applied { added: 0, not_added: 2 });
        assert_eq!(user.learned_count(), 2);
        assert_eq!(user.manual_count(), 0);
    }
}
