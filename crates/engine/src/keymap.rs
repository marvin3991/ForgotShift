//! 大千（標準）鍵盤對照。

use crate::syllable::Tone;

/// 一個按鍵在注音音節裡的角色。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyRole {
    /// 聲母，編號 1 到 21。
    Initial(u8),
    /// 介音，編號 1 到 3。
    Medial(u8),
    /// 韻母，編號 1 到 13。
    Final(u8),
    /// 聲調鍵。一聲是空白鍵，由解析器依前後文判斷，不在這張表裡。
    Tone(Tone),
}

/// 依聲母編號 1 到 21 排列的按鍵：ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙ。
const INITIAL_KEYS: &str = "1qaz2wsxedcrfv5tgbyhn";
/// 依介音編號 1 到 3 排列的按鍵：ㄧㄨㄩ。
const MEDIAL_KEYS: &str = "ujm";
/// 依韻母編號 1 到 13 排列的按鍵：ㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦ。
const FINAL_KEYS: &str = "8ik,9ol.0p;/-";

/// 查詢未按 Shift 的按鍵字元在大千鍵盤上的角色。不是注音鍵就回傳 `None`。
pub fn daqian(c: char) -> Option<KeyRole> {
    match c {
        '6' => return Some(KeyRole::Tone(Tone::Second)),
        '3' => return Some(KeyRole::Tone(Tone::Third)),
        '4' => return Some(KeyRole::Tone(Tone::Fourth)),
        '7' => return Some(KeyRole::Tone(Tone::Neutral)),
        _ => {}
    }
    if let Some(i) = INITIAL_KEYS.chars().position(|k| k == c) {
        return Some(KeyRole::Initial((i + 1) as u8));
    }
    if let Some(i) = MEDIAL_KEYS.chars().position(|k| k == c) {
        return Some(KeyRole::Medial((i + 1) as u8));
    }
    if let Some(i) = FINAL_KEYS.chars().position(|k| k == c) {
        return Some(KeyRole::Final((i + 1) as u8));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syllable::{FINALS, INITIALS, MEDIALS};

    /// 整張對照表，逐鍵核對。
    #[test]
    fn matches_the_spec_table() {
        let initials = [
            ('1', 'ㄅ'),
            ('q', 'ㄆ'),
            ('a', 'ㄇ'),
            ('z', 'ㄈ'),
            ('2', 'ㄉ'),
            ('w', 'ㄊ'),
            ('s', 'ㄋ'),
            ('x', 'ㄌ'),
            ('e', 'ㄍ'),
            ('d', 'ㄎ'),
            ('c', 'ㄏ'),
            ('r', 'ㄐ'),
            ('f', 'ㄑ'),
            ('v', 'ㄒ'),
            ('5', 'ㄓ'),
            ('t', 'ㄔ'),
            ('g', 'ㄕ'),
            ('b', 'ㄖ'),
            ('y', 'ㄗ'),
            ('h', 'ㄘ'),
            ('n', 'ㄙ'),
        ];
        for (key, symbol) in initials {
            let Some(KeyRole::Initial(n)) = daqian(key) else { panic!("{key} 應該是聲母") };
            assert_eq!(INITIALS[usize::from(n) - 1], symbol, "{key}");
        }
        for (key, symbol) in [('u', 'ㄧ'), ('j', 'ㄨ'), ('m', 'ㄩ')] {
            let Some(KeyRole::Medial(n)) = daqian(key) else { panic!("{key} 應該是介音") };
            assert_eq!(MEDIALS[usize::from(n) - 1], symbol, "{key}");
        }
        let finals = [
            ('8', 'ㄚ'),
            ('i', 'ㄛ'),
            ('k', 'ㄜ'),
            (',', 'ㄝ'),
            ('9', 'ㄞ'),
            ('o', 'ㄟ'),
            ('l', 'ㄠ'),
            ('.', 'ㄡ'),
            ('0', 'ㄢ'),
            ('p', 'ㄣ'),
            (';', 'ㄤ'),
            ('/', 'ㄥ'),
            ('-', 'ㄦ'),
        ];
        for (key, symbol) in finals {
            let Some(KeyRole::Final(n)) = daqian(key) else { panic!("{key} 應該是韻母") };
            assert_eq!(FINALS[usize::from(n) - 1], symbol, "{key}");
        }
        assert_eq!(daqian('6'), Some(KeyRole::Tone(Tone::Second)));
        assert_eq!(daqian('3'), Some(KeyRole::Tone(Tone::Third)));
        assert_eq!(daqian('4'), Some(KeyRole::Tone(Tone::Fourth)));
        assert_eq!(daqian('7'), Some(KeyRole::Tone(Tone::Neutral)));
    }

    #[test]
    fn every_lowercase_letter_is_a_zhuyin_key() {
        for c in 'a'..='z' {
            assert!(daqian(c).is_some(), "{c}");
        }
    }

    #[test]
    fn keys_outside_the_table_have_no_role() {
        for c in [' ', 'A', 'Z', '?', '!', '[', ']', '\\', '\'', '`', '=', '\n', '中'] {
            assert_eq!(daqian(c), None, "{c:?}");
        }
    }

    #[test]
    fn no_key_is_assigned_twice() {
        let all: Vec<char> =
            INITIAL_KEYS.chars().chain(MEDIAL_KEYS.chars()).chain(FINAL_KEYS.chars()).chain("3467".chars()).collect();
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        // 21 個聲母、3 個介音、13 個韻母、4 個聲調鍵。
        assert_eq!(all.len(), 21 + 3 + 13 + 4);
    }
}
