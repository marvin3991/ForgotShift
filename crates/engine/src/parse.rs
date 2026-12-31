//! 把按鍵緩衝區切成注音音節。
//!
//! 設計時沒有寫到、由實作決定的行為：
//!
//! - 音節內的按鍵必須照「聲母、介音、韻母、聲調」的順序，每一類最多一個。
//!   順序不對就視為不是注音。這比輸入法本身嚴格，用來減少正常英文被誤認。
//! - 前面的內容不是注音時，不會讓整個緩衝區永久失效：遇到下一個空白就從空白之後重新判斷。
//!   這樣先打了一個英文字、忘記切回中文再接著打的情況才抓得到（例如 `line xu06`）。
//!   英文字和注音之間沒有空白的情況抓不到。
//! - 前面沒有還沒打完的音節時，空白鍵是一個普通的空白，原樣保留，不算音節。
//! - 段落開頭的空白、標點與數字鍵盤數字不算在段落裡，轉換時不會動到它們。

use crate::dict::Dictionary;
use crate::keymap::{KeyRole, daqian};
use crate::syllable::{Syllable, Tone};

/// 使用者打的一個按鍵，以它在英文模式下打出的字元表示。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    /// 沒有按 Shift 的按鍵：小寫字母、主鍵盤的數字與標點、空白。
    Plain(char),
    /// 按住 Shift 打出的字元，例如 `?`、`A`。
    Shifted(char),
    /// 數字鍵盤打出的字元。
    Numpad(char),
}

impl Key {
    /// 這個按鍵在英文模式下打出的字元。
    pub fn char(self) -> char {
        match self {
            Key::Plain(c) | Key::Shifted(c) | Key::Numpad(c) => c,
        }
    }
}

/// 段落裡的一個完整單位。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    /// 一個打完的音節。
    Syllable(Syllable),
    /// 不經過選字、直接輸出的字元：轉成全形的標點、數字鍵盤的數字、空白。
    Literal(char),
}

/// 緩衝區結尾一段可以當成注音的內容。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Segment {
    /// 這一段從緩衝區的第幾個按鍵開始。
    pub start: usize,
    /// 已經完整的音節與直接輸出的字元。
    pub pieces: Vec<Piece>,
    /// `pieces` 一共用掉幾個按鍵。
    pub complete_len: usize,
    /// 結尾還沒打聲調的音節所用的按鍵。是合法開頭才會留在這裡。
    pub tail: Vec<char>,
    /// 完整音節的數量。
    pub syllable_count: usize,
    /// 完整的音節裡是否至少用到一個字母鍵。
    pub has_letter: bool,
}

/// 按住 Shift 打出、要轉成全形的標點。
pub fn shifted_punctuation(c: char) -> Option<char> {
    match c {
        '?' => Some('？'),
        '!' => Some('！'),
        ':' => Some('：'),
        '<' => Some('，'),
        '>' => Some('。'),
        _ => None,
    }
}

#[derive(Default)]
struct Pending {
    initial: u8,
    medial: u8,
    final_part: u8,
    keys: Vec<char>,
    has_letter: bool,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

struct Builder {
    segment: Segment,
    pending: Pending,
}

impl Builder {
    fn starting_at(start: usize) -> Builder {
        Builder {
            segment: Segment {
                start,
                pieces: Vec::new(),
                complete_len: 0,
                tail: Vec::new(),
                syllable_count: 0,
                has_letter: false,
            },
            pending: Pending::default(),
        }
    }

    fn has_content(&self) -> bool {
        !self.segment.pieces.is_empty()
    }

    fn push_literal(&mut self, c: char) {
        self.segment.pieces.push(Piece::Literal(c));
        self.segment.complete_len += 1;
    }

    /// 用指定的聲調結束目前的音節。不是合法音節就回傳 `false`。
    fn finish_syllable(&mut self, dict: &Dictionary, tone: Tone) -> bool {
        let pending = std::mem::take(&mut self.pending);
        let Some(syllable) = Syllable::new(pending.initial, pending.medial, pending.final_part, tone) else {
            return false;
        };
        if !dict.is_valid_syllable(syllable) {
            return false;
        }
        self.segment.pieces.push(Piece::Syllable(syllable));
        // 音節的按鍵加上一個聲調鍵。
        self.segment.complete_len += pending.keys.len() + 1;
        self.segment.syllable_count += 1;
        self.segment.has_letter |= pending.has_letter;
        true
    }

    /// 把一個注音鍵加進目前的音節。順序不對或不是任何合法音節的開頭就回傳 `false`。
    fn add_component(&mut self, dict: &Dictionary, c: char, role: KeyRole) -> bool {
        let pending = &mut self.pending;
        match role {
            KeyRole::Initial(n) => {
                if !pending.is_empty() {
                    return false;
                }
                pending.initial = n;
            }
            KeyRole::Medial(n) => {
                if pending.medial != 0 || pending.final_part != 0 {
                    return false;
                }
                pending.medial = n;
            }
            KeyRole::Final(n) => {
                if pending.final_part != 0 {
                    return false;
                }
                pending.final_part = n;
            }
            KeyRole::Tone(_) => return false,
        }
        pending.keys.push(c);
        pending.has_letter |= c.is_ascii_alphabetic();
        dict.is_valid_prefix(pending.initial, pending.medial, pending.final_part)
    }

    fn finish(mut self) -> Segment {
        self.segment.tail = self.pending.keys;
        self.segment
    }
}

/// 找出緩衝區結尾可以當成注音的一段。
///
/// 緩衝區結尾不是注音（例如正在打英文），或緩衝區是空的，回傳 `None`。
/// 回傳的段落不保證達到提示門檻，音節數可能是 0。
pub fn parse(dict: &Dictionary, keys: &[Key]) -> Option<Segment> {
    let mut builder = Builder::starting_at(0);
    // 目前的內容不是注音，要等到下一個可以重新開始的位置。
    let mut broken = false;

    for (index, key) in keys.iter().copied().enumerate() {
        let restart = index + 1;
        match key {
            Key::Shifted(c) => match shifted_punctuation(c) {
                Some(_) if broken => {}
                Some(mark) => {
                    if !builder.pending.is_empty() {
                        broken = true;
                    } else if builder.has_content() {
                        builder.push_literal(mark);
                    } else {
                        builder = Builder::starting_at(restart);
                    }
                }
                // 其他按住 Shift 打的字元（包含大寫字母）：清空重算。
                None => {
                    builder = Builder::starting_at(restart);
                    broken = false;
                }
            },
            Key::Numpad(c) => {
                if broken {
                    continue;
                }
                if !builder.pending.is_empty() {
                    broken = true;
                } else if builder.has_content() {
                    builder.push_literal(c);
                } else {
                    builder = Builder::starting_at(restart);
                }
            }
            Key::Plain(' ') => {
                if broken {
                    builder = Builder::starting_at(restart);
                    broken = false;
                } else if !builder.pending.is_empty() {
                    // 空白鍵是一聲。組不出合法音節時，空白同時也是重新開始的位置。
                    if !builder.finish_syllable(dict, Tone::First) {
                        builder = Builder::starting_at(restart);
                    }
                } else if builder.has_content() {
                    builder.push_literal(' ');
                } else {
                    builder = Builder::starting_at(restart);
                }
            }
            Key::Plain(c) => match daqian(c) {
                // 不是注音鍵的字元，例如 [ ] ' = ` \：清空重算。
                None => {
                    builder = Builder::starting_at(restart);
                    broken = false;
                }
                Some(_) if broken => {}
                Some(KeyRole::Tone(tone)) => {
                    if builder.pending.is_empty() || !builder.finish_syllable(dict, tone) {
                        broken = true;
                    }
                }
                Some(role) => {
                    if !builder.add_component(dict, c, role) {
                        broken = true;
                    }
                }
            },
        }
    }

    if broken {
        return None;
    }
    let segment = builder.finish();
    if segment.pieces.is_empty() && segment.tail.is_empty() {
        return None;
    }
    Some(segment)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 小寫字母、數字、標點都當成沒按 Shift；大寫字母與 `?!:<>` 當成按住 Shift。
    pub(crate) fn typed(text: &str) -> Vec<Key> {
        text.chars()
            .map(|c| if c.is_ascii_uppercase() || "?!:<>".contains(c) { Key::Shifted(c) } else { Key::Plain(c) })
            .collect()
    }

    fn zhuyin(segment: &Segment) -> String {
        segment
            .pieces
            .iter()
            .map(|piece| match piece {
                Piece::Syllable(s) => s.to_string(),
                Piece::Literal(c) => c.to_string(),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    fn parsed(text: &str) -> Option<Segment> {
        parse(Dictionary::builtin(), &typed(text))
    }

    #[test]
    fn splits_syllables_at_tone_keys_and_spaces() {
        let segment = parsed("au/6wu0 yl3g;4").unwrap();
        assert_eq!(zhuyin(&segment), "ㄇㄧㄥˊ|ㄊㄧㄢ|ㄗㄠˇ|ㄕㄤˋ");
        assert_eq!(segment.start, 0);
        assert_eq!(segment.syllable_count, 4);
        assert_eq!(segment.complete_len, "au/6wu0 yl3g;4".len());
        assert!(segment.tail.is_empty());
        assert!(segment.has_letter);
    }

    /// 驗收用的長句，讀音為 13 個音節。
    #[test]
    fn the_long_acceptance_input_has_thirteen_syllables() {
        let segment = parsed("rup wu0 wu0 fu4cp3cl3ji3vu;3fm4ej/ m06n041j4").unwrap();
        assert_eq!(segment.syllable_count, 13);
        assert_eq!(
            zhuyin(&segment),
            "ㄐㄧㄣ|ㄊㄧㄢ|ㄊㄧㄢ|ㄑㄧˋ|ㄏㄣˇ|ㄏㄠˇ|ㄨㄛˇ|ㄒㄧㄤˇ|ㄑㄩˋ|ㄍㄨㄥ|ㄩㄢˊ|ㄙㄢˋ|ㄅㄨˋ"
        );
    }

    #[test]
    fn an_unfinished_last_syllable_is_kept_as_the_tail() {
        let segment = parsed("su3cl").unwrap();
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ");
        assert_eq!(segment.tail, vec!['c', 'l']);
        assert_eq!(segment.complete_len, 3);

        let only_tail = parsed("su").unwrap();
        assert_eq!(only_tail.syllable_count, 0);
        assert_eq!(only_tail.tail, vec!['s', 'u']);
    }

    #[test]
    fn shifted_punctuation_becomes_full_width_and_does_not_reset() {
        let segment = parsed("su35 2l4a87?").unwrap();
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ|ㄓ|ㄉㄠˋ|ㄇㄚ˙|？");
        assert_eq!(segment.syllable_count, 4);
        assert_eq!(segment.complete_len, 12);

        let middle = parsed("su3<cl3>").unwrap();
        assert_eq!(zhuyin(&middle), "ㄋㄧˇ|，|ㄏㄠˇ|。");
        assert_eq!(middle.syllable_count, 2);
    }

    #[test]
    fn other_shifted_characters_reset_the_segment() {
        // 大寫輸入的 UL 94 不會被當成注音。
        let segment = parse(
            Dictionary::builtin(),
            &[Key::Shifted('U'), Key::Shifted('L'), Key::Plain(' '), Key::Plain('9'), Key::Plain('4')],
        )
        .unwrap();
        assert_eq!(zhuyin(&segment), "ㄞˋ");
        assert_eq!(segment.start, 3);
        assert_eq!(segment.syllable_count, 1);

        // 大寫之後接著打的注音，只算大寫後面的部分。
        let after = parsed("OKsu3cl3").unwrap();
        assert_eq!(after.start, 2);
        assert_eq!(zhuyin(&after), "ㄋㄧˇ|ㄏㄠˇ");

        let symbol = parse(Dictionary::builtin(), &[Key::Plain('s'), Key::Plain('u'), Key::Shifted('#')]);
        assert_eq!(symbol, None);
    }

    #[test]
    fn numpad_digits_are_kept_and_do_not_count_as_syllables() {
        let mut keys = typed("su3");
        keys.push(Key::Numpad('3'));
        keys.push(Key::Numpad('0'));
        keys.extend(typed("ek7"));
        let segment = parse(Dictionary::builtin(), &keys).unwrap();
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ|3|0|ㄍㄜ˙");
        assert_eq!(segment.syllable_count, 2);
        assert_eq!(segment.complete_len, 8);
    }

    #[test]
    fn leading_literals_are_left_outside_the_segment() {
        let mut keys = vec![Key::Numpad('1'), Key::Plain(' '), Key::Shifted('?')];
        keys.extend(typed("su3cl3"));
        let segment = parse(Dictionary::builtin(), &keys).unwrap();
        assert_eq!(segment.start, 3);
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ|ㄏㄠˇ");
    }

    #[test]
    fn a_space_without_a_pending_syllable_is_a_plain_space() {
        // `g4 vu4` 是 2 個音節：聲調鍵後面的空白不會清空。
        let segment = parsed("g4 vu4").unwrap();
        assert_eq!(zhuyin(&segment), "ㄕˋ| |ㄒㄧˋ");
        assert_eq!(segment.syllable_count, 2);
        assert_eq!(segment.complete_len, 6);
    }

    #[test]
    fn a_space_after_a_pending_syllable_is_the_first_tone() {
        let segment = parsed("ul 94").unwrap();
        assert_eq!(zhuyin(&segment), "ㄧㄠ|ㄞˋ");
        assert_eq!(segment.syllable_count, 2);
    }

    #[test]
    fn keys_in_the_wrong_order_are_not_zhuyin() {
        // 兩個聲母、韻母後面接聲母、兩個韻母、韻母後面接介音。
        for text in ["th", "is", "ok", "ou", "the4", "hello"] {
            assert_eq!(parsed(text), None, "{text}");
        }
    }

    #[test]
    fn a_tone_key_with_nothing_before_it_is_not_zhuyin() {
        for text in ["3", "350", "su33", "4su3"] {
            assert_eq!(parsed(text), None, "{text}");
        }
    }

    #[test]
    fn combinations_that_spell_no_character_are_not_zhuyin() {
        // ㄅ 單獨不成字；ㄍㄧ、ㄅㄩ 不是國語的音節。
        for text in ["1 ", "14", "eu", "1m3"] {
            let result = parsed(text);
            assert!(result.is_none() || result.unwrap().syllable_count == 0, "{text}");
        }
    }

    #[test]
    fn parsing_restarts_after_the_next_space_when_english_comes_first() {
        let segment = parsed("line xu06xji4").unwrap();
        assert_eq!(segment.start, 5);
        assert_eq!(zhuyin(&segment), "ㄌㄧㄢˊ|ㄌㄨㄛˋ");

        // 沒有空白隔開就抓不到。
        assert_eq!(parsed("linexu06"), None);
    }

    #[test]
    fn an_invalid_first_tone_syllable_also_restarts_at_the_space() {
        // `1 ` 是 ㄅ 加一聲，不成字，所以從空白之後重來。
        let segment = parsed("1 su3cl3").unwrap();
        assert_eq!(segment.start, 2);
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ|ㄏㄠˇ");
    }

    #[test]
    fn non_zhuyin_characters_reset_the_segment() {
        let segment = parsed("abc[su3cl3").unwrap();
        assert_eq!(segment.start, 4);
        assert_eq!(zhuyin(&segment), "ㄋㄧˇ|ㄏㄠˇ");
    }

    #[test]
    fn punctuation_or_numpad_in_the_middle_of_a_syllable_breaks_it() {
        assert_eq!(parsed("su?"), None);
        let keys = [Key::Plain('s'), Key::Plain('u'), Key::Numpad('3')];
        assert_eq!(parse(Dictionary::builtin(), &keys), None);
    }

    #[test]
    fn digits_only_input_has_no_letter() {
        // 54 是 ㄓˋ，全部都是數字鍵。
        let segment = parsed("5454").unwrap();
        assert_eq!(segment.syllable_count, 2);
        assert!(!segment.has_letter);
    }

    #[test]
    fn empty_and_blank_buffers_have_no_segment() {
        assert_eq!(parsed(""), None);
        assert_eq!(parsed("   "), None);
        assert_eq!(parse(Dictionary::builtin(), &[Key::Numpad('5'), Key::Shifted('!')]), None);
    }
}
