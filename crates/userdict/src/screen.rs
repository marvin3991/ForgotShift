//! 篩選一筆記錄：只收 2 到 9 個字的中文詞，讀音數和字數必須相同。

use forgotshift_engine::Syllable;
use forgotshift_engine::source_data::is_chinese_character;
use forgotshift_engine::userphrase::{MAX_USER_PHRASE_LEN, MIN_USER_PHRASE_LEN};

use crate::report::{Phrase, SkipReason};

/// 檢查詞的文字，通過時回傳字數。
pub(crate) fn check_text(text: &str) -> Result<usize, SkipReason> {
    let chars = text.chars().count();
    if chars < MIN_USER_PHRASE_LEN {
        return Err(SkipReason::TooShort);
    }
    if chars > MAX_USER_PHRASE_LEN {
        return Err(SkipReason::TooLong);
    }
    if !text.chars().all(is_chinese_character) {
        return Err(SkipReason::NotChinese);
    }
    Ok(chars)
}

/// 篩選二進位檔的一筆記錄。`units` 是 UTF-16 的字元單位，`codes` 是微軟注音的注音碼。
pub(crate) fn from_binary(units: &[u16], codes: &[u32]) -> Result<Phrase, SkipReason> {
    // 不成對的代理字元不是任何文字，歸類為「不是中文字」。字數先用單位數估計，才能回報最貼切的原因。
    let Ok(text) = String::from_utf16(units) else {
        return Err(match units.len() {
            n if n < MIN_USER_PHRASE_LEN => SkipReason::TooShort,
            _ => SkipReason::NotChinese,
        });
    };
    let chars = check_text(&text)?;
    if codes.len() != chars {
        return Err(SkipReason::LengthMismatch);
    }
    let reading = codes.iter().map(|&code| decode_code(code)).collect::<Option<Vec<_>>>();
    let reading = reading.ok_or(SkipReason::BadReading)?;
    Ok(Phrase { text, reading })
}

/// 篩選已經解析成音節的一筆記錄（文字檔用）。
pub(crate) fn from_reading(text: &str, reading: Option<Vec<Syllable>>) -> Result<Phrase, SkipReason> {
    let chars = check_text(text)?;
    let reading = reading.ok_or(SkipReason::BadReading)?;
    if reading.len() != chars {
        return Err(SkipReason::LengthMismatch);
    }
    Ok(Phrase { text: text.to_owned(), reading })
}

/// 微軟注音的注音碼是 u32，內容和 [`Syllable`] 的 16 位元編碼相同，高 16 位元必須是 0。
fn decode_code(code: u32) -> Option<Syllable> {
    Syllable::from_code(u16::try_from(code).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn codes(reading: &[&str]) -> Vec<u32> {
        reading.iter().map(|r| u32::from(Syllable::parse_zhuyin(r).unwrap().code())).collect()
    }

    #[test]
    fn accepts_a_two_character_phrase_with_the_spec_codes() {
        // 注音碼的測試值：貓 0x18E4、砂 0x8824。
        let phrase = from_binary(&units("貓砂"), &[0x18E4, 0x8824]).unwrap();
        assert_eq!(phrase.text, "貓砂");
        assert_eq!(phrase.reading.iter().map(ToString::to_string).collect::<Vec<_>>(), ["ㄇㄠ", "ㄕㄚ"]);
    }

    #[test]
    fn accepts_two_to_nine_characters_only() {
        assert_eq!(from_binary(&units("刀"), &codes(&["ㄖㄡˋ"])), Err(SkipReason::TooShort));
        assert_eq!(from_binary(&[], &[]), Err(SkipReason::TooShort));
        let nine = "一".repeat(9);
        assert!(from_binary(&units(&nine), &codes(&["ㄧ"; 9])).is_ok());
        let ten = "一".repeat(10);
        assert_eq!(from_binary(&units(&ten), &codes(&["ㄧ"; 10])), Err(SkipReason::TooLong));
    }

    #[test]
    fn rejects_anything_that_is_not_a_chinese_character() {
        for text in ["A4紙", "貓砂!", "ㄇㄠ", "ˊˇ", "貓 砂", "ＡＢ"] {
            let n = text.chars().count();
            assert_eq!(from_binary(&units(text), &codes(&vec!["ㄧ"; n])), Err(SkipReason::NotChinese), "{text}");
        }
    }

    #[test]
    fn reports_the_reason_in_a_fixed_order() {
        // 又短又不是中文：先回報太短。
        assert_eq!(from_binary(&units("A"), &[0x0008]), Err(SkipReason::TooShort));
        // 不是中文、注音碼也不合法（只有聲調）：回報不是中文。
        assert_eq!(from_binary(&units("ˊˇ"), &[0x0008, 0x000C]), Err(SkipReason::NotChinese));
        // 是中文但讀音數不同：回報數量不同，即使注音碼也不合法。
        assert_eq!(from_binary(&units("貓砂"), &[0x0008]), Err(SkipReason::LengthMismatch));
        assert_eq!(from_binary(&units("貓砂"), &[0x18E4, 0x8824, 0x8824]), Err(SkipReason::LengthMismatch));
        // 數量對了才檢查注音碼。
        assert_eq!(from_binary(&units("貓砂"), &[0x18E4, 0x0008]), Err(SkipReason::BadReading));
    }

    #[test]
    fn rejects_codes_that_are_not_syllables() {
        for bad in [0x0000_0000u32, 0x0001_A0AC, 0xFFFF_FFFF, 0x0000_A0AD, 0x0000_A0A0, 0x0000_0004] {
            assert_eq!(from_binary(&units("貓砂"), &[0x18E4, bad]), Err(SkipReason::BadReading), "{bad:#010X}");
        }
    }

    #[test]
    fn unpaired_surrogates_are_not_chinese() {
        assert_eq!(from_binary(&[0xD800, 0x8C93], &[0x18E4, 0x8824]), Err(SkipReason::NotChinese));
        assert_eq!(from_binary(&[0xDC00], &[0x18E4]), Err(SkipReason::TooShort));
    }

    #[test]
    fn a_rare_character_counts_as_one_character() {
        // 𠀀（U+20000）在 UTF-16 佔兩個單位，但只算一個字，所以兩個字配兩個讀音才對。
        let text = "𠀀盒";
        assert_eq!(units(text).len(), 3);
        assert!(from_binary(&units(text), &[0x18E4, 0x8824]).is_ok());
        assert_eq!(from_binary(&units(text), &[0x18E4, 0x8824, 0x8824]), Err(SkipReason::LengthMismatch));
    }

    #[test]
    fn screens_parsed_readings_for_text_files() {
        let reading = |parts: &[&str]| Some(parts.iter().map(|p| Syllable::parse_zhuyin(p).unwrap()).collect());
        assert!(from_reading("肉泥", reading(&["ㄖㄡˋ", "ㄋㄧˊ"])).is_ok());
        assert_eq!(from_reading("肉泥", None), Err(SkipReason::BadReading));
        assert_eq!(from_reading("肉泥", reading(&["ㄖㄡˋ"])), Err(SkipReason::LengthMismatch));
        assert_eq!(from_reading("刀", reading(&["ㄖㄡˋ"])), Err(SkipReason::TooShort));
        assert_eq!(from_reading("刀mo", reading(&["ㄖㄡˋ", "ㄋㄧˊ"])), Err(SkipReason::NotChinese));
    }
}
