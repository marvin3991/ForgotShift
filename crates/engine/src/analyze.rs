//! 判斷按鍵緩衝區是不是忘了切中文打出的亂碼，並產生中文預覽。

use crate::convert::convert;
use crate::dict::Dictionary;
use crate::exclusion::is_all_english;
use crate::parse::{Key, Piece, Segment, parse};
use crate::syllable::Syllable;
use crate::userphrase::UserPhrases;

/// 顯示提示需要的完整音節數。
pub const HINT_MIN_SYLLABLES: usize = 2;
/// 擋 Enter 需要的完整音節數。
pub const BLOCK_MIN_SYLLABLES: usize = 3;
/// 擋 Enter 時，轉換結果至少要有一個這麼多字的詞。
pub const BLOCK_MIN_WORD_LEN: usize = 2;

/// 一段達到提示門檻的亂碼。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Analysis {
    /// 這一段從緩衝區的第幾個按鍵開始。前面的按鍵轉換時不會動。
    pub start: usize,
    /// 會被換成中文的原文，不含結尾還沒打完的音節。
    pub raw: String,
    /// 結尾還沒打聲調的音節所用的按鍵，轉換後要重新送給輸入法。
    pub tail: String,
    /// 中文預覽，包含轉成全形的標點與原樣保留的數字。
    pub preview: String,
    /// 完整音節的數量。
    pub syllable_count: usize,
    /// 是否達到擋 Enter 的音節數與詞長門檻。
    /// 擋 Enter 另外還要提示已經顯示在畫面上，那一項由狀態機判斷。
    pub meets_block_threshold: bool,
}

impl Analysis {
    /// 轉換時要從畫面上刪掉幾個字元：原文加上結尾還沒打完的按鍵。
    pub fn replaced_len(&self) -> usize {
        self.raw.chars().count() + self.tail.chars().count()
    }

    /// 用來比對不提示清單的原文：去掉結尾的空白。
    pub fn suppression_key(&self) -> &str {
        self.raw.trim_end_matches(' ')
    }
}

/// [`Engine::describe`] 對一段按鍵的結論。
enum Described {
    /// 達到提示門檻。`start` 是相對於交給 `parse` 的那一段按鍵。
    Hint(Analysis),
    /// 不提示：沒有達到門檻、是英文，或在不提示清單裡。
    Nothing,
    /// 有音節選不出字。
    Unspellable,
}

/// 判斷與選字引擎。
#[derive(Clone, Debug)]
pub struct Engine<'d> {
    dict: &'d Dictionary,
    user: UserPhrases,
}

impl Engine<'static> {
    /// 使用內建詞庫、沒有任何使用者造詞的引擎。
    pub fn with_builtin_dictionary() -> Engine<'static> {
        Engine::new(Dictionary::builtin(), UserPhrases::new())
    }
}

impl<'d> Engine<'d> {
    pub fn new(dict: &'d Dictionary, user: UserPhrases) -> Engine<'d> {
        Engine { dict, user }
    }

    /// 換掉使用者的詞，例如重新讀取造詞檔之後。
    pub fn set_user_phrases(&mut self, user: UserPhrases) {
        self.user = user;
    }

    pub fn user_phrases(&self) -> &UserPhrases {
        &self.user
    }

    /// 分析按鍵緩衝區。達到提示門檻才會回傳結果。
    ///
    /// `is_suppressed` 用來查「不提示清單」，傳入的是去掉結尾空白的原文。
    pub fn analyze(&self, keys: &[Key], is_suppressed: &dyn Fn(&str) -> bool) -> Option<Analysis> {
        let mut offset = 0;
        loop {
            let rest = keys.get(offset..)?;
            let segment = parse(self.dict, rest)?;
            match self.describe(rest, &segment, is_suppressed) {
                Described::Hint(mut analysis) => {
                    analysis.start += offset;
                    return Some(analysis);
                }
                Described::Nothing => return None,
                Described::Unspellable => {
                    // 有音節選不出字：它只出現在某幾個多字詞裡，這裡前後湊不成那些詞。
                    // 和遇到不合法的音節一樣處理，從下一個空白之後重新判斷，
                    // 不讓整個緩衝區永久失效（見 `parse` 的說明）。
                    let after_start = rest.get(segment.start..)?;
                    let space = after_start.iter().position(|key| key.char() == ' ')?;
                    offset += segment.start + space + 1;
                }
            }
        }
    }

    /// 替 `parse` 切出來的一段產生預覽。`keys` 是交給 `parse` 的那一段按鍵。
    fn describe(&self, keys: &[Key], segment: &Segment, is_suppressed: &dyn Fn(&str) -> bool) -> Described {
        if segment.syllable_count < HINT_MIN_SYLLABLES || !segment.has_letter {
            return Described::Nothing;
        }

        let complete_end = segment.start + segment.complete_len;
        let Some(complete) = keys.get(segment.start..complete_end) else { return Described::Nothing };
        let raw: String = complete.iter().map(|k| k.char()).collect();
        let suppression_key = raw.trim_end_matches(' ');
        if is_all_english(suppression_key) || is_suppressed(suppression_key) {
            return Described::Nothing;
        }

        let mut preview = String::new();
        let mut has_long_word = false;
        let mut run: Vec<Syllable> = Vec::new();
        // 詞不會跨過標點、數字或空白，所以每一串連續的音節各自選字。
        let mut flush = |run: &mut Vec<Syllable>, preview: &mut String| -> Option<()> {
            if !run.is_empty() {
                let conversion = convert(self.dict, &self.user, run)?;
                has_long_word |= conversion.has_word_of_len(BLOCK_MIN_WORD_LEN);
                preview.push_str(&conversion.text());
                run.clear();
            }
            Some(())
        };
        for piece in &segment.pieces {
            match piece {
                Piece::Syllable(syllable) => run.push(*syllable),
                Piece::Literal(c) => {
                    if flush(&mut run, &mut preview).is_none() {
                        return Described::Unspellable;
                    }
                    preview.push(*c);
                }
            }
        }
        if flush(&mut run, &mut preview).is_none() {
            return Described::Unspellable;
        }

        Described::Hint(Analysis {
            start: segment.start,
            raw,
            tail: segment.tail.iter().collect(),
            preview,
            syllable_count: segment.syllable_count,
            meets_block_threshold: segment.syllable_count >= BLOCK_MIN_SYLLABLES && has_long_word,
        })
    }
}
