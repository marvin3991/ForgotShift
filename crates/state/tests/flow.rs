//! 把攔截端的 [`Gate`]、背景的 [`Machine`] 和真實的引擎接在一起，照使用流程的狀態表逐格走一遍。
//!
//! 這裡模擬的是 app 之後要做的接線：每個按鍵先讓 `Gate` 用最新的狀態決定，再把結果交給 `Machine`；
//! `Machine` 傳回的動作由 [`Rig::dispatch`] 代替平台層執行。

use std::cell::RefCell;
use std::collections::HashSet;

use forgotshift_engine::{Engine, Key};
use forgotshift_state::key::{classify, vk};
use forgotshift_state::timing::{
    CONVERTED_NOTICE_MS, DOUBLE_SHIFT_MAX_GAP_MS, IDLE_RESET_MS, MAX_BUFFER_KEYS, MESSAGE_NOTICE_MS,
    SHIFT_TAP_MAX_HOLD_MS, UNDO_WINDOW_MS,
};
use forgotshift_state::{
    Action, Context, ConversionOutcome, ConversionPlan, Decision, EnterRule, Event, Gate, InputMode, Intent, KeyEvent,
    KeyKind, Machine, Message, Modifiers, OverlayTarget, PhaseKind, UndoPlan, Verdict,
};

/// 驗收用的長句：13 個音節、44 個按鍵。
const LONG: &str = "rup wu0 wu0 fu4cp3cl3ji3vu;3fm4ej/ m06n041j4";
const LONG_PREVIEW: &str = "今天天氣很好我想去公園散步";

/// 測試裡兩次按鍵之間隔多久、每個鍵按住多久。
const KEY_INTERVAL_MS: u64 = 80;
const KEY_HOLD_MS: u64 = 30;

const CTRL: Modifiers = Modifiers { ctrl: true, ..Modifiers::NONE };
const ALT: Modifiers = Modifiers { alt: true, ..Modifiers::NONE };
const WIN: Modifiers = Modifiers { win: true, ..Modifiers::NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::NONE };

const DONE: ConversionOutcome = ConversionOutcome::Done { ime_switched: true, user_keys_replayed: false };

/// 提示框收到 [`Action::ShowHint`] 之後怎麼回報。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Works,
    Fails,
    /// 一直沒有回報。
    Silent,
}

struct Rig {
    engine: Engine<'static>,
    no_hint: RefCell<HashSet<String>>,
    gate: Gate,
    machine: Machine,
    context: Context,
    caps_lock: bool,
    overlay: Overlay,
    now: u64,
    seq: u64,
    /// 還沒被測試檢查過的動作。
    actions: Vec<Action>,
}

impl Rig {
    /// 英文模式、不在擋 Enter 清單裡的程式。
    fn new() -> Rig {
        let mut rig = Rig {
            engine: Engine::with_builtin_dictionary(),
            no_hint: RefCell::new(HashSet::new()),
            gate: Gate::new(),
            machine: Machine::new(),
            context: Context { input_mode: InputMode::English, ..Context::default() },
            caps_lock: false,
            overlay: Overlay::Works,
            now: 1_000,
            seq: 0,
            actions: Vec::new(),
        };
        rig.feed(Event::Context(rig.context));
        rig
    }

    /// 英文模式、在擋 Enter 清單裡的程式（例如 LINE）。
    fn chat_app() -> Rig {
        let mut rig = Rig::new();
        rig.set_context(|context| context.app_blocks_enter = true);
        rig
    }

    fn set_context(&mut self, change: impl FnOnce(&mut Context)) {
        change(&mut self.context);
        self.feed(Event::Context(self.context));
    }

    fn feed(&mut self, event: Event) {
        let engine = &self.engine;
        let no_hint = &self.no_hint;
        let analyzer = |keys: &[Key]| engine.analyze(keys, &|raw: &str| no_hint.borrow().contains(raw));
        let actions = self.machine.handle(event, self.now, &analyzer);
        self.dispatch(actions);
    }

    /// 代替平台層執行動作。轉換與還原的結果由各個測試自己回報。
    fn dispatch(&mut self, actions: Vec<Action>) {
        for action in actions {
            self.actions.push(action.clone());
            match action {
                Action::ShowHint { .. } => match self.overlay {
                    Overlay::Works => self.feed(Event::OverlayShown { ok: true }),
                    Overlay::Fails => self.feed(Event::OverlayShown { ok: false }),
                    Overlay::Silent => {}
                },
                Action::Convert(_) | Action::Undo(_) => self.gate.begin_hold(),
                Action::ReleaseHeldKeys => self.gate.release(),
                Action::AddToNoHintList(raw) => {
                    self.no_hint.borrow_mut().insert(raw);
                }
                Action::ShowBlocked { .. } | Action::ShowConverted | Action::ShowMessage(_) | Action::HideOverlay => {}
            }
        }
    }

    /// 取出到目前為止還沒檢查過的動作。
    fn take(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    fn event(&self, id: u8, kind: KeyKind, down: bool, mods: Modifiers) -> KeyEvent {
        KeyEvent { id, kind, down, repeat: false, mods, caps_lock: self.caps_lock, time_ms: self.now }
    }

    /// 讓攔截端用最新的狀態決定，再交給狀態機。
    fn send(&mut self, key: KeyEvent) -> Decision {
        let decision = self.gate.decide(Some(self.machine.snapshot()), &key);
        self.deliver(key, decision);
        decision
    }

    fn deliver(&mut self, key: KeyEvent, decision: Decision) {
        self.seq += 1;
        self.feed(Event::Key { key, decision, seq: self.seq });
    }

    /// 按下再放開一個鍵。回傳按下時的決定。
    fn press(&mut self, id: u8, kind: KeyKind, mods: Modifiers) -> Decision {
        let decision = self.send(self.event(id, kind, true, mods));
        self.now += KEY_HOLD_MS;
        self.send(self.event(id, kind, false, mods));
        self.now += KEY_INTERVAL_MS - KEY_HOLD_MS;
        decision
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let (id, kind, shift) = key_for(c);
            if shift {
                self.send(self.event(LSHIFT, KeyKind::Shift, true, Modifiers::NONE));
                self.press(id, kind, SHIFT);
                self.send(self.event(LSHIFT, KeyKind::Shift, false, Modifiers::NONE));
            } else {
                self.press(id, kind, Modifiers::NONE);
            }
        }
    }

    fn enter(&mut self) -> Decision {
        self.press(ENTER, KeyKind::Enter, Modifiers::NONE)
    }

    fn escape(&mut self) -> Decision {
        self.press(ESCAPE, KeyKind::Escape, Modifiers::NONE)
    }

    fn backspace(&mut self) {
        self.press(BACKSPACE, KeyKind::Backspace, Modifiers::NONE);
    }

    /// 單獨按放一次 Shift。回傳放開時的決定。
    fn shift_tap(&mut self) -> Decision {
        self.send(self.event(LSHIFT, KeyKind::Shift, true, Modifiers::NONE));
        self.now += KEY_HOLD_MS;
        let decision = self.send(self.event(LSHIFT, KeyKind::Shift, false, Modifiers::NONE));
        self.now += KEY_INTERVAL_MS - KEY_HOLD_MS;
        decision
    }

    fn double_shift(&mut self) -> Decision {
        self.shift_tap();
        self.shift_tap()
    }

    /// 讓時間前進，並在每個到期時間送出 `Tick`，和 app 的計時器做的事一樣。
    fn advance(&mut self, ms: u64) {
        let target = self.now + ms;
        let mut ticks = 0;
        while let Some(deadline) = self.machine.next_deadline()
            && deadline <= target
        {
            ticks += 1;
            assert!(ticks < 50, "到期時間沒有前進：{deadline}");
            self.now = self.now.max(deadline);
            self.feed(Event::Tick);
        }
        self.now = target;
    }

    fn finish_conversion(&mut self, outcome: ConversionOutcome) {
        self.gate.release();
        self.feed(Event::ConversionFinished(outcome));
    }

    fn finish_undo(&mut self, ok: bool) {
        self.gate.release();
        self.feed(Event::UndoFinished { ok });
    }

    /// 打一段亂碼、連按兩下 Shift 轉換並完成。回傳轉換的內容。
    fn convert(&mut self, text: &str) -> ConversionPlan {
        self.type_text(text);
        self.double_shift();
        let plan = self.take().into_iter().find_map(|action| match action {
            Action::Convert(plan) => Some(plan),
            _ => None,
        });
        let plan = plan.expect("應該開始轉換");
        self.finish_conversion(DONE);
        assert_eq!(self.take(), [Action::ShowConverted]);
        assert_eq!(self.machine.phase(), PhaseKind::Converted);
        plan
    }

    fn undo_plan(&mut self) -> Option<UndoPlan> {
        self.take().into_iter().find_map(|action| match action {
            Action::Undo(plan) => Some(plan),
            _ => None,
        })
    }
}

const ENTER: u8 = 0x0D;
const ESCAPE: u8 = 0x1B;
const BACKSPACE: u8 = 0x08;
const LSHIFT: u8 = 0xA0;
const LEFT_ARROW: u8 = 0x25;
const TAB: u8 = 0x09;
const DELETE: u8 = 0x2E;
const INSERT: u8 = 0x2D;
const F5: u8 = 0x74;
const LCTRL: u8 = 0xA2;
const LALT: u8 = 0xA4;
const KEY_U: u8 = 0x55;

/// 找出能打出這個字元的按鍵：鍵碼、歸類、要不要按 Shift。
fn key_for(c: char) -> (u8, KeyKind, bool) {
    for shift in [false, true] {
        let wanted = if shift { Key::Shifted(c) } else { Key::Plain(c) };
        for code in 0u32..=0xFF {
            if classify(code, shift) == KeyKind::Char(wanted) {
                return (u8::try_from(code).unwrap(), KeyKind::Char(wanted), shift);
            }
        }
    }
    panic!("沒有按鍵能打出 {c:?}");
}

fn hint(preview: &str) -> Action {
    Action::ShowHint { preview: preview.to_owned() }
}

fn block(intent: Intent) -> Decision {
    Decision { verdict: Verdict::Block, intent: Some(intent) }
}

fn pass(intent: Intent) -> Decision {
    Decision { verdict: Verdict::Pass, intent: Some(intent) }
}

const HELD: Decision = Decision { verdict: Verdict::Hold, intent: None };

// ───────────────────────── 沒偵測到 → 提示中 ─────────────────────────

#[test]
fn the_hint_appears_at_the_second_syllable_and_follows_the_typing() {
    let mut rig = Rig::new();
    rig.type_text("su3cl");
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);

    rig.type_text("3");
    assert_eq!(rig.take(), [hint("你好")]);
    assert_eq!(rig.machine.phase(), PhaseKind::Hinting);
    let snapshot = rig.machine.snapshot();
    assert!(snapshot.can_convert);
    assert!(snapshot.swallow_escape);
    assert_eq!(snapshot.enter, EnterRule::Pass);

    rig.type_text("a87");
    assert_eq!(rig.take().last(), Some(&hint("你好嗎")));
}

#[test]
fn ordinary_english_never_shows_anything() {
    let mut rig = Rig::chat_app();
    rig.type_text("please send the quote today, thanks");
    assert_eq!(rig.take(), []);
    assert_eq!(rig.enter(), Decision::PASS);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

// ───────────────────────── 提示中 × Enter ─────────────────────────

#[test]
fn a_long_sentence_is_blocked_once_and_the_second_enter_converts() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    assert_eq!(rig.take().last(), Some(&hint(LONG_PREVIEW)));
    assert_eq!(rig.machine.snapshot().enter, EnterRule::Warn);

    assert_eq!(rig.enter(), block(Intent::Warn));
    assert_eq!(rig.take(), [Action::ShowBlocked { preview: LONG_PREVIEW.to_owned(), original: LONG.to_owned() }]);
    assert_eq!(rig.machine.phase(), PhaseKind::Blocked);
    assert_eq!(rig.machine.snapshot().enter, EnterRule::Convert);

    assert_eq!(rig.enter(), block(Intent::Convert));
    let plan = ConversionPlan { delete_count: 44, text: LONG_PREVIEW.to_owned(), replay_keys: String::new() };
    assert_eq!(rig.take(), [Action::Convert(plan)]);
    assert_eq!(rig.machine.phase(), PhaseKind::Converting);
    assert!(rig.gate.is_holding());

    rig.finish_conversion(DONE);
    assert_eq!(rig.take(), [Action::ShowConverted]);
    assert_eq!(rig.machine.phase(), PhaseKind::Converted);
    assert!(!rig.gate.is_holding());
    assert_eq!(rig.machine.buffered_keys(), 0);
}

#[test]
fn enter_is_sent_as_usual_in_a_program_that_is_not_listed() {
    let mut rig = Rig::new();
    rig.type_text(LONG);
    rig.take();
    assert_eq!(rig.machine.snapshot().enter, EnterRule::Pass);
    assert_eq!(rig.enter(), Decision::PASS);
    // 照送，提示消失。
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.machine.buffered_keys(), 0);
}

#[test]
fn two_syllables_show_a_hint_but_never_block_enter() {
    for text in ["m4 m6", "g4 vu4", "m3 m4", "ul 94"] {
        let mut rig = Rig::chat_app();
        rig.type_text(text);
        assert_eq!(rig.machine.phase(), PhaseKind::Hinting, "{text}");
        assert_eq!(rig.enter(), Decision::PASS, "{text}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle, "{text}");
    }
}

#[test]
fn enter_is_not_blocked_before_the_hint_is_confirmed_on_screen() {
    let mut rig = Rig::chat_app();
    rig.overlay = Overlay::Silent;
    rig.type_text(LONG);
    assert_eq!(rig.machine.phase(), PhaseKind::Hinting);
    let snapshot = rig.machine.snapshot();
    assert_eq!(snapshot.enter, EnterRule::Pass);
    assert!(!snapshot.can_convert);
    assert!(!snapshot.swallow_escape);

    // 連按兩下 Shift 也不轉換：畫面上沒有東西告訴使用者會發生什麼。
    assert_eq!(rig.double_shift(), Decision::PASS);
    assert_eq!(rig.enter(), Decision::PASS);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

#[test]
fn when_the_hint_cannot_be_drawn_detection_stops_until_the_next_reset() {
    let mut rig = Rig::chat_app();
    rig.overlay = Overlay::Fails;
    rig.type_text("su3cl3");
    assert_eq!(rig.take(), [hint("你好"), Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);

    // 之後繼續打也不再嘗試，Enter 照送。
    rig.type_text(LONG);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.buffered_keys(), 0);
    assert_eq!(rig.enter(), Decision::PASS);

    // Enter 是一次重新計算，之後恢復偵測。
    rig.overlay = Overlay::Works;
    rig.type_text("su3cl3");
    assert_eq!(rig.take(), [hint("你好")]);
}

#[test]
fn enter_with_a_modifier_is_sent_and_closes_the_hint() {
    for mods in [SHIFT, CTRL, ALT] {
        let mut rig = Rig::chat_app();
        rig.type_text(LONG);
        rig.take();
        assert_eq!(rig.press(ENTER, KeyKind::Enter, mods), Decision::PASS, "{mods:?}");
        assert_eq!(rig.take(), [Action::HideOverlay]);
        assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    }
}

#[test]
fn holding_enter_down_does_not_count_as_the_second_enter() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.take();
    assert_eq!(rig.send(rig.event(ENTER, KeyKind::Enter, true, Modifiers::NONE)), block(Intent::Warn));
    for _ in 0..5 {
        rig.now += 30;
        let mut repeat = rig.event(ENTER, KeyKind::Enter, true, Modifiers::NONE);
        repeat.repeat = true;
        assert_eq!(rig.send(repeat), Decision { verdict: Verdict::Block, intent: None });
    }
    assert_eq!(rig.send(rig.event(ENTER, KeyKind::Enter, false, Modifiers::NONE)).verdict, Verdict::Block);
    assert_eq!(rig.machine.phase(), PhaseKind::Blocked);
    assert_eq!(rig.take().len(), 1, "只有一次 ShowBlocked");
}

#[test]
fn enter_goes_through_when_the_snapshot_is_not_ready_in_time() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.take();
    // 攔截端等不到最新的狀態（等 30 毫秒，等不到就放行）。
    let key = rig.event(ENTER, KeyKind::Enter, true, Modifiers::NONE);
    let decision = rig.gate.decide(None, &key);
    assert_eq!(decision, Decision::PASS);
    rig.deliver(key, decision);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

#[test]
fn a_shifted_question_mark_is_part_of_the_sentence() {
    let mut rig = Rig::chat_app();
    rig.type_text("su35 2l4a87?");
    assert_eq!(rig.take().last(), Some(&hint("你知道嗎？")));
    assert_eq!(rig.enter(), block(Intent::Warn));
    assert_eq!(rig.enter(), block(Intent::Convert));
    let plan = ConversionPlan { delete_count: 12, text: "你知道嗎？".to_owned(), replay_keys: String::new() };
    assert_eq!(rig.take().last(), Some(&Action::Convert(plan)));
}

// ───────────────────────── 連按兩下 Shift ─────────────────────────

#[test]
fn a_double_shift_converts_from_the_hint_in_any_program() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    assert_eq!(rig.shift_tap(), pass(Intent::ShiftTap));
    assert_eq!(rig.take(), []);
    assert_eq!(rig.shift_tap(), pass(Intent::Convert));
    let plan = ConversionPlan { delete_count: 6, text: "你好".to_owned(), replay_keys: String::new() };
    assert_eq!(rig.take(), [Action::Convert(plan)]);
    assert!(rig.gate.is_holding());
}

#[test]
fn a_double_shift_converts_from_the_blocked_warning() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.enter();
    rig.take();
    assert_eq!(rig.double_shift(), pass(Intent::Convert));
    assert!(matches!(rig.take()[..], [Action::Convert(_)]));
}

#[test]
fn the_hint_survives_the_ime_flip_caused_by_the_first_shift() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    rig.shift_tap();
    // 微軟注音收到第一下 Shift，切到中文模式。
    rig.set_context(|context| context.input_mode = InputMode::Chinese);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Hinting);
    assert!(rig.machine.snapshot().can_convert);

    assert_eq!(rig.shift_tap(), pass(Intent::Convert));
    assert!(matches!(rig.take()[..], [Action::Convert(_)]));
}

#[test]
fn a_single_shift_that_switches_to_chinese_closes_the_hint_after_the_wait() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    let tapped_at = rig.now + KEY_HOLD_MS;
    rig.shift_tap();
    rig.set_context(|context| context.input_mode = InputMode::Chinese);

    let wait = DOUBLE_SHIFT_MAX_GAP_MS + SHIFT_TAP_MAX_HOLD_MS;
    rig.advance(tapped_at + wait - 1 - rig.now);
    assert_eq!(rig.take(), []);
    rig.advance(1);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.machine.buffered_keys(), 0);
}

#[test]
fn waiting_for_the_second_shift_does_not_excuse_the_other_preconditions() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    rig.shift_tap();
    // 等第二下的寬限只針對「輸入法剛被切到中文」，暫停、密碼欄等照樣立刻收掉。
    rig.set_context(|context| {
        context.input_mode = InputMode::Chinese;
        context.paused = true;
    });
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.shift_tap(), Decision::PASS);
}

#[test]
fn typing_right_after_a_single_shift_closes_the_hint_at_once_in_chinese_mode() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    rig.shift_tap();
    rig.set_context(|context| context.input_mode = InputMode::Chinese);
    rig.type_text("a");
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

/// 打一句夠長的亂碼、單按一下 Shift（輸入法切到中文），在等第二下的期間按 Enter 被擋下，再等到等待結束。
fn blocked_after_a_single_shift(rig: &mut Rig) {
    rig.type_text(LONG);
    rig.take();
    rig.shift_tap();
    rig.set_context(|context| context.input_mode = InputMode::Chinese);
    assert_eq!(rig.enter(), block(Intent::Warn));
    assert!(matches!(rig.take()[..], [Action::ShowBlocked { .. }]));
    rig.advance(DOUBLE_SHIFT_MAX_GAP_MS + SHIFT_TAP_MAX_HOLD_MS + 1);
}

#[test]
fn an_enter_blocked_while_waiting_for_the_second_shift_stays_blocked() {
    let mut rig = Rig::chat_app();
    blocked_after_a_single_shift(&mut rig);
    // Enter 已經被吃掉了：琥珀框要留著讓使用者決定，不能因為現在是中文模式就自己收掉。
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Blocked);

    // 再按一次 Enter 是轉換，不是把原文送出去。
    assert_eq!(rig.enter(), block(Intent::Convert));
    assert!(matches!(rig.take()[..], [Action::Convert(_)]));
}

#[test]
fn escape_still_keeps_the_original_from_a_warning_left_up_in_chinese_mode() {
    let mut rig = Rig::chat_app();
    blocked_after_a_single_shift(&mut rig);
    assert_eq!(rig.escape(), block(Intent::Dismiss));
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
    assert_eq!(rig.enter(), Decision::PASS);
}

#[test]
fn typing_in_chinese_mode_closes_a_warning_that_was_left_up() {
    for backspace in [false, true] {
        let mut rig = Rig::chat_app();
        blocked_after_a_single_shift(&mut rig);
        // 這時打的字是交給輸入法的，不會被累積：擋下的那一段和畫面上的文字對不上了，
        // 不能再讓 Enter 觸發轉換（會刪錯字）。
        if backspace {
            rig.backspace()
        } else {
            rig.type_text("a")
        }
        assert_eq!(rig.take(), [Action::HideOverlay], "backspace: {backspace}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle);
        assert_eq!(rig.machine.buffered_keys(), 0);
        assert_eq!(rig.enter(), Decision::PASS);
    }
}

#[test]
fn a_warning_left_up_in_chinese_mode_still_closes_when_another_precondition_fails() {
    let mut rig = Rig::chat_app();
    blocked_after_a_single_shift(&mut rig);
    rig.take();
    rig.set_context(|context| context.paused = true);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

#[test]
fn a_single_shift_changes_nothing_when_the_ime_stays_in_english() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    rig.shift_tap();
    rig.advance(2_000);
    assert_eq!(rig.take(), []);
    rig.type_text("a87");
    assert_eq!(rig.take().last(), Some(&hint("你好嗎")));
}

#[test]
fn a_double_shift_does_nothing_without_a_hint() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    assert_eq!(rig.double_shift(), Decision::PASS);
    assert_eq!(rig.take(), []);
    assert!(!rig.gate.is_holding());

    // 「已轉換」與「保留原文」也不處理。
    rig.convert("cl3a87");
    assert_eq!(rig.double_shift(), Decision::PASS);
    assert_eq!(rig.take(), []);

    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.escape();
    rig.take();
    assert_eq!(rig.double_shift(), Decision::PASS);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
}

// ───────────────────────── Esc 與保留原文 ─────────────────────────

#[test]
fn deleting_everything_after_keeping_the_original_starts_over() {
    let mut rig = Rig::chat_app();
    rig.type_text("su3cl3a87");
    rig.escape();
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
    rig.take();

    // 保留原文之後把整段刪掉：刪到比打過的還多，就是清空，之後重打要照常提示。
    for _ in 0.."su3cl3a87".len() + 1 {
        rig.backspace();
    }
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    rig.take();
    rig.type_text("su3cl3");
    assert_eq!(rig.take().last(), Some(&hint("你好")));
}

#[test]
fn deleting_part_of_a_kept_text_keeps_it_kept() {
    let mut rig = Rig::chat_app();
    rig.type_text("su3cl3a87");
    rig.escape();
    rig.take();

    // 只刪掉一部分、再補幾個字：還是同一段，不再提示。
    rig.backspace();
    rig.backspace();
    rig.type_text("87");
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
}

#[test]
fn escape_keeps_the_original_and_is_not_passed_to_the_program() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.take();
    assert_eq!(rig.escape(), block(Intent::Dismiss));
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);

    // 這一段不再提示。
    rig.type_text("su3cl3");
    rig.backspace();
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);

    // 第二個 Esc 不處理，照常交給程式；它也是一次重新計算。
    assert_eq!(rig.escape(), Decision::PASS);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

#[test]
fn after_keeping_the_original_enter_is_sent_and_detection_starts_over() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    assert_eq!(rig.enter(), block(Intent::Warn));
    assert_eq!(rig.escape(), block(Intent::Dismiss));
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
    rig.take();

    assert_eq!(rig.enter(), Decision::PASS);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);

    rig.type_text("su3cl3");
    assert_eq!(rig.take(), [hint("你好")]);
}

#[test]
fn kept_ends_after_a_long_pause() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.escape();
    rig.advance(IDLE_RESET_MS + 1);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.machine.next_deadline(), None);
}

// ───────────────────────── 已擋下 × 繼續打字 ─────────────────────────

#[test]
fn typing_after_a_blocked_enter_returns_to_the_hint() {
    let mut rig = Rig::chat_app();
    rig.type_text("ao6jp4wu6");
    assert_eq!(rig.enter(), block(Intent::Warn));
    rig.take();

    rig.type_text("su3");
    assert_eq!(rig.machine.phase(), PhaseKind::Hinting);
    assert_eq!(rig.take().last(), Some(&hint("沒問題你")));
    // 回到提示中之後，Enter 又是第一次。
    assert_eq!(rig.enter(), block(Intent::Warn));
    assert_eq!(rig.machine.phase(), PhaseKind::Blocked);
}

#[test]
fn the_hint_stays_confirmed_when_typing_resumes_after_a_block() {
    let mut rig = Rig::chat_app();
    rig.type_text("ao6jp4wu6");
    rig.enter();
    // 提示框已經在畫面上了。之後的更新即使還沒回報，也不能讓 Shift 兩下和 Esc 失效。
    rig.overlay = Overlay::Silent;
    rig.type_text("su3");
    let snapshot = rig.machine.snapshot();
    assert!(snapshot.can_convert);
    assert!(snapshot.swallow_escape);
    assert_eq!(snapshot.enter, EnterRule::Warn);
}

#[test]
fn backspace_in_the_blocked_state_also_returns_to_the_hint() {
    let mut rig = Rig::chat_app();
    rig.type_text("ao6jp4wu6");
    rig.enter();
    rig.take();
    rig.backspace();
    assert_eq!(rig.machine.phase(), PhaseKind::Hinting);
    assert_eq!(rig.take(), [hint("沒問")]);
    assert_eq!(rig.machine.snapshot().enter, EnterRule::Pass, "剩兩個音節，不擋");
}

// ───────────────────────── 重新計算 ─────────────────────────

#[test]
fn backspace_removes_one_key_and_reanalyzes() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.take();
    rig.backspace();
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.buffered_keys(), 5);
    rig.type_text("3");
    assert_eq!(rig.take(), [hint("你好")]);
}

#[test]
fn backspace_past_the_buffer_clears_and_never_panics() {
    let mut rig = Rig::new();
    rig.backspace();
    rig.type_text("su");
    for _ in 0..5 {
        rig.backspace();
    }
    assert_eq!(rig.machine.buffered_keys(), 0);
    assert_eq!(rig.take(), []);
    // 前面的字已經被刪到不知道哪裡，從頭算。
    rig.type_text("3cl3");
    assert_eq!(rig.take(), []);
}

#[test]
fn every_reset_event_clears_the_buffer_and_closes_the_hint() {
    type Reset = fn(&mut Rig);
    let resets: [(&str, Reset); 15] = [
        ("還原快捷鍵", |rig| rig.feed(Event::UndoHotkey)),
        ("點滑鼠", |rig| rig.feed(Event::MouseDown)),
        ("切換視窗或欄位", |rig| rig.feed(Event::FocusChanged)),
        ("方向鍵", |rig| {
            rig.press(LEFT_ARROW, KeyKind::Navigation, Modifiers::NONE);
        }),
        ("Tab", |rig| {
            rig.press(TAB, KeyKind::Navigation, Modifiers::NONE);
        }),
        ("Delete", |rig| {
            rig.press(DELETE, KeyKind::Navigation, Modifiers::NONE);
        }),
        ("Ctrl+V", |rig| {
            rig.press(0x56, KeyKind::Char(Key::Plain('v')), CTRL);
        }),
        // 另一組貼上的按鍵。它不含 Ctrl、Alt、Win，但效果和 Ctrl+V 相同：畫面上多了不是打出來的字。
        ("Shift+Insert", |rig| {
            rig.press(INSERT, KeyKind::Other, SHIFT);
        }),
        ("Alt+D", |rig| {
            rig.press(0x44, KeyKind::Char(Key::Plain('d')), ALT);
        }),
        ("Win+R", |rig| {
            rig.press(0x52, KeyKind::Char(Key::Plain('r')), WIN);
        }),
        ("Ctrl+Backspace", |rig| {
            rig.press(BACKSPACE, KeyKind::Backspace, CTRL);
        }),
        ("Ctrl+F5", |rig| {
            rig.press(F5, KeyKind::Other, CTRL);
        }),
        ("其他程式送出的字元", |rig| rig.feed(Event::ForeignKey(KeyKind::Char(Key::Plain('a'))))),
        ("其他程式送出的 Unicode 文字", |rig| rig.feed(Event::ForeignKey(KeyKind::Text))),
        ("停頓超過 30 秒", |rig| rig.advance(IDLE_RESET_MS + 1)),
    ];
    for (name, reset) in resets {
        let mut rig = Rig::new();
        rig.type_text("su3cl3");
        rig.take();
        reset(&mut rig);
        assert_eq!(rig.take(), [Action::HideOverlay], "{name}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle, "{name}");
        assert_eq!(rig.machine.buffered_keys(), 0, "{name}");
        assert_eq!(rig.machine.next_deadline(), None, "{name}");

        // 沒有提示、只累積了一個音節時也要清空，否則下一個音節會湊成提示。
        let mut rig = Rig::new();
        rig.type_text("su3");
        reset(&mut rig);
        rig.type_text("cl3");
        assert_eq!(rig.take(), [], "{name}");
    }
}

#[test]
fn keys_that_do_not_change_the_text_leave_the_hint_alone() {
    type Harmless = fn(&mut Rig);
    let harmless: [(&str, Harmless); 6] = [
        ("單獨按 Ctrl", |rig| {
            rig.press(LCTRL, KeyKind::Modifier, Modifiers::NONE);
        }),
        ("F5", |rig| {
            rig.press(F5, KeyKind::Other, Modifiers::NONE);
        }),
        ("其他程式送出的功能鍵", |rig| rig.feed(Event::ForeignKey(KeyKind::Other))),
        ("其他程式送出的修飾鍵", |rig| rig.feed(Event::ForeignKey(KeyKind::Modifier))),
        ("停頓剛好 30 秒", |rig| rig.advance(IDLE_RESET_MS - KEY_INTERVAL_MS)),
        ("時間到的通知", |rig| rig.feed(Event::Tick)),
    ];
    for (name, action) in harmless {
        let mut rig = Rig::new();
        rig.type_text("su3cl3");
        rig.take();
        action(&mut rig);
        assert_eq!(rig.take(), [], "{name}");
        assert_eq!(rig.machine.phase(), PhaseKind::Hinting, "{name}");
        assert_eq!(rig.machine.buffered_keys(), 6, "{name}");
    }
}

#[test]
fn the_pause_is_measured_from_the_last_key() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    rig.advance(IDLE_RESET_MS - KEY_INTERVAL_MS);
    // 距離最後一個按鍵剛好 30 秒：還沒「超過」，下一個鍵接得上。
    rig.type_text("cl3");
    assert_eq!(rig.take(), [hint("你好")]);
}

// ───────────────────────── 偵測的前提 ─────────────────────────

#[test]
fn nothing_is_detected_when_a_precondition_fails() {
    type Change = fn(&mut Context);
    let changes: [(&str, Change); 6] = [
        ("中文模式", |context| context.input_mode = InputMode::Chinese),
        ("輸入法狀態不明", |context| context.input_mode = InputMode::Unknown),
        ("密碼欄", |context| context.password_field = true),
        ("全螢幕", |context| context.fullscreen = true),
        ("停用的程式", |context| context.app_disabled = true),
        ("暫停", |context| context.paused = true),
    ];
    for (name, change) in changes {
        let mut rig = Rig::chat_app();
        rig.set_context(change);
        rig.type_text(LONG);
        assert_eq!(rig.take(), [], "{name}");
        assert_eq!(rig.machine.buffered_keys(), 0, "{name}：不該累積按鍵");
        assert_eq!(rig.enter(), Decision::PASS, "{name}");
        assert_eq!(rig.double_shift(), Decision::PASS, "{name}");

        // 提示顯示到一半前提變了：立刻收掉。
        let mut rig = Rig::chat_app();
        rig.type_text(LONG);
        rig.take();
        rig.set_context(change);
        assert_eq!(rig.take(), [Action::HideOverlay], "{name}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle, "{name}");
        assert_eq!(rig.enter(), Decision::PASS, "{name}");
    }
}

#[test]
fn a_fresh_machine_detects_nothing_until_it_is_told_the_input_mode() {
    let engine = Engine::with_builtin_dictionary();
    let analyzer = |keys: &[Key]| engine.analyze(keys, &|_| false);
    let mut machine = Machine::new();
    let mut gate = Gate::new();
    for (index, c) in LONG.chars().enumerate() {
        let (id, kind, _) = key_for(c);
        let time_ms = 100 * index as u64;
        let key = KeyEvent { id, kind, down: true, repeat: false, mods: Modifiers::NONE, caps_lock: false, time_ms };
        let decision = gate.decide(Some(machine.snapshot()), &key);
        assert_eq!(machine.handle(Event::Key { key, decision, seq: index as u64 }, time_ms, &analyzer), []);
    }
    assert_eq!(machine.buffered_keys(), 0);
}

#[test]
fn caps_lock_stops_detection_and_closes_the_hint() {
    let mut rig = Rig::chat_app();
    rig.type_text("su3cl3");
    rig.take();
    rig.caps_lock = true;
    rig.type_text("a");
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.buffered_keys(), 0);
    rig.type_text(LONG);
    assert_eq!(rig.take(), []);

    rig.caps_lock = false;
    rig.type_text("su3cl3");
    assert_eq!(rig.take(), [hint("你好")]);
}

// ───────────────────────── 轉換 ─────────────────────────

#[test]
fn english_before_the_gibberish_is_not_deleted() {
    let mut rig = Rig::new();
    let plan = rig.convert("line xu06xji4");
    assert_eq!(plan, ConversionPlan { delete_count: 8, text: "聯絡".to_owned(), replay_keys: String::new() });
}

#[test]
fn an_unfinished_syllable_is_deleted_and_typed_again_after_the_conversion() {
    let mut rig = Rig::new();
    let plan = rig.convert("su3cl3a");
    assert_eq!(plan, ConversionPlan { delete_count: 7, text: "你好".to_owned(), replay_keys: "a".to_owned() });

    rig.feed(Event::UndoHotkey);
    let undo = rig.undo_plan().unwrap();
    assert_eq!(undo, UndoPlan { delete_count: 2, cancel_composition: true, text: "su3cl3a".to_owned() });
}

#[test]
fn keys_typed_during_the_conversion_are_held_and_not_analyzed() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.take();

    for c in "ji3".chars() {
        let (id, kind, _) = key_for(c);
        assert_eq!(rig.press(id, kind, Modifiers::NONE), HELD);
    }
    assert_eq!(rig.enter(), HELD);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.buffered_keys(), 0);
    assert_eq!(rig.machine.snapshot().seq, rig.seq, "暫存的按鍵也要更新序號");

    // 補送過使用者的按鍵，就不能再還原（還原的條件是轉換後還沒有其他輸入）。
    rig.finish_conversion(ConversionOutcome::Done { ime_switched: true, user_keys_replayed: true });
    assert_eq!(rig.take(), [Action::ShowConverted]);
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)]);
}

/// 轉換或還原進行中打了這幾個字：每一個都被暫存。回傳它們的按下事件，之後由執行端補送。
fn typed_while_held(rig: &mut Rig, text: &str) -> Vec<KeyEvent> {
    let mut downs = Vec::new();
    for c in text.chars() {
        let (id, kind, _) = key_for(c);
        let down = rig.event(id, kind, true, Modifiers::NONE);
        assert_eq!(rig.send(down), HELD);
        assert_eq!(rig.send(rig.event(id, kind, false, Modifiers::NONE)), HELD);
        downs.push(down);
    }
    downs
}

#[test]
fn keys_replayed_after_a_cancelled_conversion_start_the_next_sentence() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.take();
    let held = typed_while_held(&mut rig, "su3");
    assert_eq!(rig.machine.buffered_keys(), 0);
    let seq = rig.machine.snapshot().seq;

    // 轉換取消，文字沒有動，暫存的按鍵補送到畫面上：它們接在原文後面，是下一句的開頭。
    rig.finish_conversion(ConversionOutcome::Cancelled);
    rig.take();
    for key in held {
        rig.feed(Event::Replayed(key));
    }
    assert_eq!(rig.machine.buffered_keys(), 3);
    assert_eq!(rig.machine.snapshot().seq, seq, "補送的按鍵不是攔截端新看到的，序號不能動");
    rig.type_text("cl3");
    assert_eq!(rig.take().last(), Some(&hint("你好")));
}

#[test]
fn keys_replayed_after_an_undo_are_counted_too() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.feed(Event::UndoHotkey);
    rig.take();
    let held = typed_while_held(&mut rig, "ji3");
    rig.finish_undo(true);
    rig.take();
    for key in held {
        rig.feed(Event::Replayed(key));
    }
    assert_eq!(rig.machine.buffered_keys(), 3);
}

#[test]
fn a_replayed_enter_or_command_resets_like_a_real_one() {
    let (v, v_kind, _) = key_for('v');
    // Enter，以及 Ctrl+V。
    for (id, kind, mods) in [(ENTER, KeyKind::Enter, Modifiers::NONE), (v, v_kind, CTRL)] {
        let mut rig = Rig::new();
        rig.type_text("su3cl3");
        rig.take();
        let key = rig.event(id, kind, true, mods);
        rig.feed(Event::Replayed(key));
        assert_eq!(rig.take(), [Action::HideOverlay]);
        assert_eq!(rig.machine.buffered_keys(), 0);
    }
}

#[test]
fn when_the_ime_cannot_be_switched_the_user_is_told() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.take();
    rig.finish_conversion(ConversionOutcome::Done { ime_switched: false, user_keys_replayed: false });
    assert_eq!(rig.take(), [Action::ShowMessage(Message::SwitchToChineseYourself)]);
    assert_eq!(rig.machine.phase(), PhaseKind::Converted);
    // 文字已經換了，還是可以還原。
    rig.feed(Event::UndoHotkey);
    assert!(rig.undo_plan().is_some());
}

#[test]
fn a_cancelled_or_failed_conversion_returns_to_idle() {
    for outcome in [ConversionOutcome::Cancelled, ConversionOutcome::Failed] {
        let mut rig = Rig::chat_app();
        rig.type_text(LONG);
        rig.enter();
        rig.enter();
        rig.take();
        rig.finish_conversion(outcome);
        assert_eq!(rig.take(), [Action::HideOverlay], "{outcome:?}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle);
        assert!(!rig.gate.is_holding());
        // 沒有可以還原的東西。
        rig.feed(Event::UndoHotkey);
        assert_eq!(rig.take(), []);
        assert_eq!(rig.enter(), Decision::PASS);
    }
}

#[test]
fn a_convert_decision_that_arrives_too_late_releases_the_held_keys() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.enter();
    let stale = rig.machine.snapshot();
    assert_eq!(stale.enter, EnterRule::Convert);
    rig.feed(Event::FocusChanged);
    rig.take();

    // 攔截端拿到的還是切換視窗之前的狀態。
    let key = rig.event(ENTER, KeyKind::Enter, true, Modifiers::NONE);
    let decision = rig.gate.decide(Some(stale), &key);
    assert_eq!(decision, block(Intent::Convert));
    assert!(rig.gate.is_holding());
    // 狀態機還沒處理到這個 Enter，使用者又打了一個字：攔截端先把它暫存起來。
    let (id, kind, _) = key_for('s');
    let typed = rig.event(id, kind, true, Modifiers::NONE);
    let typed_decision = rig.gate.decide(Some(stale), &typed);
    assert_eq!(typed_decision, HELD);

    rig.deliver(key, decision);
    assert_eq!(rig.take(), [Action::ReleaseHeldKeys]);
    assert!(!rig.gate.is_holding());
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);

    // 暫存的按鍵之後由本程式補送，補送的不會再傳進來，所以這裡不能把它算進去。
    rig.deliver(typed, typed_decision);
    assert_eq!(rig.machine.buffered_keys(), 0);
    assert_eq!(rig.take(), []);
}

#[test]
fn a_stray_conversion_result_is_ignored() {
    let mut rig = Rig::new();
    rig.feed(Event::ConversionFinished(DONE));
    rig.feed(Event::UndoFinished { ok: true });
    rig.feed(Event::OverlayShown { ok: false });
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    rig.type_text("su3cl3");
    assert_eq!(rig.take(), [hint("你好")]);
}

// ───────────────────────── 已轉換與還原 ─────────────────────────

#[test]
fn the_converted_notice_disappears_after_4_seconds() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    assert!(rig.machine.snapshot().swallow_escape);
    rig.advance(CONVERTED_NOTICE_MS - 1);
    assert_eq!(rig.take(), []);
    rig.advance(1);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Converted);
    assert!(!rig.machine.snapshot().swallow_escape);
}

#[test]
fn undo_puts_the_original_back_and_stops_hinting_that_string() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.advance(UNDO_WINDOW_MS - 1);
    rig.take();

    rig.feed(Event::UndoHotkey);
    let plan = UndoPlan { delete_count: 2, cancel_composition: false, text: "su3cl3".to_owned() };
    assert_eq!(rig.take(), [Action::Undo(plan)]);
    assert_eq!(rig.machine.phase(), PhaseKind::Undoing);
    assert!(rig.gate.is_holding());

    rig.finish_undo(true);
    assert_eq!(rig.take(), [Action::AddToNoHintList("su3cl3".to_owned())]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert!(!rig.gate.is_holding());

    // 再打同一段：不提示。
    rig.feed(Event::MouseDown);
    rig.type_text("su3cl3");
    assert_eq!(rig.take(), []);
    // 再按一次還原：沒有東西可以還原，也不顯示訊息。
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), []);
}

#[test]
fn undo_from_the_button_hides_the_notice_first() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.feed(Event::OverlayClick(OverlayTarget::UndoButton));
    let plan = UndoPlan { delete_count: 2, cancel_composition: false, text: "su3cl3".to_owned() };
    assert_eq!(rig.take(), [Action::HideOverlay, Action::Undo(plan)]);
}

#[test]
fn an_undo_that_did_not_run_says_so_and_adds_nothing_to_the_no_hint_list() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.feed(Event::UndoHotkey);
    rig.take();
    // 執行端發現已經不在同一個視窗，沒有動任何文字。這時要顯示「無法還原」。
    rig.finish_undo(false);
    assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert!(rig.no_hint.borrow().is_empty());

    // 這 30 秒內再按一次，和其他不能還原的情況一樣每次都說明，不能完全沒有反應。
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)]);

    rig.advance(MESSAGE_NOTICE_MS);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    rig.advance(UNDO_WINDOW_MS);
    assert_eq!(rig.machine.next_deadline(), None);
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [], "after the undo window it is just an unused hotkey");
}

#[test]
fn a_converted_notice_that_fails_to_draw_does_not_swallow_escape() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    assert!(rig.machine.snapshot().swallow_escape, "the notice is on screen");

    // 「已轉成中文」畫不出來：畫面上沒有東西，Esc 就不能被吃掉。還原的資格不受影響。
    rig.take();
    rig.feed(Event::OverlayShown { ok: false });
    assert_eq!(rig.take(), [Action::HideOverlay], "a box left over from before must not stay on screen");
    assert!(!rig.machine.snapshot().swallow_escape);
    rig.feed(Event::UndoHotkey);
    assert!(rig.undo_plan().is_some());
}

#[test]
fn undo_is_no_longer_offered_after_30_seconds() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.advance(UNDO_WINDOW_MS);
    rig.take();
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.next_deadline(), None);
}

#[test]
fn any_other_input_after_the_conversion_makes_undo_refuse() {
    type Input = fn(&mut Rig);
    let inputs: [(&str, Input); 8] = [
        ("繼續打字", |rig| rig.type_text("a")),
        ("Backspace", |rig| rig.backspace()),
        ("Enter", |rig| {
            rig.enter();
        }),
        ("方向鍵", |rig| {
            rig.press(LEFT_ARROW, KeyKind::Navigation, Modifiers::NONE);
        }),
        ("Ctrl+V", |rig| {
            rig.press(0x56, KeyKind::Char(Key::Plain('v')), CTRL);
        }),
        ("Shift+Insert", |rig| {
            rig.press(INSERT, KeyKind::Other, SHIFT);
        }),
        ("點滑鼠", |rig| rig.feed(Event::MouseDown)),
        ("切換視窗", |rig| rig.feed(Event::FocusChanged)),
    ];
    for (name, input) in inputs {
        let mut rig = Rig::new();
        rig.convert("su3cl3");
        let converted_at = rig.now;
        input(&mut rig);
        // 繼續打字會關閉提示。
        assert_eq!(rig.take(), [Action::HideOverlay], "{name}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle, "{name}");

        rig.feed(Event::UndoHotkey);
        assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)], "{name}");
        rig.advance(MESSAGE_NOTICE_MS);
        assert_eq!(rig.take(), [Action::HideOverlay], "{name}");

        // 過了 30 秒，連訊息都不顯示。
        rig.advance(converted_at + UNDO_WINDOW_MS - rig.now);
        rig.feed(Event::UndoHotkey);
        assert_eq!(rig.take(), [], "{name}");
    }
}

#[test]
fn pressing_the_undo_hotkey_itself_does_not_count_as_other_input() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    // 鍵盤攔截會先看到 Ctrl、Alt、U 三個鍵，系統之後才通知快捷鍵被按下。
    rig.send(rig.event(LCTRL, KeyKind::Modifier, true, Modifiers::NONE));
    rig.send(rig.event(LALT, KeyKind::Modifier, true, CTRL));
    let ctrl_alt = Modifiers { ctrl: true, alt: true, ..Modifiers::NONE };
    assert_eq!(rig.send(rig.event(KEY_U, KeyKind::UndoHotkey, true, ctrl_alt)), Decision::PASS);
    rig.send(rig.event(KEY_U, KeyKind::UndoHotkey, false, ctrl_alt));
    rig.send(rig.event(LALT, KeyKind::Modifier, false, CTRL));
    rig.send(rig.event(LCTRL, KeyKind::Modifier, false, Modifiers::NONE));
    assert_eq!(rig.take(), []);
    assert_eq!(rig.machine.phase(), PhaseKind::Converted);

    rig.feed(Event::UndoHotkey);
    assert!(rig.undo_plan().is_some());
}

#[test]
fn escape_closes_the_converted_notice_and_undo_still_works() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    assert_eq!(rig.escape(), block(Intent::Dismiss));
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Converted);

    // 提示已經關了，接下來的 Esc 照常交給程式，並且算是新的輸入。
    assert_eq!(rig.escape(), Decision::PASS);
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)]);
}

#[test]
fn enter_after_the_conversion_is_sent_as_usual() {
    let mut rig = Rig::chat_app();
    rig.convert(LONG);
    assert_eq!(rig.enter(), Decision::PASS);
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
}

#[test]
fn typing_after_the_conversion_starts_a_new_detection() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.type_text("ao6jp4wu6");
    assert_eq!(rig.take().last(), Some(&hint("沒問題")));
    let plan = rig.convert("");
    assert_eq!(plan.delete_count, 9);
}

#[test]
fn the_undo_hotkey_closes_a_new_hint_before_saying_it_cannot_undo() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.type_text("ao6jp4");
    assert_eq!(rig.take().last(), Some(&hint("沒問")));

    // 還原快捷鍵也是含 Ctrl、Alt、Win 的組合鍵，會清空累積的按鍵並關閉提示。
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [Action::HideOverlay, Action::ShowMessage(Message::CannotUndo)]);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.machine.buffered_keys(), 0);
    rig.advance(MESSAGE_NOTICE_MS);
    // 訊息顯示完，沒有提示可以畫回來。
    assert_eq!(rig.take(), [Action::HideOverlay]);
}

#[test]
fn the_undo_hotkey_does_not_carry_a_stray_key_into_the_next_sentence() {
    // 2026-12-29 實測遇到：轉換後打了一個字，按還原快捷鍵顯示「無法還原」，
    // 那個字留在累積裡，接著打的句子前半段拼不出音節，只提示得出後半的「早上」。
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.type_text("x");
    rig.take();
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), [Action::ShowMessage(Message::CannotUndo)]);
    assert_eq!(rig.machine.buffered_keys(), 0);

    rig.type_text("au/6wu0 yl3g;4");
    assert_eq!(rig.take().last(), Some(&hint("明天早上")));
}

#[test]
fn a_new_conversion_forgets_the_refusal_of_the_previous_one() {
    let mut rig = Rig::new();
    rig.convert("su3cl3");
    rig.type_text("ao6jp4wu6");
    rig.take();
    rig.convert("");
    rig.feed(Event::UndoHotkey);
    let plan = UndoPlan { delete_count: 3, cancel_composition: false, text: "ao6jp4wu6".to_owned() };
    assert_eq!(rig.undo_plan(), Some(plan));
    rig.finish_undo(true);
    rig.take();
    // 還原之後再按一次：前一次轉換的「無法還原」不該冒出來。
    rig.feed(Event::UndoHotkey);
    assert_eq!(rig.take(), []);
}

// ───────────────────────── 點提示框 ─────────────────────────

#[test]
fn clicking_the_preview_or_the_convert_button_converts() {
    for target in [OverlayTarget::Preview, OverlayTarget::ConvertButton] {
        let mut rig = Rig::new();
        rig.type_text("su3cl3");
        rig.take();
        rig.feed(Event::OverlayClick(target));
        assert!(matches!(rig.take()[..], [Action::Convert(_)]), "{target:?}");
        assert!(rig.gate.is_holding());

        let mut rig = Rig::chat_app();
        rig.type_text(LONG);
        rig.enter();
        rig.take();
        rig.feed(Event::OverlayClick(target));
        assert!(matches!(rig.take()[..], [Action::Convert(_)]), "{target:?}");
    }
}

#[test]
fn clicking_keep_keeps_the_original() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.enter();
    rig.take();
    rig.feed(Event::OverlayClick(OverlayTarget::KeepButton));
    assert_eq!(rig.take(), [Action::HideOverlay]);
    assert_eq!(rig.machine.phase(), PhaseKind::Kept);
    assert_eq!(rig.enter(), Decision::PASS);
}

#[test]
fn clicks_that_no_longer_apply_do_nothing() {
    let mut rig = Rig::new();
    for target in
        [OverlayTarget::Preview, OverlayTarget::ConvertButton, OverlayTarget::KeepButton, OverlayTarget::UndoButton]
    {
        rig.feed(Event::OverlayClick(target));
        assert_eq!(rig.take(), [], "{target:?}");
        assert_eq!(rig.machine.phase(), PhaseKind::Idle);
        assert!(!rig.gate.is_holding());
    }
}

// ───────────────────────── 其他 ─────────────────────────

#[test]
fn the_snapshot_reports_the_last_key_that_was_processed() {
    let mut rig = Rig::new();
    assert_eq!(rig.machine.snapshot().seq, 0);
    rig.type_text("su3");
    // 三個鍵，各有按下與放開。
    assert_eq!(rig.machine.snapshot().seq, 6);
    rig.feed(Event::MouseDown);
    assert_eq!(rig.machine.snapshot().seq, 6);
}

#[test]
fn the_buffer_never_grows_past_its_limit() {
    let mut rig = Rig::new();
    let (id, kind, _) = key_for('x');
    for _ in 0..MAX_BUFFER_KEYS + 10 {
        rig.send(rig.event(id, kind, true, Modifiers::NONE));
        rig.now += 20;
    }
    assert_eq!(rig.machine.buffered_keys(), 10);
    assert_eq!(rig.take(), []);
}

#[test]
fn every_deadline_is_cleared_once_it_has_passed() {
    let mut rig = Rig::chat_app();
    rig.type_text(LONG);
    rig.enter();
    rig.enter();
    rig.finish_conversion(DONE);
    rig.type_text("su3cl3");
    rig.shift_tap();
    rig.feed(Event::UndoHotkey);
    assert!(rig.machine.next_deadline().is_some());
    // `advance` 會在同一個到期時間被回報太多次時失敗。
    rig.advance(10 * IDLE_RESET_MS);
    assert_eq!(rig.machine.next_deadline(), None);
    assert_eq!(rig.machine.phase(), PhaseKind::Idle);
    assert_eq!(rig.machine.buffered_keys(), 0);
}

#[test]
fn virtual_key_constants_used_here_match_the_table() {
    assert_eq!(u32::from(ENTER), vk::RETURN);
    assert_eq!(u32::from(ESCAPE), vk::ESCAPE);
    assert_eq!(u32::from(BACKSPACE), vk::BACK);
    assert_eq!(u32::from(LSHIFT), vk::LSHIFT);
    assert_eq!(u32::from(LEFT_ARROW), vk::LEFT);
    assert_eq!(u32::from(TAB), vk::TAB);
    assert_eq!(u32::from(DELETE), vk::DELETE);
    assert_eq!(u32::from(LCTRL), vk::LCONTROL);
    assert_eq!(u32::from(LALT), vk::LMENU);
    assert_eq!(u32::from(KEY_U), vk::U);
}
