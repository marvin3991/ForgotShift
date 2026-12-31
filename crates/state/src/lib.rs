//! ForgotShift 的狀態轉換。
//!
//! 分成兩半，對應兩條執行緒：
//!
//! - [`gate::Gate`] 給鍵盤攔截用。它只看一份已經備妥的 [`gate::Snapshot`]，
//!   立刻決定這個按鍵要放行、擋下還是暫存，不查詞庫、不配置記憶體。
//! - [`machine::Machine`] 在背景執行緒上累積按鍵、呼叫引擎、決定要顯示什麼與要不要轉換。
//!
//! 兩者都不呼叫任何作業系統功能：事件由呼叫端傳入，要做的事以 [`machine::Action`] 傳回。

pub mod gate;
pub mod key;
pub mod machine;
pub mod timing;

pub use gate::{Decision, EnterRule, Gate, Intent, Snapshot, Verdict};
pub use key::{Hotkey, KeyEvent, KeyKind, Modifiers};
pub use machine::{
    Action, Analyzer, Context, ConversionOutcome, ConversionPlan, Event, InputMode, Machine, Message, OverlayTarget,
    PhaseKind, UndoPlan,
};
