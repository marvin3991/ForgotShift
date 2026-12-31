//! ForgotShift 主程式。
//!
//! 和作業系統無關的部分（設定檔、記錄檔、不提示清單、造詞檔讀取）在這一層，可以在任何平台測試。
//! 視窗、系統匣和背景執行緒在 `win` 模組，只在 Windows 上編譯。

pub mod cli;
pub mod core;
pub mod hotkey;
pub mod icon;
pub mod logfile;
pub mod nohint;
pub mod paths;
pub mod phrases;
pub mod settings;
pub mod store;

#[cfg(windows)]
pub mod win;
