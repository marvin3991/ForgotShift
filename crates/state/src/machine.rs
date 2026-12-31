//! 背景執行緒上的狀態機。
//!
//! 累積使用者打的按鍵、呼叫引擎判斷、決定提示框要顯示什麼、什麼時候轉換或還原。
//! 所有時間都由呼叫端以毫秒傳入，這裡不讀時鐘，也不呼叫任何作業系統功能。
//!
//! 設計時沒有寫到、由實作決定的行為：
//!
//! - 提示或「已轉成中文」顯示時按 Esc，這個 Esc 不會交給目前的程式。
//!   畫面上寫著 Esc 的用途，如果同一個 Esc 又被聊天視窗拿去關視窗或清空輸入，後果比多按一次嚴重。
//! - 通過的 Enter（不論有沒有加 Shift）和通過的 Esc 一律視為重新計算：
//!   文字已經送出、換了一行，或被目前的程式取消。
//! - 其他程式送出的模擬按鍵，會改動文字的（字元、Backspace、Enter、Esc、移動游標的鍵）視為重新計算，
//!   其餘略過。它們照設計不列入偵測；但畫面上的文字已經被改動，繼續沿用累積的按鍵會刪錯字數。
//! - 連按兩下 Shift 的第一下會讓微軟注音切到中文模式。在等第二下的期間（最多 800 毫秒）
//!   不因為「現在是中文模式」而收掉提示，否則第二下就沒有東西可以轉換。
//! - 已經擋下 Enter 之後，不因為輸入法不是英文模式而自己收掉（2026-12-30 決定）：等到使用者按 Enter 轉換、
//!   按 Esc 保留，或發生重新計算。這時再打字或按 Backspace 就收掉，因為那些按鍵不會被累積。
//! - `Shift+Insert` 是貼上，和含 Ctrl、Alt、Win 的組合鍵一樣視為重新計算。
//! - 提示畫不出來時，到下一次重新計算之前都不偵測。
//!   擋下 Enter 之後的框畫不出來也一樣；「已轉成中文」畫不出來時不再吃掉 Esc。
//! - 還原沒有執行時顯示「無法還原」，之後在還原的時限內再按也顯示。
//! - 轉換期間暫存、事後補送的使用者按鍵算是「轉換後的其他輸入」，補送過就不能還原。
//! - 轉換取消或還原做完之後補送的按鍵，是英文模式下打在畫面上的，接著累積（[`Event::Replayed`]）。

use forgotshift_engine::{Analysis, Key};

use crate::gate::{Decision, EnterRule, Intent, Snapshot, Verdict};
use crate::key::{KeyEvent, KeyKind, vk};
use crate::timing::{
    CONVERTED_NOTICE_MS, DOUBLE_SHIFT_MAX_GAP_MS, IDLE_RESET_MS, MAX_BUFFER_KEYS, MESSAGE_NOTICE_MS,
    SHIFT_TAP_MAX_HOLD_MS, UNDO_WINDOW_MS,
};

/// 判斷累積的按鍵是不是忘了切中文打出的亂碼。實作通常是引擎加上不提示清單。
pub trait Analyzer {
    fn analyze(&self, keys: &[Key]) -> Option<Analysis>;
}

impl<F: Fn(&[Key]) -> Option<Analysis>> Analyzer for F {
    fn analyze(&self, keys: &[Key]) -> Option<Analysis> {
        self(keys)
    }
}

/// 目前的輸入狀態。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum InputMode {
    /// 輸入法在英文模式，或目前是英文鍵盤。
    English,
    /// 輸入法在中文模式。
    Chinese,
    /// 判斷不出來。視為中文模式，不提示：寧可漏掉，也不要在正常打中文時跳出來。
    #[default]
    Unknown,
}

/// 偵測的前提，由平台層查好傳進來。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Context {
    pub input_mode: InputMode,
    /// 目前的輸入欄位是密碼欄。
    pub password_field: bool,
    /// 全螢幕遊戲或簡報模式。
    pub fullscreen: bool,
    /// 目前的程式在「完全停用」清單裡。
    pub app_disabled: bool,
    /// 目前的程式在「擋 Enter」清單裡。
    pub app_blocks_enter: bool,
    /// 使用者按了暫停。
    pub paused: bool,
}

/// 使用者在提示框上點了什麼。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayTarget {
    /// 中文預覽：等於轉換。
    Preview,
    /// 「轉換」按鈕。
    ConvertButton,
    /// 「保留原文」按鈕。
    KeepButton,
    /// 「還原」按鈕。
    UndoButton,
}

/// 平台層執行轉換之後的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConversionOutcome {
    /// 文字已經換成中文。
    Done {
        /// 輸入法是否已經確認設成中文模式。
        ime_switched: bool,
        /// 轉換期間暫存的使用者按鍵是否已經補送。有的話就不能再還原。
        user_keys_replayed: bool,
    },
    /// 前景視窗或輸入欄位變了，或 Shift 還按著：沒有送出任何按鍵。
    Cancelled,
    /// 按鍵送不出去，畫面上的文字狀態不明。
    Failed,
}

/// 輸入事件。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// 鍵盤攔截看到的一個使用者按鍵，連同攔截端對它的處理。
    ///
    /// 本程式自己送出的按鍵不要傳進來；其他程式送出的用 [`Event::ForeignKey`]。
    Key {
        key: KeyEvent,
        decision: Decision,
        seq: u64,
    },
    /// 轉換取消或還原做完之後，補送回畫面上的一個使用者按鍵（按下）。
    ///
    /// 暫存的按鍵在暫存當下不列入計算（見 [`Verdict::Hold`]）。補送之後它們確實打在畫面上了，
    /// 而且是英文模式下打的，所以要當成一般的按鍵接著累積，否則下一句會少算開頭。
    /// 轉換成功之後補送的不要傳進來：那時輸入法已經切到中文，它們是交給輸入法的。
    Replayed(KeyEvent),
    /// 滑鼠按下（不包含點在提示框上）。
    MouseDown,
    /// 前景視窗或輸入欄位變了。
    FocusChanged,
    /// 其他程式送出的模擬按鍵（按下）。這些按鍵不經過 [`crate::gate::Gate`]，一律放行。
    ForeignKey(KeyKind),
    /// 偵測的前提有變。
    Context(Context),
    /// 提示框回報 [`Action::ShowHint`] 有沒有畫出來。
    OverlayShown {
        ok: bool,
    },
    OverlayClick(OverlayTarget),
    /// 使用者按了還原快捷鍵。
    UndoHotkey,
    ConversionFinished(ConversionOutcome),
    /// 還原執行完畢。`ok` 為 `false` 表示沒有動任何文字。
    UndoFinished {
        ok: bool,
    },
    /// 時間到了，見 [`Machine::next_deadline`]。
    Tick,
}

/// 要顯示的短訊息。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Message {
    /// 「請自己切到中文」。
    SwitchToChineseYourself,
    /// 「已經有新的輸入，無法還原」。
    CannotUndo,
}

/// 轉換要做的事。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConversionPlan {
    /// 要送出幾個 Backspace：原文加上結尾還沒打完的按鍵。
    pub delete_count: usize,
    /// 要以 Unicode 送出的中文。
    pub text: String,
    /// 結尾還沒打完的音節所用的按鍵。切到中文模式之後照原樣重打，讓輸入法接著組字。
    pub replay_keys: String,
}

/// 還原要做的事。做完要把輸入法切回轉換前的英文狀態。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UndoPlan {
    /// 要刪掉幾個字：轉換時送出的中文。
    pub delete_count: usize,
    /// 轉換後有重打還沒打完的音節，輸入法可能正在組字，要先取消組字。
    pub cancel_composition: bool,
    /// 要放回去的原文，包含結尾還沒打完的按鍵。
    pub text: String,
}

/// 要請其他模組做的事。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    /// 顯示或更新提示（青綠框）。畫完要回報 [`Event::OverlayShown`]。
    ShowHint {
        preview: String,
    },
    /// 顯示「已擋下」的警告（琥珀框），含中文、原文和兩個按鈕。
    ShowBlocked {
        preview: String,
        original: String,
    },
    /// 顯示「已轉成中文」和還原鍵。
    ShowConverted,
    ShowMessage(Message),
    HideOverlay,
    /// 執行轉換。
    ///
    /// 執行端在開始時呼叫 [`crate::gate::Gate::begin_hold`]，結束時（不論結果）呼叫
    /// [`crate::gate::Gate::release`] 並補送暫存的按鍵，最後回報 [`Event::ConversionFinished`]。
    Convert(ConversionPlan),
    /// 執行還原。暫存按鍵的方式與轉換相同，最後回報 [`Event::UndoFinished`]。
    Undo(UndoPlan),
    /// 把這段原文加入不提示清單。
    AddToNoHintList(String),
    /// 攔截端為了轉換開始暫存按鍵，但轉換沒有進行：請它停止暫存並補送。
    ReleaseHeldKeys,
}

/// 對外公開的狀態名稱：使用流程的各個狀態，另加上執行中的兩個過渡狀態。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PhaseKind {
    /// 沒偵測到。
    Idle,
    /// 提示中。
    Hinting,
    /// 已擋下。
    Blocked,
    /// 轉換執行中。
    Converting,
    /// 已轉換。
    Converted,
    /// 還原執行中。
    Undoing,
    /// 保留原文。
    Kept,
}

/// 一次轉換的紀錄，還原時要用。
#[derive(Clone, PartialEq, Eq, Debug)]
struct Record {
    /// 送出的中文。
    text: String,
    /// 被換掉的原文，包含結尾還沒打完的按鍵。
    original: String,
    /// 加進不提示清單用的字串。
    suppression_key: String,
    /// 轉換後有沒有重打結尾的按鍵。
    replayed_tail: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    Hinting {
        analysis: Analysis,
        /// 提示已經確認畫在畫面上。擋 Enter 與轉換都要求這一點。
        visible: bool,
    },
    Blocked {
        analysis: Analysis,
    },
    Converting {
        record: Record,
    },
    Converted {
        record: Record,
        at_ms: u64,
        notice_visible: bool,
        /// 轉換後還沒有其他輸入，可以還原。
        undoable: bool,
    },
    Undoing {
        suppression_key: String,
    },
    Kept,
}

/// 背景執行緒上的狀態機。
#[derive(Clone, Debug)]
pub struct Machine {
    phase: Phase,
    context: Context,
    caps_lock: bool,
    buffer: Vec<Key>,
    /// 最後一次使用者輸入的時間，用來判斷停頓。
    last_input_ms: Option<u64>,
    /// 等連按兩下 Shift 的第二下：這個時間之前不因為切到中文模式而收掉提示。
    grace_until_ms: Option<u64>,
    /// 提示畫不出來，到下一次重新計算之前都不偵測。
    overlay_failed: bool,
    /// 最近一次轉換已經不能還原了。在這個時間之前按還原，要顯示「無法還原」。
    spoiled_until_ms: Option<u64>,
    /// 「無法還原」的訊息顯示到什麼時候。
    message_until_ms: Option<u64>,
    seq: u64,
}

impl Default for Machine {
    fn default() -> Machine {
        Machine::new()
    }
}

impl Machine {
    pub fn new() -> Machine {
        Machine {
            phase: Phase::Idle,
            context: Context::default(),
            caps_lock: false,
            buffer: Vec::new(),
            last_input_ms: None,
            grace_until_ms: None,
            overlay_failed: false,
            spoiled_until_ms: None,
            message_until_ms: None,
            seq: 0,
        }
    }

    pub fn phase(&self) -> PhaseKind {
        match self.phase {
            Phase::Idle => PhaseKind::Idle,
            Phase::Hinting { .. } => PhaseKind::Hinting,
            Phase::Blocked { .. } => PhaseKind::Blocked,
            Phase::Converting { .. } => PhaseKind::Converting,
            Phase::Converted { .. } => PhaseKind::Converted,
            Phase::Undoing { .. } => PhaseKind::Undoing,
            Phase::Kept => PhaseKind::Kept,
        }
    }

    /// 目前累積了幾個按鍵。
    pub fn buffered_keys(&self) -> usize {
        self.buffer.len()
    }

    /// 給鍵盤攔截端讀的狀態。
    pub fn snapshot(&self) -> Snapshot {
        let (enter, can_convert, swallow_escape) = match &self.phase {
            Phase::Hinting { analysis, visible: true } => {
                let block = analysis.meets_block_threshold && self.context.app_blocks_enter;
                (if block { EnterRule::Warn } else { EnterRule::Pass }, true, true)
            }
            Phase::Blocked { .. } => (EnterRule::Convert, true, true),
            Phase::Converted { notice_visible: true, .. } => (EnterRule::Pass, false, true),
            _ => (EnterRule::Pass, false, false),
        };
        Snapshot { seq: self.seq, enter, can_convert, swallow_escape }
    }

    /// 下一次需要被叫醒的時間。到時候請送一個 [`Event::Tick`]。沒有就回傳 `None`。
    pub fn next_deadline(&self) -> Option<u64> {
        // 條件是「超過」30 秒，所以要到下一毫秒才算。
        let idle = self
            .last_input_ms
            .filter(|_| self.has_typing_state())
            .map(|at| at.saturating_add(IDLE_RESET_MS).saturating_add(1));
        let converted = match &self.phase {
            Phase::Converted { at_ms, notice_visible, .. } => {
                let notice = notice_visible.then(|| at_ms.saturating_add(CONVERTED_NOTICE_MS));
                let expiry = Some(at_ms.saturating_add(UNDO_WINDOW_MS));
                [notice, expiry].into_iter().flatten().min()
            }
            _ => None,
        };
        [idle, converted, self.grace_until_ms, self.spoiled_until_ms, self.message_until_ms].into_iter().flatten().min()
    }

    /// 處理一個事件，回傳要做的事。`now_ms` 是現在的時間，毫秒，只要遞增即可。
    pub fn handle(&mut self, event: Event, now_ms: u64, analyzer: &dyn Analyzer) -> Vec<Action> {
        let mut actions = Vec::new();
        self.expire(now_ms, &mut actions);
        match event {
            Event::Key { key, decision, seq } => {
                self.on_key(&key, decision, now_ms, analyzer, &mut actions);
                self.seq = seq;
            }
            // 和一般放行的按鍵一樣處理，只是序號不動：它不是攔截端新看到的按鍵。
            Event::Replayed(key) => self.on_key(&key, Decision::PASS, now_ms, analyzer, &mut actions),
            Event::MouseDown | Event::FocusChanged => self.recalculate(&mut actions),
            Event::ForeignKey(kind) => match kind {
                KeyKind::Char(_)
                | KeyKind::Backspace
                | KeyKind::Enter
                | KeyKind::Escape
                | KeyKind::Navigation
                | KeyKind::Text => self.recalculate(&mut actions),
                KeyKind::Shift | KeyKind::Modifier | KeyKind::UndoHotkey | KeyKind::Other => {}
            },
            Event::Context(context) => {
                self.context = context;
                self.enforce_preconditions(now_ms, &mut actions);
            }
            Event::OverlayShown { ok } => self.on_overlay_shown(ok, &mut actions),
            Event::OverlayClick(target) => match target {
                OverlayTarget::Preview | OverlayTarget::ConvertButton => {
                    self.start_conversion(&mut actions);
                }
                OverlayTarget::KeepButton => self.keep_original(now_ms, &mut actions),
                OverlayTarget::UndoButton => self.request_undo(now_ms, &mut actions),
            },
            Event::UndoHotkey => {
                // 還原快捷鍵也是含 Ctrl、Alt、Win 的組合鍵：清空累積的按鍵並關閉提示。
                // 只清打字的狀態，不動轉換後的還原資格，否則按它本身就會讓還原失效。
                self.recalculate_typing(&mut actions);
                self.request_undo(now_ms, &mut actions);
            }
            Event::ConversionFinished(outcome) => self.on_conversion_finished(outcome, now_ms, &mut actions),
            Event::UndoFinished { ok } => {
                if let Phase::Undoing { suppression_key } = &self.phase {
                    if ok {
                        actions.push(Action::AddToNoHintList(suppression_key.clone()));
                    } else {
                        // 執行端沒有還原（例如已經不在同一個視窗）。這時要告訴使用者。
                        actions.push(Action::ShowMessage(Message::CannotUndo));
                        self.message_until_ms = Some(now_ms.saturating_add(MESSAGE_NOTICE_MS));
                        // 之後再按還原，和其他不能還原的情況一樣每次都說明。
                        self.spoiled_until_ms = Some(now_ms.saturating_add(UNDO_WINDOW_MS));
                    }
                    self.phase = Phase::Idle;
                }
            }
            Event::Tick => {}
        }
        actions
    }

    /// 輸入法模式以外的前提是否都成立。
    /// 提示框能不能顯示，要等真的顯示時才知道。
    fn detecting_except_input_mode(&self) -> bool {
        !self.context.password_field
            && !self.context.fullscreen
            && !self.context.app_disabled
            && !self.context.paused
            && !self.caps_lock
            && !self.overlay_failed
    }

    /// 偵測的前提是否都成立。
    fn detecting(&self) -> bool {
        self.context.input_mode == InputMode::English && self.detecting_except_input_mode()
    }

    fn prompt_showing(&self) -> bool {
        matches!(self.phase, Phase::Hinting { .. } | Phase::Blocked { .. })
    }

    /// 有沒有會因為停頓而被清掉的狀態。
    fn has_typing_state(&self) -> bool {
        !self.buffer.is_empty() || self.prompt_showing() || self.phase == Phase::Kept || self.overlay_failed
    }

    fn expire(&mut self, now_ms: u64, actions: &mut Vec<Action>) {
        if self.grace_until_ms.is_some_and(|until| now_ms >= until) {
            self.grace_until_ms = None;
            self.enforce_preconditions(now_ms, actions);
        }
        if self.spoiled_until_ms.is_some_and(|until| now_ms >= until) {
            self.spoiled_until_ms = None;
        }
        if let Phase::Converted { at_ms, notice_visible, .. } = &mut self.phase {
            let age = now_ms.saturating_sub(*at_ms);
            if *notice_visible && age >= CONVERTED_NOTICE_MS {
                *notice_visible = false;
                actions.push(Action::HideOverlay);
            }
            if age >= UNDO_WINDOW_MS {
                self.phase = Phase::Idle;
            }
        }
        let idle_too_long = self.last_input_ms.is_some_and(|at| now_ms.saturating_sub(at) > IDLE_RESET_MS);
        if idle_too_long && self.has_typing_state() {
            self.recalculate_typing(actions);
        }
        if self.message_until_ms.is_some_and(|until| now_ms >= until) {
            self.message_until_ms = None;
            self.restore_overlay(actions);
        }
    }

    /// 短訊息顯示完了：把提示框恢復成目前狀態該有的樣子。
    fn restore_overlay(&self, actions: &mut Vec<Action>) {
        match &self.phase {
            Phase::Hinting { analysis, .. } => actions.push(Action::ShowHint { preview: analysis.preview.clone() }),
            Phase::Blocked { analysis } => actions.push(show_blocked(analysis)),
            // 轉換的結果馬上會換掉畫面。
            Phase::Converting { .. } => {}
            Phase::Idle | Phase::Converted { .. } | Phase::Undoing { .. } | Phase::Kept => {
                actions.push(Action::HideOverlay);
            }
        }
    }

    /// 前提不成立時收掉提示並清空累積的按鍵。
    fn enforce_preconditions(&mut self, now_ms: u64, actions: &mut Vec<Action>) {
        if self.detecting() {
            return;
        }
        // 連按兩下 Shift 的第一下讓輸入法切到中文：等第二下的期間先不收。
        let waiting_for_second_tap = self.grace_until_ms.is_some_and(|until| now_ms < until);
        if waiting_for_second_tap && self.prompt_showing() && self.detecting_except_input_mode() {
            return;
        }
        // 已經擋下 Enter 之後，不因為輸入法不是英文模式而自己收掉：那個 Enter 已經被吃掉了，
        // 要留著讓使用者按 Enter 轉換或按 Esc 保留。自己收掉的話，下一個 Enter 會把原文送出去。
        if matches!(self.phase, Phase::Blocked { .. }) && self.detecting_except_input_mode() {
            return;
        }
        self.buffer.clear();
        if self.prompt_showing() {
            self.phase = Phase::Idle;
            actions.push(Action::HideOverlay);
        }
    }

    fn on_overlay_shown(&mut self, ok: bool, actions: &mut Vec<Action>) {
        if ok {
            if let Phase::Hinting { visible, .. } = &mut self.phase {
                *visible = true;
            }
        } else if matches!(self.phase, Phase::Hinting { .. } | Phase::Blocked { .. }) {
            // 畫不出提示，就完全不偵測、不攔截。
            // 擋下 Enter 之後的框畫不出來也一樣：不能停在「已擋下」，否則 Enter 被吃掉而畫面上什麼都沒有。
            self.phase = Phase::Idle;
            self.buffer.clear();
            self.overlay_failed = true;
            actions.push(Action::HideOverlay);
        } else if let Phase::Converted { notice_visible, .. } = &mut self.phase
            && *notice_visible
        {
            // 「已轉成中文」畫不出來：畫面上沒有東西，不能再吃掉 Esc。還原的資格不受影響。
            *notice_visible = false;
            actions.push(Action::HideOverlay);
        }
    }

    fn on_key(
        &mut self,
        key: &KeyEvent,
        decision: Decision,
        now_ms: u64,
        analyzer: &dyn Analyzer,
        actions: &mut Vec<Action>,
    ) {
        // 暫存的按鍵之後由執行端補送，補送的按鍵帶本程式的識別碼，不會再傳進來。
        if decision.verdict == Verdict::Hold {
            return;
        }
        match decision.intent {
            Some(Intent::Warn) => {
                self.last_input_ms = Some(now_ms);
                if let Phase::Hinting { analysis, visible: true } = &self.phase {
                    let analysis = analysis.clone();
                    actions.push(show_blocked(&analysis));
                    self.phase = Phase::Blocked { analysis };
                }
                return;
            }
            Some(Intent::Convert) => {
                self.last_input_ms = Some(now_ms);
                if !self.start_conversion(actions) {
                    actions.push(Action::ReleaseHeldKeys);
                }
                return;
            }
            Some(Intent::Dismiss) => {
                if let Phase::Converted { notice_visible, .. } = &mut self.phase {
                    // 只關掉提示，仍然可以用快捷鍵還原。
                    if *notice_visible {
                        *notice_visible = false;
                        actions.push(Action::HideOverlay);
                    }
                } else {
                    self.keep_original(now_ms, actions);
                }
                return;
            }
            Some(Intent::ShiftTap) => {
                if self.prompt_showing() {
                    // 第二下要在間隔內按下，並在按住的上限內放開。
                    self.grace_until_ms = Some(now_ms + DOUBLE_SHIFT_MAX_GAP_MS + SHIFT_TAP_MAX_HOLD_MS);
                }
                return;
            }
            None => {}
        }
        if !key.down {
            return;
        }
        // 被擋掉但沒有意圖的按下是連發，不算一次新的按鍵。
        if decision.verdict == Verdict::Block {
            return;
        }
        self.caps_lock = key.caps_lock;
        if key.kind != KeyKind::Shift && self.grace_until_ms.take().is_some() {
            // 第一下 Shift 之後按了別的鍵，不會有第二下了。
            self.enforce_preconditions(now_ms, actions);
        }

        match key.kind {
            // 還原快捷鍵不算使用者的輸入，否則按它本身就會讓還原失效。
            KeyKind::Shift | KeyKind::Modifier | KeyKind::UndoHotkey => {}
            // 含 Ctrl、Alt、Win 的組合鍵是指令。
            KeyKind::Char(_) | KeyKind::Backspace | KeyKind::Other if key.mods.is_command() => {
                self.recalculate(actions);
            }
            KeyKind::Char(_) | KeyKind::Backspace => self.on_typing(key.kind, now_ms, analyzer, actions),
            // Shift+Insert 是貼上。它不含 Ctrl、Alt、Win，但和 Ctrl+V 的效果相同：
            // 畫面上多了不是打出來的字，累積的按鍵和還原的資格都不再對得上。
            KeyKind::Other if key.mods.shift && u32::from(key.id) == vk::INSERT => self.recalculate(actions),
            KeyKind::Other => {}
            // 通過的 Enter 與 Esc、移動游標的按鍵。
            KeyKind::Enter | KeyKind::Escape | KeyKind::Navigation | KeyKind::Text => self.recalculate(actions),
        }
    }

    /// 使用者打了一個字元或按了 Backspace。
    fn on_typing(&mut self, kind: KeyKind, now_ms: u64, analyzer: &dyn Analyzer, actions: &mut Vec<Action>) {
        self.last_input_ms = Some(now_ms);
        match self.phase {
            Phase::Converted { .. } => self.end_converted(actions),
            // 轉換或還原執行中漏進來的按鍵不處理。
            Phase::Converting { .. } | Phase::Undoing { .. } => return,
            // 「保留原文」的這一段不再提示，要等重新計算才會解除。但仍然要記得它有多長：
            // 刪到比打過的還多就是清空，之後重打要照常偵測。
            Phase::Kept => {
                match kind {
                    KeyKind::Char(key) if self.buffer.len() < MAX_BUFFER_KEYS => self.buffer.push(key),
                    KeyKind::Char(_) => {}
                    _ => {
                        if self.buffer.pop().is_none() {
                            self.recalculate_typing(actions);
                        }
                    }
                }
                return;
            }
            Phase::Idle | Phase::Hinting { .. } | Phase::Blocked { .. } => {}
        }
        if !self.detecting() {
            if matches!(self.phase, Phase::Blocked { .. }) {
                // 「已擋下」在不是英文模式時可以留著（見 `enforce_preconditions`），但這時打的字不會被累積：
                // 擋下的那一段和畫面上的文字已經對不上，不能再讓 Enter 觸發轉換。
                self.buffer.clear();
                self.phase = Phase::Idle;
                actions.push(Action::HideOverlay);
                return;
            }
            self.enforce_preconditions(now_ms, actions);
            return;
        }

        if let KeyKind::Char(key) = kind {
            if self.buffer.len() >= MAX_BUFFER_KEYS {
                self.buffer.clear();
            }
            self.buffer.push(key);
        } else if self.buffer.pop().is_none() {
            // 刪到比累積的還多，就清空。
            self.recalculate_typing(actions);
            return;
        }

        match analyzer.analyze(&self.buffer) {
            Some(analysis) => {
                let visible = match self.phase {
                    Phase::Hinting { visible, .. } => visible,
                    Phase::Blocked { .. } => true,
                    _ => false,
                };
                actions.push(Action::ShowHint { preview: analysis.preview.clone() });
                self.phase = Phase::Hinting { analysis, visible };
            }
            None => {
                if self.prompt_showing() {
                    self.phase = Phase::Idle;
                    actions.push(Action::HideOverlay);
                }
            }
        }
    }

    /// 重新計算：清空累積的按鍵並關閉提示。轉換後的還原資格也一併失效。
    fn recalculate(&mut self, actions: &mut Vec<Action>) {
        if matches!(self.phase, Phase::Converted { .. }) {
            self.end_converted(actions);
        }
        self.recalculate_typing(actions);
    }

    /// 只清掉打字相關的狀態，不影響轉換後的還原資格。
    fn recalculate_typing(&mut self, actions: &mut Vec<Action>) {
        self.buffer.clear();
        self.last_input_ms = None;
        self.grace_until_ms = None;
        self.overlay_failed = false;
        match self.phase {
            Phase::Hinting { .. } | Phase::Blocked { .. } => {
                self.phase = Phase::Idle;
                actions.push(Action::HideOverlay);
            }
            Phase::Kept => self.phase = Phase::Idle,
            Phase::Idle | Phase::Converting { .. } | Phase::Converted { .. } | Phase::Undoing { .. } => {}
        }
    }

    /// 轉換後有了新的輸入：不能再還原，提示也收掉。
    fn end_converted(&mut self, actions: &mut Vec<Action>) {
        if let Phase::Converted { at_ms, notice_visible, undoable, .. } = &self.phase {
            if *notice_visible {
                actions.push(Action::HideOverlay);
            }
            if *undoable {
                self.spoiled_until_ms = Some(at_ms.saturating_add(UNDO_WINDOW_MS));
            }
            self.phase = Phase::Idle;
        }
    }

    fn keep_original(&mut self, now_ms: u64, actions: &mut Vec<Action>) {
        if self.prompt_showing() {
            self.phase = Phase::Kept;
            self.last_input_ms = Some(now_ms);
            self.grace_until_ms = None;
            actions.push(Action::HideOverlay);
        }
    }

    /// 開始轉換。提示沒有顯示在畫面上時不做任何事並回傳 `false`。
    fn start_conversion(&mut self, actions: &mut Vec<Action>) -> bool {
        let analysis = match &self.phase {
            Phase::Hinting { analysis, visible: true } | Phase::Blocked { analysis } => analysis.clone(),
            _ => return false,
        };
        let original = original_text(&analysis);
        let plan = ConversionPlan {
            delete_count: analysis.replaced_len(),
            text: analysis.preview.clone(),
            replay_keys: analysis.tail.clone(),
        };
        let record = Record {
            suppression_key: analysis.suppression_key().to_owned(),
            replayed_tail: !analysis.tail.is_empty(),
            text: analysis.preview,
            original,
        };
        self.buffer.clear();
        self.grace_until_ms = None;
        self.spoiled_until_ms = None;
        self.phase = Phase::Converting { record };
        actions.push(Action::Convert(plan));
        true
    }

    fn on_conversion_finished(&mut self, outcome: ConversionOutcome, now_ms: u64, actions: &mut Vec<Action>) {
        let Phase::Converting { record } = &self.phase else { return };
        self.last_input_ms = None;
        self.message_until_ms = None;
        match outcome {
            ConversionOutcome::Done { ime_switched, user_keys_replayed } => {
                let record = record.clone();
                actions.push(if ime_switched {
                    Action::ShowConverted
                } else {
                    Action::ShowMessage(Message::SwitchToChineseYourself)
                });
                if user_keys_replayed {
                    self.spoiled_until_ms = Some(now_ms.saturating_add(UNDO_WINDOW_MS));
                }
                self.phase =
                    Phase::Converted { record, at_ms: now_ms, notice_visible: true, undoable: !user_keys_replayed };
            }
            ConversionOutcome::Cancelled | ConversionOutcome::Failed => {
                self.phase = Phase::Idle;
                actions.push(Action::HideOverlay);
            }
        }
    }

    fn request_undo(&mut self, now_ms: u64, actions: &mut Vec<Action>) {
        if let Phase::Converted { record, notice_visible, undoable: true, .. } = &self.phase {
            if *notice_visible {
                actions.push(Action::HideOverlay);
            }
            actions.push(Action::Undo(UndoPlan {
                delete_count: record.text.chars().count(),
                cancel_composition: record.replayed_tail,
                text: record.original.clone(),
            }));
            self.phase = Phase::Undoing { suppression_key: record.suppression_key.clone() };
            return;
        }
        if self.spoiled_until_ms.is_some_and(|until| now_ms < until) {
            if let Phase::Converted { notice_visible, .. } = &mut self.phase {
                // 訊息會蓋掉「已轉成中文」，之後由訊息的時限收掉。
                *notice_visible = false;
            }
            actions.push(Action::ShowMessage(Message::CannotUndo));
            self.message_until_ms = Some(now_ms.saturating_add(MESSAGE_NOTICE_MS));
        }
    }
}

/// 使用者在這一段實際打的字：會被換成中文的部分，加上結尾還沒打完的按鍵。
fn original_text(analysis: &Analysis) -> String {
    format!("{}{}", analysis.raw, analysis.tail)
}

fn show_blocked(analysis: &Analysis) -> Action {
    Action::ShowBlocked { preview: analysis.preview.clone(), original: original_text(analysis) }
}
