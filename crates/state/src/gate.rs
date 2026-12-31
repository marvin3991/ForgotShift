//! 鍵盤攔截端的即時判斷。
//!
//! Windows 規定攔截程式要在時限內回應，逾時會被系統靜默移除。
//! 所以這裡只看 [`Snapshot`]（背景執行緒備妥的一小份狀態）和自己記下的幾個旗標，
//! 不查詞庫、不配置記憶體、不等待。
//!
//! [`Gate`] 決定三件事：
//!
//! 1. 這個按鍵要放行、擋下，還是暫存到轉換結束再補送。
//! 2. 這個按鍵是不是一個意圖：擋下 Enter 並警告、開始轉換、保留原文。
//! 3. 被擋下或暫存的按鍵，它的連發與放開要受到同樣的處理（不能只擋一半）。

use crate::key::{KeyEvent, KeyKind, Modifiers, vk};
use crate::timing::{DOUBLE_SHIFT_MAX_GAP_MS, SHIFT_TAP_MAX_HOLD_MS};

/// 一個按鍵事件的處理方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// 照常交給目前的程式。
    Pass,
    /// 吃掉，不交給任何程式。
    Block,
    /// 先不交出去，等轉換結束後依序補送。
    Hold,
}

/// 這個按鍵代表使用者想做的事。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Intent {
    /// 擋下了 Enter，要顯示警告（提示中 → 已擋下）。
    Warn,
    /// 開始轉換：連按兩下 Shift，或在已擋下時按 Enter。
    Convert,
    /// 提示顯示時按了 Esc：保留原文，或關掉「已轉成中文」的提示。
    Dismiss,
    /// 單獨按放了一次 Shift，可能是連按兩下的第一下。
    ShiftTap,
}

/// [`Gate::decide`] 的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Decision {
    pub verdict: Verdict,
    pub intent: Option<Intent>,
}

impl Decision {
    pub const PASS: Decision = Decision { verdict: Verdict::Pass, intent: None };

    const fn of(verdict: Verdict) -> Decision {
        Decision { verdict, intent: None }
    }

    const fn with(verdict: Verdict, intent: Intent) -> Decision {
        Decision { verdict, intent: Some(intent) }
    }
}

/// 單純的 Enter 按下時要怎麼處理。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum EnterRule {
    /// 照送。
    #[default]
    Pass,
    /// 擋下並顯示警告。
    Warn,
    /// 擋下並轉換。
    Convert,
}

/// 背景執行緒備妥、給攔截端讀的狀態。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Snapshot {
    /// 背景執行緒處理到第幾個按鍵事件。攔截端用它判斷這份狀態是不是最新的。
    pub seq: u64,
    pub enter: EnterRule,
    /// 提示正顯示在畫面上，連按兩下 Shift 可以轉換。
    pub can_convert: bool,
    /// 提示或「已轉成中文」正顯示在畫面上，Esc 用來關掉它，不交給目前的程式。
    pub swallow_escape: bool,
}

/// 256 個虛擬鍵碼各一個位元。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
struct KeySet([u64; 4]);

impl KeySet {
    fn slot(id: u8) -> (usize, u64) {
        (usize::from(id >> 6), 1u64 << (id & 0x3F))
    }

    fn insert(&mut self, id: u8) {
        let (index, bit) = KeySet::slot(id);
        self.0[index] |= bit;
    }

    fn contains(&self, id: u8) -> bool {
        let (index, bit) = KeySet::slot(id);
        self.0[index] & bit != 0
    }

    /// 移除，並回傳原本有沒有。
    fn remove(&mut self, id: u8) -> bool {
        let (index, bit) = KeySet::slot(id);
        let present = self.0[index] & bit != 0;
        self.0[index] &= !bit;
        present
    }

    fn clear(&mut self) {
        self.0 = [0; 4];
    }
}

/// 一次 Shift 按放的結果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tap {
    First,
    Double,
}

/// 辨認「連按兩下 Shift」：兩次單獨按放，中間沒有其他按鍵，間隔 400 毫秒以內，左右都算。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
struct ShiftTaps {
    /// 目前按著的 Shift：鍵碼與按下的時間。
    down: Option<(u8, u64)>,
    /// 上一次完整的按放在什麼時候放開。
    last_tap_up: Option<u64>,
}

impl ShiftTaps {
    fn on_down(&mut self, id: u8, time_ms: u64) {
        if self.down.is_some() {
            // 另一個 Shift 還按著：兩個一起按不算單獨按放。
            self.reset();
            return;
        }
        if self.last_tap_up.is_some_and(|up| time_ms.saturating_sub(up) > DOUBLE_SHIFT_MAX_GAP_MS) {
            // 隔太久，這一下重新當成第一下。
            self.last_tap_up = None;
        }
        self.down = Some((id, time_ms));
    }

    fn on_up(&mut self, id: u8, time_ms: u64) -> Option<Tap> {
        let (down_id, down_at) = self.down?;
        if down_id != id {
            return None;
        }
        self.down = None;
        if time_ms.saturating_sub(down_at) > SHIFT_TAP_MAX_HOLD_MS {
            self.last_tap_up = None;
            return None;
        }
        if self.last_tap_up.take().is_some() {
            Some(Tap::Double)
        } else {
            self.last_tap_up = Some(time_ms);
            Some(Tap::First)
        }
    }

    /// 中間出現其他按鍵或滑鼠點擊：重新算起。
    fn reset(&mut self) {
        *self = ShiftTaps::default();
    }
}

/// 鍵盤攔截端的判斷器。大小固定，沒有任何配置。
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Gate {
    /// 按下時被擋掉的鍵，連發和放開也要擋。
    blocked: KeySet,
    /// 按下時被暫存的鍵，連發和放開也要暫存。
    held: KeySet,
    /// 轉換進行中，新的按鍵都先暫存。
    holding: bool,
    /// 這一次按下觸發了還原快捷鍵的主鍵。到它放開之前，連發一律吃掉：
    /// 還原時程式會替使用者放開修飾鍵，之後主鍵的連發在系統看來是單獨的字元鍵。
    hotkey: KeySet,
    shift: ShiftTaps,
}

impl Gate {
    pub fn new() -> Gate {
        Gate::default()
    }

    /// 決定一個鍵盤事件怎麼處理。
    ///
    /// `snapshot` 是背景執行緒備妥的狀態。它還沒跟上最新的按鍵、等了也沒等到時傳 `None`：
    /// 這時不擋也不轉換，寧可漏掉，也不能把使用者的按鍵卡住。
    /// 已經擋下或暫存的鍵不受影響，它們的連發與放開仍然照原本的方式處理。
    pub fn decide(&mut self, snapshot: Option<Snapshot>, key: &KeyEvent) -> Decision {
        let snapshot = snapshot.unwrap_or_default();
        if key.down { self.on_down(snapshot, key) } else { self.on_up(snapshot, key) }
    }

    fn on_up(&mut self, snapshot: Snapshot, key: &KeyEvent) -> Decision {
        self.hotkey.remove(key.id);
        if self.blocked.remove(key.id) {
            return Decision::of(Verdict::Block);
        }
        if self.held.remove(key.id) {
            return Decision::of(Verdict::Hold);
        }
        if key.kind == KeyKind::Shift
            && let Some(tap) = self.shift.on_up(key.id, key.time_ms)
            && snapshot.can_convert
            && !self.holding
        {
            return match tap {
                Tap::First => Decision::with(Verdict::Pass, Intent::ShiftTap),
                Tap::Double => {
                    self.holding = true;
                    Decision::with(Verdict::Pass, Intent::Convert)
                }
            };
        }
        Decision::PASS
    }

    fn on_down(&mut self, snapshot: Snapshot, key: &KeyEvent) -> Decision {
        if self.hotkey.contains(key.id) {
            if key.repeat {
                return Decision::of(Verdict::Block);
            }
            // 沒有收到放開就又按了一次：當成新的按鍵。
            self.hotkey.remove(key.id);
        }
        if matches!(key.kind, KeyKind::Shift | KeyKind::Modifier) {
            // 已經暫存的修飾鍵，連發也暫存。
            if self.held.contains(key.id) {
                return Decision::of(Verdict::Hold);
            }
            // 暫存期間新按下的修飾鍵一併暫存，之後照原本的順序補送：組合鍵不會被拆開
            // （Shift+Enter 不會變成單獨的 Enter），Ctrl 也不會混進正在送的 Backspace。
            // 暫存開始之前就按著的不算新按下：系統已經知道它按著，連發與放開都要照常交出去。
            if self.holding && !key.repeat {
                self.held.insert(key.id);
                return Decision::of(Verdict::Hold);
            }
        }
        if key.kind == KeyKind::Shift {
            // 其餘的 Shift 一律放行：擋掉它會讓使用者打不出大寫，輸入法也收不到切換。
            if key.mods.is_command() {
                // 按著 Ctrl、Alt 或 Win 時的 Shift 是組合鍵的一部分（例如 Alt+Shift 切換輸入語言），
                // 不是單獨按放。
                self.shift.reset();
            } else if !key.repeat {
                self.shift.on_down(key.id, key.time_ms);
            }
            return Decision::PASS;
        }
        self.shift.reset();

        // 連發沿用第一次按下時的處理方式。
        if self.blocked.contains(key.id) {
            return Decision::of(Verdict::Block);
        }
        if self.held.contains(key.id) {
            return Decision::of(Verdict::Hold);
        }
        match key.kind {
            // 沒有在暫存，或暫存開始之前就按著的修飾鍵。
            KeyKind::Modifier => return Decision::PASS,
            KeyKind::UndoHotkey => {
                if !key.repeat {
                    self.hotkey.insert(key.id);
                }
                // 還原快捷鍵要讓系統收到，才會觸發還原。但它的修飾鍵如果正被暫存，系統還不知道它們按著，
                // 主鍵放行只會打出一個字元：一起暫存，補送時才是完整的快捷鍵。
                if !(self.holding && self.held_modifiers().is_command()) {
                    return Decision::PASS;
                }
            }
            _ => {}
        }
        if self.holding {
            self.held.insert(key.id);
            return Decision::of(Verdict::Hold);
        }
        // 按住不放的連發不算第二次；Shift、Ctrl、Alt 加 Enter 一律放行。
        if key.repeat || key.mods.any() {
            return Decision::PASS;
        }

        match key.kind {
            KeyKind::Enter => match snapshot.enter {
                EnterRule::Pass => Decision::PASS,
                EnterRule::Warn => {
                    self.blocked.insert(key.id);
                    Decision::with(Verdict::Block, Intent::Warn)
                }
                EnterRule::Convert => {
                    self.blocked.insert(key.id);
                    self.holding = true;
                    Decision::with(Verdict::Block, Intent::Convert)
                }
            },
            KeyKind::Escape if snapshot.swallow_escape => {
                self.blocked.insert(key.id);
                Decision::with(Verdict::Block, Intent::Dismiss)
            }
            _ => Decision::PASS,
        }
    }

    /// 滑鼠按下：打斷連按兩下 Shift 的計算。
    pub fn on_mouse_down(&mut self) {
        self.shift.reset();
    }

    /// 轉換由別的途徑開始（例如用滑鼠點提示框）：之後的按鍵先暫存。
    pub fn begin_hold(&mut self) {
        self.holding = true;
    }

    /// 轉換結束或等太久：停止暫存。
    ///
    /// 已經暫存的按下會由呼叫端補送，所以它們之後的放開要照常放行，否則那個鍵會卡在按下的狀態。
    pub fn release(&mut self) {
        self.holding = false;
        self.held.clear();
    }

    pub fn is_holding(&self) -> bool {
        self.holding
    }

    /// 目前被暫存、系統還不知道已經按下的修飾鍵。
    ///
    /// 攔截端用它補足從系統讀到的修飾鍵狀態，暫存期間的組合鍵才認得出來。
    pub fn held_modifiers(&self) -> Modifiers {
        // 虛擬鍵碼都在一個位元組以內。
        let held = |left: u32, right: u32| self.held.contains(left as u8) || self.held.contains(right as u8);
        Modifiers {
            shift: held(vk::LSHIFT, vk::RSHIFT),
            ctrl: held(vk::LCONTROL, vk::RCONTROL),
            alt: held(vk::LMENU, vk::RMENU),
            win: held(vk::LWIN, vk::RWIN),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forgotshift_engine::Key;

    const ENTER: u8 = 0x0D;
    const ESCAPE: u8 = 0x1B;
    const LSHIFT: u8 = 0xA0;
    const RSHIFT: u8 = 0xA1;
    const LCTRL: u8 = 0xA2;
    const LALT: u8 = 0xA4;
    const LWIN: u8 = 0x5B;
    const KEY_A: u8 = 0x41;
    const KEY_B: u8 = 0x42;
    const KEY_U: u8 = 0x55;

    fn event(id: u8, kind: KeyKind, down: bool, time_ms: u64) -> KeyEvent {
        KeyEvent { id, kind, down, repeat: false, mods: Modifiers::NONE, caps_lock: false, time_ms }
    }

    fn down(id: u8, kind: KeyKind, time_ms: u64) -> KeyEvent {
        event(id, kind, true, time_ms)
    }

    fn up(id: u8, kind: KeyKind, time_ms: u64) -> KeyEvent {
        event(id, kind, false, time_ms)
    }

    fn letter(c: char) -> KeyKind {
        KeyKind::Char(Key::Plain(c))
    }

    fn hinting() -> Option<Snapshot> {
        Some(Snapshot { seq: 1, enter: EnterRule::Pass, can_convert: true, swallow_escape: true })
    }

    fn hinting_and_blocking() -> Option<Snapshot> {
        Some(Snapshot { seq: 1, enter: EnterRule::Warn, can_convert: true, swallow_escape: true })
    }

    fn blocked() -> Option<Snapshot> {
        Some(Snapshot { seq: 1, enter: EnterRule::Convert, can_convert: true, swallow_escape: true })
    }

    fn idle() -> Option<Snapshot> {
        Some(Snapshot::default())
    }

    /// 在 `start` 時按一下 Shift，按住 `hold` 毫秒。回傳放開時的結果。
    fn tap(gate: &mut Gate, snapshot: Option<Snapshot>, id: u8, start: u64, hold: u64) -> Decision {
        assert_eq!(gate.decide(snapshot, &down(id, KeyKind::Shift, start)), Decision::PASS);
        gate.decide(snapshot, &up(id, KeyKind::Shift, start + hold))
    }

    #[test]
    fn everything_passes_when_nothing_is_detected() {
        let mut gate = Gate::new();
        for (id, kind) in [(ENTER, KeyKind::Enter), (ESCAPE, KeyKind::Escape), (KEY_A, letter('a'))] {
            assert_eq!(gate.decide(idle(), &down(id, kind, 0)), Decision::PASS);
            assert_eq!(gate.decide(idle(), &up(id, kind, 50)), Decision::PASS);
        }
        assert_eq!(tap(&mut gate, idle(), LSHIFT, 100, 50), Decision::PASS);
        assert_eq!(tap(&mut gate, idle(), LSHIFT, 200, 50), Decision::PASS);
        assert!(!gate.is_holding());
    }

    #[test]
    fn enter_is_blocked_with_its_repeats_and_release() {
        let mut gate = Gate::new();
        let snapshot = hinting_and_blocking();
        assert_eq!(
            gate.decide(snapshot, &down(ENTER, KeyKind::Enter, 0)),
            Decision::with(Verdict::Block, Intent::Warn)
        );

        // 按住不放的連發：一樣擋，但不是第二次按。
        // 這時背景已經進入「已擋下」，Enter 的規則是轉換，連發仍然不能觸發。
        let mut repeat = down(ENTER, KeyKind::Enter, 30);
        repeat.repeat = true;
        assert_eq!(gate.decide(blocked(), &repeat), Decision::of(Verdict::Block));
        assert_eq!(gate.decide(blocked(), &repeat), Decision::of(Verdict::Block));
        assert!(!gate.is_holding());

        // 放開也要擋，而且只擋這一次。
        assert_eq!(gate.decide(blocked(), &up(ENTER, KeyKind::Enter, 90)), Decision::of(Verdict::Block));
        assert_eq!(gate.decide(idle(), &up(ENTER, KeyKind::Enter, 95)), Decision::PASS);
    }

    #[test]
    fn a_second_separate_enter_converts() {
        let mut gate = Gate::new();
        gate.decide(hinting_and_blocking(), &down(ENTER, KeyKind::Enter, 0));
        gate.decide(blocked(), &up(ENTER, KeyKind::Enter, 60));

        let decision = gate.decide(blocked(), &down(ENTER, KeyKind::Enter, 300));
        assert_eq!(decision, Decision::with(Verdict::Block, Intent::Convert));
        assert!(gate.is_holding());
        assert_eq!(gate.decide(blocked(), &up(ENTER, KeyKind::Enter, 360)), Decision::of(Verdict::Block));
    }

    #[test]
    fn a_repeat_of_an_enter_that_passed_keeps_passing() {
        let mut gate = Gate::new();
        assert_eq!(gate.decide(idle(), &down(ENTER, KeyKind::Enter, 0)), Decision::PASS);
        // 按住期間狀態變了，連發也不能變成被擋。
        let mut repeat = down(ENTER, KeyKind::Enter, 500);
        repeat.repeat = true;
        assert_eq!(gate.decide(hinting_and_blocking(), &repeat), Decision::PASS);
        assert_eq!(gate.decide(blocked(), &repeat), Decision::PASS);
        assert_eq!(gate.decide(blocked(), &up(ENTER, KeyKind::Enter, 600)), Decision::PASS);
        assert!(!gate.is_holding());
    }

    #[test]
    fn enter_with_a_modifier_always_passes() {
        let mods = [
            Modifiers { shift: true, ..Modifiers::NONE },
            Modifiers { ctrl: true, ..Modifiers::NONE },
            Modifiers { alt: true, ..Modifiers::NONE },
            Modifiers { win: true, ..Modifiers::NONE },
        ];
        for mods in mods {
            for snapshot in [hinting_and_blocking(), blocked()] {
                let mut gate = Gate::new();
                let mut key = down(ENTER, KeyKind::Enter, 0);
                key.mods = mods;
                assert_eq!(gate.decide(snapshot, &key), Decision::PASS, "{mods:?}");
                assert!(!gate.is_holding());
            }
        }
    }

    #[test]
    fn enter_passes_when_the_snapshot_is_not_ready() {
        let mut gate = Gate::new();
        assert_eq!(gate.decide(None, &down(ENTER, KeyKind::Enter, 0)), Decision::PASS);
        assert_eq!(gate.decide(None, &up(ENTER, KeyKind::Enter, 40)), Decision::PASS);
    }

    #[test]
    fn a_blocked_enter_stays_blocked_even_if_the_snapshot_goes_stale() {
        let mut gate = Gate::new();
        gate.decide(hinting_and_blocking(), &down(ENTER, KeyKind::Enter, 0));
        assert_eq!(gate.decide(None, &up(ENTER, KeyKind::Enter, 40)), Decision::of(Verdict::Block));
    }

    #[test]
    fn escape_is_swallowed_only_while_the_hint_is_visible() {
        let mut gate = Gate::new();
        assert_eq!(
            gate.decide(hinting(), &down(ESCAPE, KeyKind::Escape, 0)),
            Decision::with(Verdict::Block, Intent::Dismiss)
        );
        assert_eq!(gate.decide(idle(), &up(ESCAPE, KeyKind::Escape, 40)), Decision::of(Verdict::Block));

        assert_eq!(gate.decide(idle(), &down(ESCAPE, KeyKind::Escape, 100)), Decision::PASS);
        assert_eq!(gate.decide(idle(), &up(ESCAPE, KeyKind::Escape, 140)), Decision::PASS);

        let mut with_shift = down(ESCAPE, KeyKind::Escape, 200);
        with_shift.mods.shift = true;
        assert_eq!(gate.decide(hinting(), &with_shift), Decision::PASS);
    }

    #[test]
    fn two_lone_shift_taps_convert_on_the_second_release() {
        let mut gate = Gate::new();
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 0, 80), Decision::with(Verdict::Pass, Intent::ShiftTap));
        assert!(!gate.is_holding());
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 80), Decision::with(Verdict::Pass, Intent::Convert));
        assert!(gate.is_holding());
    }

    #[test]
    fn left_and_right_shift_both_count() {
        let mut gate = Gate::new();
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 0, 80).intent, Some(Intent::ShiftTap));
        assert_eq!(tap(&mut gate, hinting(), RSHIFT, 200, 80).intent, Some(Intent::Convert));
    }

    #[test]
    fn the_gap_between_taps_is_limited_to_400_ms() {
        // 第一下在 80 放開。第二下在 480 按下：間隔剛好 400，算。
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 80);
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 480, 50).intent, Some(Intent::Convert));

        // 第二下在 481 按下：間隔 401，不算，這一下變成新的第一下。
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 80);
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 481, 50).intent, Some(Intent::ShiftTap));
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 700, 50).intent, Some(Intent::Convert));
    }

    #[test]
    fn holding_shift_too_long_is_not_a_tap() {
        let mut gate = Gate::new();
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 0, 401), Decision::PASS);
        // 前一下不算，所以這一下是第一下。
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 500, 400).intent, Some(Intent::ShiftTap));
        // 第二下按太久也不算。
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 1000, 401), Decision::PASS);
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 1500, 50).intent, Some(Intent::ShiftTap));
    }

    #[test]
    fn another_key_between_the_taps_cancels_the_double_tap() {
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 50);
        gate.decide(hinting(), &down(KEY_A, letter('a'), 100));
        gate.decide(hinting(), &up(KEY_A, letter('a'), 140));
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 50).intent, Some(Intent::ShiftTap));

        // Ctrl 也算其他按鍵。
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 50);
        gate.decide(hinting(), &down(LCTRL, KeyKind::Modifier, 100));
        gate.decide(hinting(), &up(LCTRL, KeyKind::Modifier, 140));
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 50).intent, Some(Intent::ShiftTap));

        // 滑鼠點擊也會打斷。
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 50);
        gate.on_mouse_down();
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 50).intent, Some(Intent::ShiftTap));
    }

    #[test]
    fn shift_used_to_type_a_capital_is_not_a_tap() {
        let mut gate = Gate::new();
        gate.decide(hinting(), &down(LSHIFT, KeyKind::Shift, 0));
        let mut capital = down(KEY_A, KeyKind::Char(Key::Shifted('A')), 40);
        capital.mods.shift = true;
        gate.decide(hinting(), &capital);
        gate.decide(hinting(), &up(KEY_A, KeyKind::Char(Key::Shifted('A')), 80));
        assert_eq!(gate.decide(hinting(), &up(LSHIFT, KeyKind::Shift, 120)), Decision::PASS);
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 50).intent, Some(Intent::ShiftTap));
    }

    #[test]
    fn shift_pressed_while_ctrl_alt_or_win_is_held_is_not_a_tap() {
        // 按住 Alt 點兩下 Shift 是切換輸入語言的組合鍵，不是「連按兩下 Shift」（兩次單獨按放）。
        let held_modifiers = [
            Modifiers { alt: true, ..Modifiers::NONE },
            Modifiers { ctrl: true, ..Modifiers::NONE },
            Modifiers { win: true, ..Modifiers::NONE },
        ];
        for held in held_modifiers {
            let mut gate = Gate::new();
            for start in [0, 200] {
                let press = KeyEvent { mods: held, ..down(LSHIFT, KeyKind::Shift, start) };
                assert_eq!(gate.decide(hinting(), &press), Decision::PASS, "{held:?}");
                let release = KeyEvent { mods: held, ..up(LSHIFT, KeyKind::Shift, start + 50) };
                assert_eq!(gate.decide(hinting(), &release), Decision::PASS, "{held:?}");
            }
            assert!(!gate.is_holding(), "{held:?}");
        }
    }

    #[test]
    fn pressing_both_shifts_together_is_not_a_tap() {
        let mut gate = Gate::new();
        gate.decide(hinting(), &down(LSHIFT, KeyKind::Shift, 0));
        gate.decide(hinting(), &down(RSHIFT, KeyKind::Shift, 20));
        assert_eq!(gate.decide(hinting(), &up(RSHIFT, KeyKind::Shift, 60)), Decision::PASS);
        assert_eq!(gate.decide(hinting(), &up(LSHIFT, KeyKind::Shift, 80)), Decision::PASS);
        assert_eq!(tap(&mut gate, hinting(), LSHIFT, 200, 50).intent, Some(Intent::ShiftTap));
    }

    #[test]
    fn auto_repeat_of_a_held_shift_does_not_restart_the_tap() {
        let mut gate = Gate::new();
        gate.decide(hinting(), &down(LSHIFT, KeyKind::Shift, 0));
        let mut repeat = down(LSHIFT, KeyKind::Shift, 380);
        repeat.repeat = true;
        gate.decide(hinting(), &repeat);
        // 從第一次按下算起已經超過 400 毫秒。
        assert_eq!(gate.decide(hinting(), &up(LSHIFT, KeyKind::Shift, 420)), Decision::PASS);
    }

    #[test]
    fn a_double_tap_without_a_visible_hint_does_nothing() {
        let mut gate = Gate::new();
        assert_eq!(tap(&mut gate, idle(), LSHIFT, 0, 50), Decision::PASS);
        assert_eq!(tap(&mut gate, idle(), LSHIFT, 150, 50), Decision::PASS);
        assert_eq!(tap(&mut gate, None, LSHIFT, 300, 50), Decision::PASS);
        assert_eq!(tap(&mut gate, None, LSHIFT, 450, 50), Decision::PASS);
        assert!(!gate.is_holding());
    }

    #[test]
    fn keys_pressed_during_conversion_are_held_with_their_repeats_and_releases() {
        let mut gate = Gate::new();
        tap(&mut gate, hinting(), LSHIFT, 0, 50);
        tap(&mut gate, hinting(), LSHIFT, 100, 50);
        assert!(gate.is_holding());

        assert_eq!(gate.decide(hinting(), &down(KEY_A, letter('a'), 160)), Decision::of(Verdict::Hold));
        let mut repeat = down(KEY_A, letter('a'), 190);
        repeat.repeat = true;
        assert_eq!(gate.decide(hinting(), &repeat), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(hinting(), &up(KEY_A, letter('a'), 200)), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(hinting(), &down(ENTER, KeyKind::Enter, 210)), Decision::of(Verdict::Hold));
    }

    #[test]
    fn modifiers_pressed_during_a_conversion_are_held_so_combinations_stay_whole() {
        // 轉換進行中按 Shift+Enter：兩個鍵都要暫存，補送時才仍然是 Shift+Enter，不會變成單獨的 Enter。
        let mut gate = Gate::new();
        gate.begin_hold();
        assert_eq!(gate.decide(idle(), &down(LSHIFT, KeyKind::Shift, 0)), Decision::of(Verdict::Hold));
        assert_eq!(gate.held_modifiers(), Modifiers { shift: true, ..Modifiers::NONE });
        let mut enter = down(ENTER, KeyKind::Enter, 20);
        enter.mods.shift = true;
        assert_eq!(gate.decide(idle(), &enter), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(idle(), &up(ENTER, KeyKind::Enter, 40)), Decision::of(Verdict::Hold));
        let mut repeat = down(LSHIFT, KeyKind::Shift, 50);
        repeat.repeat = true;
        assert_eq!(gate.decide(idle(), &repeat), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(idle(), &up(LSHIFT, KeyKind::Shift, 60)), Decision::of(Verdict::Hold));
        assert_eq!(gate.held_modifiers(), Modifiers::NONE);

        // Ctrl、Alt、Win 也一樣：放行的話，正在送的 Backspace 會變成 Ctrl+Backspace。
        let others = [
            (LCTRL, Modifiers { ctrl: true, ..Modifiers::NONE }),
            (LALT, Modifiers { alt: true, ..Modifiers::NONE }),
            (LWIN, Modifiers { win: true, ..Modifiers::NONE }),
        ];
        for (id, expected) in others {
            assert_eq!(gate.decide(idle(), &down(id, KeyKind::Modifier, 100)), Decision::of(Verdict::Hold), "{id:#x}");
            assert_eq!(gate.held_modifiers(), expected, "{id:#x}");
            assert_eq!(gate.decide(idle(), &up(id, KeyKind::Modifier, 120)), Decision::of(Verdict::Hold), "{id:#x}");
        }
        assert_eq!(gate.held_modifiers(), Modifiers::NONE);
    }

    #[test]
    fn a_modifier_that_was_down_before_the_conversion_keeps_passing() {
        // 系統已經知道它按著：連發與放開都要照常交出去，否則系統會以為它一直按著。
        for (id, kind) in [(LCTRL, KeyKind::Modifier), (LSHIFT, KeyKind::Shift)] {
            let mut gate = Gate::new();
            assert_eq!(gate.decide(idle(), &down(id, kind, 0)), Decision::PASS);
            gate.begin_hold();
            let mut repeat = down(id, kind, 30);
            repeat.repeat = true;
            assert_eq!(gate.decide(idle(), &repeat), Decision::PASS, "{id:#x}");
            assert_eq!(gate.held_modifiers(), Modifiers::NONE);
            assert_eq!(gate.decide(idle(), &up(id, kind, 60)), Decision::PASS, "{id:#x}");
        }
    }

    #[test]
    fn the_undo_hotkey_pressed_during_a_conversion_is_held_together_with_its_modifiers() {
        let mut gate = Gate::new();
        gate.begin_hold();
        gate.decide(idle(), &down(LCTRL, KeyKind::Modifier, 0));
        gate.decide(idle(), &down(LALT, KeyKind::Modifier, 10));
        // 系統還不知道 Ctrl 與 Alt 按著。主鍵放行的話會打出一個 u；一起暫存，補送時才是完整的快捷鍵。
        let mut hotkey = down(KEY_U, KeyKind::UndoHotkey, 20);
        hotkey.mods = Modifiers { ctrl: true, alt: true, ..Modifiers::NONE };
        assert_eq!(gate.decide(idle(), &hotkey), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(idle(), &up(KEY_U, KeyKind::UndoHotkey, 40)), Decision::of(Verdict::Hold));
    }

    #[test]
    fn the_undo_hotkey_passes_during_a_hold_when_the_system_already_has_its_modifiers() {
        // 修飾鍵是在暫存開始之前按下的：系統已經知道，主鍵要讓系統收到才會觸發還原。
        let mut gate = Gate::new();
        assert_eq!(gate.decide(idle(), &down(LCTRL, KeyKind::Modifier, 0)), Decision::PASS);
        assert_eq!(gate.decide(idle(), &down(LALT, KeyKind::Modifier, 10)), Decision::PASS);
        gate.begin_hold();
        let mut hotkey = down(KEY_U, KeyKind::UndoHotkey, 20);
        hotkey.mods = Modifiers { ctrl: true, alt: true, ..Modifiers::NONE };
        assert_eq!(gate.decide(idle(), &hotkey), Decision::PASS);
        assert_eq!(gate.decide(idle(), &up(KEY_U, KeyKind::UndoHotkey, 40)), Decision::PASS);
    }

    #[test]
    fn holding_the_undo_hotkey_down_does_not_repeat() {
        // 按住還原快捷鍵：程式會替使用者放開 Ctrl 與 Alt，之後主鍵的連發在系統看來是單獨的字元鍵，
        // 放行的話還原完的原文後面會多出一串 u。
        let mut gate = Gate::new();
        assert_eq!(gate.decide(idle(), &down(KEY_U, KeyKind::UndoHotkey, 0)), Decision::PASS);
        let mut repeat = down(KEY_U, letter('u'), 500);
        repeat.repeat = true;
        assert_eq!(gate.decide(idle(), &repeat), Decision::of(Verdict::Block));
        // 暫存期間也一樣：不能被暫存起來事後補送。
        gate.begin_hold();
        assert_eq!(gate.decide(idle(), &repeat), Decision::of(Verdict::Block));
        gate.release();
        // 修飾鍵還按著、仍然被認成快捷鍵的連發也吃掉，否則會重複觸發還原。
        let mut hotkey_repeat = down(KEY_U, KeyKind::UndoHotkey, 600);
        hotkey_repeat.repeat = true;
        assert_eq!(gate.decide(idle(), &hotkey_repeat), Decision::of(Verdict::Block));

        // 放開要照常交出去：它的按下已經交給系統了。
        assert_eq!(gate.decide(idle(), &up(KEY_U, letter('u'), 900)), Decision::PASS);
        // 放開之後再按，是新的一次按鍵，連發也照常。
        assert_eq!(gate.decide(idle(), &down(KEY_U, letter('u'), 1000)), Decision::PASS);
        let mut repeat = down(KEY_U, letter('u'), 1500);
        repeat.repeat = true;
        assert_eq!(gate.decide(idle(), &repeat), Decision::PASS);
    }

    #[test]
    fn a_key_pressed_before_the_hold_releases_normally() {
        let mut gate = Gate::new();
        assert_eq!(gate.decide(hinting(), &down(KEY_A, letter('a'), 0)), Decision::PASS);
        gate.begin_hold();
        // 它的按下已經交出去了，放開也要交出去，否則會卡鍵。
        assert_eq!(gate.decide(hinting(), &up(KEY_A, letter('a'), 50)), Decision::PASS);
    }

    #[test]
    fn after_release_held_keys_let_go_normally() {
        let mut gate = Gate::new();
        gate.begin_hold();
        assert_eq!(gate.decide(idle(), &down(KEY_A, letter('a'), 0)), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(idle(), &down(KEY_B, letter('b'), 10)), Decision::of(Verdict::Hold));
        assert_eq!(gate.decide(idle(), &up(KEY_A, letter('a'), 20)), Decision::of(Verdict::Hold));

        gate.release();
        assert!(!gate.is_holding());
        // b 的按下會被補送，所以實體的放開要照常放行。
        assert_eq!(gate.decide(idle(), &up(KEY_B, letter('b'), 40)), Decision::PASS);
        assert_eq!(gate.decide(idle(), &down(KEY_A, letter('a'), 60)), Decision::PASS);
    }

    #[test]
    fn a_double_tap_during_a_conversion_does_not_start_another() {
        let mut gate = Gate::new();
        gate.begin_hold();
        // 轉換進行中按的 Shift 和其他按鍵一樣先暫存，不會被當成另一次連按兩下。
        for start in [0, 100] {
            assert_eq!(gate.decide(hinting(), &down(LSHIFT, KeyKind::Shift, start)), Decision::of(Verdict::Hold));
            assert_eq!(gate.decide(hinting(), &up(LSHIFT, KeyKind::Shift, start + 50)), Decision::of(Verdict::Hold));
        }
    }

    #[test]
    fn key_sets_track_all_256_codes_independently() {
        let mut set = KeySet::default();
        for id in 0..=255u8 {
            assert!(!set.contains(id));
            set.insert(id);
            assert!(set.contains(id));
        }
        for id in (0..=255u8).step_by(2) {
            assert!(set.remove(id));
            assert!(!set.remove(id));
        }
        for id in 0..=255u8 {
            assert_eq!(set.contains(id), id % 2 == 1, "{id}");
        }
        set.clear();
        assert_eq!(set, KeySet::default());
    }
}
