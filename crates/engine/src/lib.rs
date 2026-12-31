//! ForgotShift 的判斷與選字引擎。
//!
//! 這個 crate 不呼叫任何作業系統功能，所有輸入都由呼叫端傳入，可以在任何平台單獨測試。
//!
//! 主要入口是 [`Engine::analyze`]：傳入使用者在英文模式下打出的按鍵，
//! 如果看起來是忘了切中文打出的注音亂碼，就回傳中文預覽。

pub mod analyze;
pub mod convert;
pub mod dict;
pub mod dict_format;
pub mod exclusion;
pub mod keymap;
pub mod parse;
pub mod source_data;
pub mod syllable;
pub mod userphrase;

pub use analyze::{Analysis, BLOCK_MIN_SYLLABLES, BLOCK_MIN_WORD_LEN, Engine, HINT_MIN_SYLLABLES};
pub use dict::Dictionary;
pub use parse::Key;
pub use syllable::{Syllable, Tone};
pub use userphrase::UserPhrases;
