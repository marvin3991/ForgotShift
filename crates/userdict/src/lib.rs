//! 讀取微軟注音的造詞。
//!
//! 三種來源：
//!
//! - [`upt`]：`TCEUDP.UPT`，使用者手動造的詞。
//! - [`hftl`]：`TCHFTL.DAT`，輸入法自動學習的詞。
//! - [`text`]：造詞工具匯出的文字檔，手動造詞的備援。
//!
//! 這個 crate 只接受位元組，不讀寫檔案；從磁碟讀檔由 app 負責。
//! 所有解析都檢查每一個長度和位移：內容不合格式就回傳錯誤，不會越界或當掉。
//! 兩個二進位格式微軟沒有公開，這裡的解析是自行撰寫的，並用實際的檔案核對過版面。

pub mod apply;
pub mod fixture;
pub mod hftl;
pub mod report;
pub mod text;
pub mod upt;

mod reader;
mod screen;

pub use apply::{Applied, LEARNED_FILE_NAME, MANUAL_FILE_NAME, add_learned, add_manual, parse_exported};
pub use report::{FormatError, Import, Phrase, SkipCounts, SkipReason};
