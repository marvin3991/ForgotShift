//! 帶聲調的注音音節。
//!
//! 這個檔案同時被 `build.rs` 以 `#[path]` 引入，所以不能使用 `crate::` 路徑，
//! 也不能相依本 crate 的其他模組。

use std::fmt;

/// 聲母，依編號 1 到 21 排列。
pub const INITIALS: [char; 21] = [
    'ㄅ', 'ㄆ', 'ㄇ', 'ㄈ', 'ㄉ', 'ㄊ', 'ㄋ', 'ㄌ', 'ㄍ', 'ㄎ', 'ㄏ', 'ㄐ', 'ㄑ', 'ㄒ', 'ㄓ', 'ㄔ', 'ㄕ', 'ㄖ', 'ㄗ',
    'ㄘ', 'ㄙ',
];

/// 介音，依編號 1 到 3 排列。
pub const MEDIALS: [char; 3] = ['ㄧ', 'ㄨ', 'ㄩ'];

/// 韻母，依編號 1 到 13 排列。
pub const FINALS: [char; 13] = ['ㄚ', 'ㄛ', 'ㄜ', 'ㄝ', 'ㄞ', 'ㄟ', 'ㄠ', 'ㄡ', 'ㄢ', 'ㄣ', 'ㄤ', 'ㄥ', 'ㄦ'];

const INITIAL_SHIFT: u16 = 11;
const MEDIAL_SHIFT: u16 = 9;
const FINAL_SHIFT: u16 = 5;
const TONE_SHIFT: u16 = 2;

const INITIAL_MASK: u16 = 0b1_1111;
const MEDIAL_MASK: u16 = 0b11;
const FINAL_MASK: u16 = 0b1111;
const TONE_MASK: u16 = 0b111;
/// 編碼的最低兩個位元沒有使用，必須是 0。
const UNUSED_MASK: u16 = 0b11;

/// 聲調。數值與微軟注音造詞檔的編碼相同：一聲到四聲是 1 到 4，輕聲是 5。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Tone {
    First = 1,
    Second = 2,
    Third = 3,
    Fourth = 4,
    Neutral = 5,
}

impl Tone {
    pub fn from_number(n: u8) -> Option<Tone> {
        match n {
            1 => Some(Tone::First),
            2 => Some(Tone::Second),
            3 => Some(Tone::Third),
            4 => Some(Tone::Fourth),
            5 => Some(Tone::Neutral),
            _ => None,
        }
    }

    /// 注音符號的聲調記號。一聲沒有記號。
    pub fn mark(self) -> Option<char> {
        match self {
            Tone::First => None,
            Tone::Second => Some('ˊ'),
            Tone::Third => Some('ˇ'),
            Tone::Fourth => Some('ˋ'),
            Tone::Neutral => Some('˙'),
        }
    }

    fn from_mark(c: char) -> Option<Tone> {
        match c {
            'ˊ' => Some(Tone::Second),
            'ˇ' => Some(Tone::Third),
            'ˋ' => Some(Tone::Fourth),
            '˙' => Some(Tone::Neutral),
            _ => None,
        }
    }
}

/// 一個帶聲調的注音音節。
///
/// 內部編碼與微軟注音造詞檔相同：
/// `聲母 << 11 | 介音 << 9 | 韻母 << 5 | 聲調 << 2`，沒有的部分是 0。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Syllable(u16);

impl Syllable {
    /// 由各部分的編號組成音節。`initial`、`medial`、`final_part` 用 0 表示沒有。
    ///
    /// 編號超出範圍，或三個部分都是 0，回傳 `None`。
    pub fn new(initial: u8, medial: u8, final_part: u8, tone: Tone) -> Option<Syllable> {
        if usize::from(initial) > INITIALS.len()
            || usize::from(medial) > MEDIALS.len()
            || usize::from(final_part) > FINALS.len()
        {
            return None;
        }
        if initial == 0 && medial == 0 && final_part == 0 {
            return None;
        }
        Some(Syllable(
            (u16::from(initial) << INITIAL_SHIFT)
                | (u16::from(medial) << MEDIAL_SHIFT)
                | (u16::from(final_part) << FINAL_SHIFT)
                | ((tone as u16) << TONE_SHIFT),
        ))
    }

    /// 由 16 位元編碼還原音節。任何欄位超出範圍都回傳 `None`。
    pub fn from_code(code: u16) -> Option<Syllable> {
        if code & UNUSED_MASK != 0 {
            return None;
        }
        let initial = ((code >> INITIAL_SHIFT) & INITIAL_MASK) as u8;
        let medial = ((code >> MEDIAL_SHIFT) & MEDIAL_MASK) as u8;
        let final_part = ((code >> FINAL_SHIFT) & FINAL_MASK) as u8;
        let tone = Tone::from_number(((code >> TONE_SHIFT) & TONE_MASK) as u8)?;
        Syllable::new(initial, medial, final_part, tone)
    }

    pub fn code(self) -> u16 {
        self.0
    }

    /// 聲母編號，0 表示沒有。
    pub fn initial(self) -> u8 {
        ((self.0 >> INITIAL_SHIFT) & INITIAL_MASK) as u8
    }

    /// 介音編號，0 表示沒有。
    pub fn medial(self) -> u8 {
        ((self.0 >> MEDIAL_SHIFT) & MEDIAL_MASK) as u8
    }

    /// 韻母編號，0 表示沒有。
    pub fn final_part(self) -> u8 {
        ((self.0 >> FINAL_SHIFT) & FINAL_MASK) as u8
    }

    pub fn tone(self) -> Tone {
        // 建構時已經檢查過，這裡一定在 1 到 5 之間。
        Tone::from_number(((self.0 >> TONE_SHIFT) & TONE_MASK) as u8).unwrap_or(Tone::First)
    }

    /// 解析注音文字，例如 `ㄌㄢˇ`、`ㄅㄠ`、`ㄇㄚ˙`。輕聲記號寫在最前面或最後面都接受。
    ///
    /// 順序必須是聲母、介音、韻母，每一類最多一個。
    pub fn parse_zhuyin(text: &str) -> Option<Syllable> {
        let mut initial = 0u8;
        let mut medial = 0u8;
        let mut final_part = 0u8;
        let mut tone: Option<Tone> = None;
        let mut seen_body = false;
        let mut body_closed = false;

        for c in text.chars() {
            if let Some(t) = Tone::from_mark(c) {
                if tone.is_some() {
                    return None;
                }
                // 只有輕聲記號可以寫在最前面。
                if !seen_body && t != Tone::Neutral {
                    return None;
                }
                if seen_body {
                    body_closed = true;
                }
                tone = Some(t);
                continue;
            }
            if body_closed {
                return None;
            }
            seen_body = true;
            if let Some(i) = INITIALS.iter().position(|&x| x == c) {
                if initial != 0 || medial != 0 || final_part != 0 {
                    return None;
                }
                initial = (i + 1) as u8;
            } else if let Some(i) = MEDIALS.iter().position(|&x| x == c) {
                if medial != 0 || final_part != 0 {
                    return None;
                }
                medial = (i + 1) as u8;
            } else {
                let i = FINALS.iter().position(|&x| x == c)?;
                if final_part != 0 {
                    return None;
                }
                final_part = (i + 1) as u8;
            }
        }
        Syllable::new(initial, medial, final_part, tone.unwrap_or(Tone::First))
    }
}

impl fmt::Display for Syllable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(c) = usize::from(self.initial()).checked_sub(1).and_then(|i| INITIALS.get(i)) {
            write!(f, "{c}")?;
        }
        if let Some(c) = usize::from(self.medial()).checked_sub(1).and_then(|i| MEDIALS.get(i)) {
            write!(f, "{c}")?;
        }
        if let Some(c) = usize::from(self.final_part()).checked_sub(1).and_then(|i| FINALS.get(i)) {
            write!(f, "{c}")?;
        }
        if let Some(mark) = self.tone().mark() {
            write!(f, "{mark}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Syllable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Syllable({self} = {:#06X})", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 注音碼的四個測試值。
    #[test]
    fn encodes_the_spec_test_values() {
        for (text, code) in [("ㄖㄡˋ", 0x9110u16), ("ㄋㄧˊ", 0x3A08), ("ㄇㄠ", 0x18E4), ("ㄕㄚ", 0x8824)] {
            let s = Syllable::parse_zhuyin(text).unwrap();
            assert_eq!(s.code(), code, "{text}");
            assert_eq!(Syllable::from_code(code), Some(s));
            assert_eq!(s.to_string(), text);
        }
    }

    #[test]
    fn neutral_tone_mark_is_accepted_at_either_end() {
        let tail = Syllable::parse_zhuyin("ㄇㄚ˙").unwrap();
        let head = Syllable::parse_zhuyin("˙ㄇㄚ").unwrap();
        assert_eq!(tail, head);
        assert_eq!(tail.tone(), Tone::Neutral);
        assert_eq!(tail.to_string(), "ㄇㄚ˙");
    }

    #[test]
    fn rejects_malformed_zhuyin_text() {
        for text in ["", "ˇ", "ㄅㄆ", "ㄚㄅ", "ㄧㄧ", "ㄚㄧ", "ㄅㄚˇˋ", "ˇㄅㄚ", "ㄅㄚˇㄚ", "ba", "ㄅ a"]
        {
            assert_eq!(Syllable::parse_zhuyin(text), None, "{text:?}");
        }
    }

    #[test]
    fn rejects_out_of_range_codes() {
        // 最低兩個位元必須是 0。
        assert_eq!(Syllable::from_code(0x28E5), None);
        // 聲調 0、6、7 不存在。
        assert_eq!(Syllable::from_code(0x28E0), None);
        assert_eq!(Syllable::from_code(0x28E0 | (6 << 2)), None);
        // 聲母 22 以上不存在。
        assert_eq!(Syllable::from_code((22 << 11) | (1 << 5) | (1 << 2)), None);
        // 韻母 14、15 不存在。
        assert_eq!(Syllable::from_code((1 << 11) | (14 << 5) | (1 << 2)), None);
        // 只有聲調、沒有任何注音符號。
        assert_eq!(Syllable::from_code(1 << 2), None);
        assert_eq!(Syllable::from_code(0), None);
    }

    #[test]
    fn every_valid_combination_round_trips() {
        let mut count = 0;
        for initial in 0..=21u8 {
            for medial in 0..=3u8 {
                for final_part in 0..=13u8 {
                    for tone in 1..=5u8 {
                        let tone = Tone::from_number(tone).unwrap();
                        let Some(s) = Syllable::new(initial, medial, final_part, tone) else {
                            assert_eq!((initial, medial, final_part), (0, 0, 0));
                            continue;
                        };
                        assert_eq!(Syllable::from_code(s.code()), Some(s));
                        assert_eq!(Syllable::parse_zhuyin(&s.to_string()), Some(s));
                        count += 1;
                    }
                }
            }
        }
        // 22 × 4 × 14 種組合扣掉全空的一種，再乘上 5 個聲調。
        assert_eq!(count, (22 * 4 * 14 - 1) * 5);
    }
}
