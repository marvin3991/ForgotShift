//! 和其他程式打交道的部分：
//! 目前的視窗與輸入欄位、輸入法狀態、游標位置、密碼欄判斷，以及送出按鍵。
//!
//! 所有跨程式查詢都要有時限。這裡的做法分兩種：
//!
//! - 送訊息給別的程式（查詢或設定輸入法）一律用有逾時的送法，上限 [`timing::QUERY_TIMEOUT_MS`]。
//! - 透過協助工具介面查游標位置和密碼欄，系統沒有提供逾時參數，所以放在專用的執行緒上做，
//!   呼叫端最多等 [`timing::PROBE_TIMEOUT_MS`]，等不到就先回報逾時；晚到的答覆之後仍會交給呼叫端。
//!
//! 除了 [`timing`]，其餘只在 Windows 上編譯。

pub mod timing;

#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::codepage::decode_big5;
#[cfg(windows)]
pub use win::focus::{Focus, is_fullscreen, process_file_name};
#[cfg(windows)]
pub use win::ime::{
    ImeReading, Keyboard, activate_layout, input_mode, is_english_layout, keyboard, keyboard_layout, read_ime,
    switch_to_chinese, switch_to_english,
};
#[cfg(windows)]
pub use win::inject::{Replaced, modifiers_are_down, release_modifiers, replace_text, tap_shift, type_keys};
#[cfg(windows)]
pub use win::probe::{CaretSource, PasswordPropertyCheck, Probe, Prober};
#[cfg(windows)]
pub use win::watch::FocusWatch;
