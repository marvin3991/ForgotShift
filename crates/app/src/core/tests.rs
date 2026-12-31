//! 用假的平台跑完整條流程：真的狀態機、真的引擎與內建詞庫、真的攔截端判斷（[`Gate`]）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use forgotshift_state::key::{classify, vk};
use forgotshift_state::{Decision, Gate, Intent, KeyEvent, Modifiers, Verdict};

use super::*;

const LINE: u32 = 1;
const NOTEPAD: u32 = 2;
const SETTINGS_WINDOW: u32 = 3;
/// Excel 的格線和儲存格的編輯框：同一個視窗裡的兩個輸入欄位。
const EXCEL_GRID: u32 = 4;
const EXCEL_EDIT: u32 = 5;

/// 輸入欄位屬於哪一個視窗。
fn window_of(focus: u32) -> u32 {
    if focus == EXCEL_EDIT { EXCEL_GRID } else { focus }
}

const KEY_HOLD_MS: u64 = 40;
const KEY_INTERVAL_MS: u64 = 120;

const CARET: ScreenRect = ScreenRect { left: 400, top: 300, right: 402, bottom: 320 };
const NEXT_LINE: ScreenRect = ScreenRect { left: 120, top: 324, right: 122, bottom: 344 };

const DONE: ConversionOutcome = ConversionOutcome::Done { ime_switched: true, user_keys_replayed: false };

struct Fake {
    now: u64,
    gate: Rc<RefCell<Gate>>,
    focus: Option<u32>,
    apps: HashMap<u32, &'static str>,
    mode: InputMode,
    password_style: bool,
    fullscreen: bool,
    /// [`Platform::locate`] 的答案。
    located: Option<Located>,
    locate_calls: usize,
    /// 背景查詢還沒被取走的答案。
    background: Option<Located>,
    background_requests: usize,
    shown: Vec<(Content, ScreenRect, u64)>,
    replied: usize,
    hides: usize,
    conversions: Vec<ConversionPlan>,
    conversion_outcome: ConversionOutcome,
    undos: Vec<(UndoPlan, usize)>,
    undo_ok: bool,
    /// 轉換或還原期間使用者接著打、事後補送回畫面上的按鍵。
    replayed: Vec<KeyEvent>,
    snapshot: Snapshot,
    saved_no_hint: Vec<Vec<String>>,
    logs: Vec<Code>,
    /// 每一筆記錄附的數字。
    log_details: Vec<Option<i64>>,
}

impl Platform for Fake {
    type Focus = u32;

    fn now_ms(&self) -> u64 {
        self.now
    }
    fn focus(&mut self) -> Option<u32> {
        self.focus
    }
    fn same_target(&self, a: &u32, b: &u32) -> bool {
        a == b
    }
    fn same_window(&self, a: &u32, b: &u32) -> bool {
        window_of(*a) == window_of(*b)
    }
    fn is_own_window(&self, focus: &u32) -> bool {
        *focus == SETTINGS_WINDOW
    }
    fn app_name(&mut self, focus: &u32) -> Option<String> {
        self.apps.get(focus).map(|&name| name.to_owned())
    }
    fn input_mode(&mut self, _: &u32) -> InputMode {
        self.mode
    }
    fn has_password_style(&mut self, _: &u32) -> bool {
        self.password_style
    }
    fn is_fullscreen(&mut self) -> bool {
        self.fullscreen
    }
    fn locate(&mut self, _: &u32) -> Option<Located> {
        self.locate_calls += 1;
        self.located
    }
    fn request_locate(&mut self, _: &u32) -> bool {
        self.background_requests += 1;
        true
    }
    fn take_located(&mut self) -> Option<Located> {
        self.background.take()
    }
    fn show(&mut self, content: &Content, anchor: ScreenRect, generation: u64) {
        self.shown.push((content.clone(), anchor, generation));
    }
    fn hide(&mut self) {
        self.hides += 1;
    }
    fn convert(&mut self, _: &u32, plan: &ConversionPlan) -> ConversionOutcome {
        self.conversions.push(plan.clone());
        self.gate.borrow_mut().release();
        self.conversion_outcome
    }
    fn undo(&mut self, _: &u32, plan: &UndoPlan, tail_len: usize) -> bool {
        self.undos.push((plan.clone(), tail_len));
        self.gate.borrow_mut().release();
        self.undo_ok
    }
    fn release_held_keys(&mut self) {
        self.gate.borrow_mut().release();
    }
    fn take_replayed_keys(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.replayed)
    }
    fn publish(&mut self, snapshot: Snapshot) {
        self.snapshot = snapshot;
    }
    fn no_hint_changed(&mut self, list: &NoHintList) {
        self.saved_no_hint.push(list.entries().to_vec());
    }
    fn log(&mut self, _: Module, code: Code, detail: Option<i64>) {
        self.logs.push(code);
        self.log_details.push(detail);
    }
}

/// 提示框收到顯示的要求之後怎麼回報。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Works,
    Fails,
    /// 一直沒有回報。
    Silent,
}

struct Rig {
    core: Core<Fake>,
    gate: Rc<RefCell<Gate>>,
    no_hint: SharedNoHint,
    overlay: Overlay,
    seq: u64,
}

impl Rig {
    /// 英文模式，焦點在 LINE（預設會擋 Enter 的程式）。
    fn new() -> Rig {
        let gate = Rc::new(RefCell::new(Gate::new()));
        let fake = Fake {
            now: 1_000,
            gate: Rc::clone(&gate),
            focus: Some(LINE),
            apps: HashMap::from([
                (LINE, "LINE.exe"),
                (NOTEPAD, "notepad.exe"),
                (SETTINGS_WINDOW, "ForgotShift.exe"),
                (EXCEL_GRID, "EXCEL.EXE"),
                (EXCEL_EDIT, "EXCEL.EXE"),
            ]),
            mode: InputMode::English,
            password_style: false,
            fullscreen: false,
            located: Some(Located { password: false, caret: Some(CARET) }),
            locate_calls: 0,
            background: None,
            background_requests: 0,
            shown: Vec::new(),
            replied: 0,
            hides: 0,
            conversions: Vec::new(),
            conversion_outcome: DONE,
            undos: Vec::new(),
            undo_ok: true,
            replayed: Vec::new(),
            snapshot: Snapshot::default(),
            saved_no_hint: Vec::new(),
            logs: Vec::new(),
            log_details: Vec::new(),
        };
        let no_hint: SharedNoHint = Arc::default();
        let core = Core::new(fake, Engine::with_builtin_dictionary(), Arc::clone(&no_hint));
        let mut rig = Rig { core, gate, no_hint, overlay: Overlay::Works, seq: 0 };
        rig.handle(Msg::SetApps { block_enter: vec!["line.exe".into()], disabled: vec!["KeePass.exe".into()] });
        rig.handle(Msg::SetHotkeyText("Ctrl+Alt+U".into()));
        rig.handle(Msg::Refresh);
        rig
    }

    fn fake(&mut self) -> &mut Fake {
        self.core.platform()
    }

    /// 處理一個訊息，並讓提示框回報之前還沒回報的顯示要求。
    fn handle(&mut self, msg: Msg) {
        self.core.handle(msg);
        loop {
            let fake = self.core.platform();
            let Some(&(_, _, generation)) = fake.shown.get(fake.replied) else { break };
            fake.replied += 1;
            match self.overlay {
                Overlay::Works => self.core.handle(Msg::OverlayShown { generation, ok: true }),
                Overlay::Fails => self.core.handle(Msg::OverlayShown { generation, ok: false }),
                Overlay::Silent => {}
            }
        }
    }

    fn event(&mut self, id: u8, kind: KeyKind, down: bool, mods: Modifiers) -> KeyEvent {
        KeyEvent { id, kind, down, repeat: false, mods, caps_lock: false, time_ms: self.fake().now }
    }

    /// 和鍵盤攔截做的一樣：用最新的狀態決定，再把事件交給背景執行緒。
    fn send(&mut self, key: KeyEvent) -> Decision {
        let snapshot = self.fake().snapshot;
        let decision = self.gate.borrow_mut().decide(Some(snapshot), &key);
        self.seq += 1;
        self.handle(Msg::Hook(HookEvent::Key { key, decision, seq: self.seq }));
        decision
    }

    /// 按下再放開一個鍵。回傳按下時的決定。
    fn press(&mut self, id: u8, kind: KeyKind) -> Decision {
        let down = self.event(id, kind, true, Modifiers::NONE);
        let decision = self.send(down);
        self.fake().now += KEY_HOLD_MS;
        let up = self.event(id, kind, false, Modifiers::NONE);
        self.send(up);
        self.fake().now += KEY_INTERVAL_MS - KEY_HOLD_MS;
        decision
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let (id, kind) = key_for(c);
            self.press(id, kind);
        }
    }

    fn enter(&mut self) -> Decision {
        self.press(vk::RETURN as u8, KeyKind::Enter)
    }

    /// 單獨按放一次 Shift。回傳放開時的決定。
    fn shift_tap(&mut self) -> Decision {
        let down = self.event(vk::LSHIFT as u8, KeyKind::Shift, true, Modifiers::NONE);
        self.send(down);
        self.fake().now += KEY_HOLD_MS;
        let up = self.event(vk::LSHIFT as u8, KeyKind::Shift, false, Modifiers::NONE);
        let decision = self.send(up);
        self.fake().now += KEY_INTERVAL_MS - KEY_HOLD_MS;
        decision
    }

    fn double_shift(&mut self) {
        self.shift_tap();
        self.shift_tap();
    }

    /// 讓時間前進，到期時送出 `Tick`，和背景執行緒的等待迴圈做的事一樣。
    fn advance(&mut self, ms: u64) {
        let target = self.fake().now + ms;
        let mut ticks = 0;
        while let Some(deadline) = self.core.next_deadline()
            && deadline <= target
        {
            ticks += 1;
            assert!(ticks < 50, "the deadline does not move forward: {deadline}");
            let fake = self.fake();
            fake.now = fake.now.max(deadline);
            self.handle(Msg::Tick);
        }
        self.fake().now = target;
    }

    fn switch_to(&mut self, window: u32) {
        self.fake().focus = Some(window);
        self.handle(Msg::FocusMaybeChanged);
    }

    /// 提示框最後一次被要求顯示的內容。
    fn last_shown(&mut self) -> Option<Content> {
        self.fake().shown.last().map(|(content, _, _)| content.clone())
    }

    fn shown_count(&mut self) -> usize {
        self.fake().shown.len()
    }
}

/// 找出不用按 Shift 就能打出這個字元的按鍵。
fn key_for(c: char) -> (u8, KeyKind) {
    let kind = KeyKind::Char(Key::Plain(c));
    let code = (0u32..=0xFF).find(|&code| classify(code, false) == kind);
    (u8::try_from(code.unwrap_or_else(|| panic!("no key types {c:?}"))).unwrap(), kind)
}

fn hint(preview: &str) -> Content {
    Content::Hint { preview: preview.to_owned() }
}

#[test]
fn typing_zhuyin_in_english_mode_shows_the_hint_at_the_caret() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    assert_eq!(rig.shown_count(), 0, "one syllable is below the hint threshold");
    rig.type_text("cl3");
    assert_eq!(rig.fake().shown, [(hint("你好"), CARET, 1)]);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    assert!(rig.fake().snapshot.can_convert, "the hint is confirmed on screen");
    assert_eq!(rig.fake().locate_calls, 1);
}

#[test]
fn the_position_is_looked_up_once_per_round_and_reused_while_typing() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3a8 ");
    assert!(rig.shown_count() >= 2, "the hint is updated as more is typed");
    assert_eq!(rig.fake().locate_calls, 1);
    assert!(rig.fake().shown.iter().all(|(_, anchor, _)| *anchor == CARET));
}

#[test]
fn enter_is_blocked_then_converts_in_a_chat_app() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3a8 ");
    let first = rig.enter();
    assert_eq!(first.verdict, Verdict::Block);
    assert_eq!(rig.core.phase(), PhaseKind::Blocked);
    assert!(matches!(rig.last_shown(), Some(Content::Blocked { .. })));

    let second = rig.enter();
    assert_eq!(second.verdict, Verdict::Block);
    assert_eq!(rig.fake().conversions.len(), 1);
    assert_eq!(rig.core.phase(), PhaseKind::Converted);
    assert_eq!(rig.last_shown(), Some(Content::Converted { hotkey: "Ctrl+Alt+U".into() }));
    assert!(!rig.gate.borrow().is_holding(), "held keys are released when the conversion ends");
}

#[test]
fn enter_is_not_blocked_outside_the_block_list() {
    let mut rig = Rig::new();
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3a8 ");
    assert!(matches!(rig.last_shown(), Some(Content::Hint { .. })), "the hint still shows");
    assert_eq!(rig.enter().verdict, Verdict::Pass);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn double_shift_converts_and_the_plan_matches_what_was_typed() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    let plan = rig.fake().conversions.pop().expect("a conversion starts");
    assert_eq!(plan, ConversionPlan { delete_count: 6, text: "你好".into(), replay_keys: String::new() });
    assert_eq!(rig.core.phase(), PhaseKind::Converted);
}

#[test]
fn undo_puts_the_text_back_and_remembers_not_to_hint_it_again() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3su");
    rig.double_shift();
    assert_eq!(rig.fake().conversions[0].replay_keys, "su");

    rig.handle(Msg::UndoHotkey);
    let (plan, tail_len) = rig.fake().undos.pop().expect("the undo runs");
    assert_eq!(plan, UndoPlan { delete_count: 2, cancel_composition: true, text: "su3cl3su".into() });
    assert_eq!(tail_len, 2, "the retyped tail has to be removed too");
    assert_eq!(rig.fake().saved_no_hint, [vec!["su3cl3".to_owned()]]);
    assert!(rig.no_hint.lock().unwrap().contains("su3cl3"));

    // 還原後輸入法回到英文模式，同一段按鍵不再提示。
    let before = rig.shown_count();
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), before);
}

#[test]
fn a_failed_undo_is_logged_and_nothing_is_added_to_the_list() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.fake().undo_ok = false;
    rig.handle(Msg::UndoHotkey);
    assert_eq!(rig.fake().undos.len(), 1);
    assert!(rig.fake().saved_no_hint.is_empty());
    assert_eq!(rig.fake().logs, [Code::UndoFailed]);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn a_conversion_without_the_ime_switch_tells_the_user_and_is_logged() {
    let mut rig = Rig::new();
    rig.fake().conversion_outcome = ConversionOutcome::Done { ime_switched: false, user_keys_replayed: false };
    rig.type_text("su3cl3");
    rig.double_shift();
    assert_eq!(rig.last_shown(), Some(Content::Notice { text: TEXT_SWITCH_YOURSELF.into() }));
    assert_eq!(rig.fake().logs, [Code::ImeSwitchFailed]);
}

#[test]
fn a_cancelled_conversion_hides_the_hint_without_logging() {
    let mut rig = Rig::new();
    rig.fake().conversion_outcome = ConversionOutcome::Cancelled;
    rig.type_text("su3cl3");
    rig.double_shift();
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert!(rig.fake().hides >= 1);
    assert!(rig.fake().logs.is_empty());
}

/// 轉換或還原進行中使用者接著打了這幾個字：它們被暫存，事後補送回畫面上。
fn replay_after_the_next_operation(rig: &mut Rig, text: &str) {
    let mut keys = Vec::new();
    for c in text.chars() {
        let (id, kind) = key_for(c);
        keys.push(rig.event(id, kind, true, Modifiers::NONE));
    }
    rig.fake().replayed = keys;
}

#[test]
fn keys_replayed_after_a_cancelled_conversion_count_toward_the_next_sentence() {
    let mut rig = Rig::new();
    rig.fake().conversion_outcome = ConversionOutcome::Cancelled;
    rig.type_text("su3cl3");
    replay_after_the_next_operation(&mut rig, "su3");
    rig.double_shift();
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    // 文字沒有動，補送的三個按鍵接在原文後面。再打三個就是下一句。
    let before = rig.shown_count();
    rig.type_text("cl3");
    assert!(rig.shown_count() > before, "a new hint appears");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn keys_replayed_after_a_finished_conversion_are_left_to_the_ime() {
    let mut rig = Rig::new();
    rig.fake().conversion_outcome = ConversionOutcome::Done { ime_switched: true, user_keys_replayed: true };
    rig.type_text("su3cl3");
    replay_after_the_next_operation(&mut rig, "su3");
    rig.double_shift();
    assert!(rig.fake().replayed.is_empty(), "they must not be left over for a later operation");
    // 轉換成功後輸入法已經是中文模式，補送的按鍵是交給輸入法的，不能拿來接著判斷。
    let before = rig.shown_count();
    rig.type_text("cl3");
    assert_eq!(rig.shown_count(), before, "nothing new is shown");
}

#[test]
fn keys_replayed_after_an_undo_count_toward_the_next_sentence() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3a8 ");
    rig.double_shift();
    replay_after_the_next_operation(&mut rig, "su3");
    rig.handle(Msg::UndoHotkey);
    assert_eq!(rig.fake().undos.len(), 1);
    let before = rig.shown_count();
    rig.type_text("cl3");
    assert!(rig.shown_count() > before, "a new hint appears");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn keys_replayed_when_a_conversion_never_started_count_toward_the_next_sentence() {
    let mut rig = Rig::new();
    replay_after_the_next_operation(&mut rig, "su3");
    // 攔截端照舊的狀態判定成轉換並開始暫存，但背景這邊已經沒有可以轉換的東西。
    let key = rig.event(vk::LSHIFT as u8, KeyKind::Shift, false, Modifiers::NONE);
    rig.seq += 1;
    let decision = Decision { verdict: Verdict::Pass, intent: Some(Intent::Convert) };
    rig.handle(Msg::Hook(HookEvent::Key { key, decision, seq: rig.seq }));
    assert!(rig.fake().conversions.is_empty());
    rig.type_text("cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn a_failed_conversion_is_logged() {
    let mut rig = Rig::new();
    rig.fake().conversion_outcome = ConversionOutcome::Failed;
    rig.type_text("su3cl3");
    rig.double_shift();
    assert_eq!(rig.fake().logs, [Code::ConversionFailed]);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn a_password_field_found_by_the_probe_stops_detection_for_that_field() {
    let mut rig = Rig::new();
    rig.fake().located = Some(Located { password: true, caret: Some(CARET) });
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);
    assert!(rig.core.context().password_field);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);

    // 同一個欄位繼續打也不再查、不再提示。
    rig.type_text("a8 su3cl3");
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().locate_calls, 1);

    // 換到別的欄位後恢復。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.switch_to(NOTEPAD);
    assert!(!rig.core.context().password_field);
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn a_standard_password_box_is_never_probed() {
    let mut rig = Rig::new();
    rig.fake().password_style = true;
    rig.handle(Msg::Refresh);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().locate_calls, 0);
}

#[test]
fn no_caret_means_no_hint_and_no_blocking_until_the_next_reset() {
    let mut rig = Rig::new();
    for located in [None, Some(Located { password: false, caret: None })] {
        rig.fake().located = located;
        let calls = rig.fake().locate_calls;
        rig.type_text("su3cl3a8 ");
        assert_eq!(rig.shown_count(), 0);
        // 第一次是打到第二個音節的時候。逾時的會隔一段時間再查一次（`ANCHOR_RETRY_MS`），
        // 確定沒有游標的不再查；兩種都不是每一個按鍵查一次。
        let lookups = rig.fake().locate_calls - calls;
        assert!((1..=2).contains(&lookups), "it is not asked again for every key: {lookups}");
        assert_eq!(rig.enter().verdict, Verdict::Pass, "畫不出提示就不攔截");
    }
    // Enter 送出之後重新計算，游標查得到就恢復提示。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

/// 逾時的那一次查詢有答覆了：對方又有回應。答覆的內容不重要，程式會自己重查一次。
fn late_answer_arrives(rig: &mut Rig) {
    rig.fake().background = Some(Located { password: false, caret: Some(CARET) });
    rig.handle(Msg::Located);
}

#[test]
fn a_lookup_that_times_out_shows_the_hint_once_the_field_answers_again() {
    let mut rig = Rig::new();
    // 查詢逾時：對方這一刻沒有回應。
    rig.fake().located = None;
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting, "the round is not given up");

    rig.type_text("a8 ");
    // 三個按鍵的時間裡最多再查一次（`ANCHOR_RETRY_MS`），不是每個按鍵都查。
    let calls = rig.fake().locate_calls;
    assert!(calls <= 2, "it does not wait on every key: {calls}");
    assert_eq!(rig.shown_count(), 0);

    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    late_answer_arrives(&mut rig);
    assert_eq!(rig.fake().locate_calls, calls + 1, "looked up again now that the field answers");
    assert_eq!(
        rig.fake().shown.last().map(|(content, anchor, _)| (content.clone(), *anchor)),
        Some((hint("你好嗎"), CARET)),
        "what was typed while waiting is in the hint"
    );
    assert_eq!(rig.fake().logs, []);
    assert_eq!(rig.enter().verdict, Verdict::Block, "the hint is on screen now");
}

#[test]
fn waiting_for_a_late_answer_ends_after_the_limit() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.enter();
    rig.enter();
    let logs = rig.fake().logs.len();

    rig.fake().located = None;
    rig.type_text("su3cl3");
    // 最後一個鍵按下時開始等，`type_text` 結束時已經過了一個按鍵的間隔。
    rig.advance(ANCHOR_WAIT_MAX_MS - KEY_INTERVAL_MS - 1);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting, "still within the limit");
    assert_eq!(rig.fake().logs.len(), logs);

    rig.advance(1);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.fake().logs[logs..], [Code::HintWithdrawn]);
    assert_eq!(rig.fake().log_details[logs..], [Some(Withdrawn::CaretLost as i64)]);

    // 放棄之後和查不到一樣：到重新計算之前不再查、不提示、不攔截。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    let (calls, shown) = (rig.fake().locate_calls, rig.shown_count());
    rig.type_text("a8 ");
    late_answer_arrives(&mut rig);
    assert_eq!(rig.fake().locate_calls, calls);
    assert_eq!(rig.shown_count(), shown);
    assert_eq!(rig.enter().verdict, Verdict::Pass);

    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn a_retry_that_times_out_again_does_not_extend_the_limit() {
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3");
    let half = ANCHOR_WAIT_MAX_MS / 2;
    rig.advance(half);
    let calls = rig.fake().locate_calls;
    late_answer_arrives(&mut rig);
    assert_eq!(rig.fake().locate_calls, calls + 1);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting, "still waiting");

    rig.advance(ANCHOR_WAIT_MAX_MS - half - KEY_INTERVAL_MS - 1);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    rig.advance(1);
    assert_eq!(rig.core.phase(), PhaseKind::Idle, "the limit counts from the first timeout");
}

#[test]
fn a_late_answer_that_still_has_no_caret_ends_the_round() {
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    rig.fake().located = Some(Located { password: false, caret: None });
    late_answer_arrives(&mut rig);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.shown_count(), 0);

    let calls = rig.fake().locate_calls;
    rig.advance(ANCHOR_WAIT_MAX_MS);
    assert_eq!(rig.fake().locate_calls, calls, "nothing is left waiting");
    assert_eq!(rig.fake().logs, [], "the caret was never found in this field");
}

#[test]
fn a_late_answer_can_still_discover_a_password_field() {
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3");

    rig.fake().located = Some(Located { password: true, caret: Some(CARET) });
    late_answer_arrives(&mut rig);
    assert!(rig.core.context().password_field);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.shown_count(), 0);
}

#[test]
fn a_round_that_ended_while_waiting_does_not_hold_up_the_next_one() {
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.enter().verdict, Verdict::Pass, "提示還沒畫出來就不攔截");

    // 下一句：對方有回應了，不用等上一輪那一次查詢的答覆。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));

    // 上一輪的答覆這時才到：不重查，也不重畫。
    let (calls, shown) = (rig.fake().locate_calls, rig.shown_count());
    late_answer_arrives(&mut rig);
    assert_eq!(rig.fake().locate_calls, calls);
    assert_eq!(rig.shown_count(), shown);
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn a_hand_over_while_waiting_looks_the_new_field_up_right_away() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.fake().located = None;
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);

    // 新的欄位有回應：不用等舊欄位那一次查詢的答覆。
    rig.fake().located = Some(Located { password: false, caret: Some(NEXT_LINE) });
    let (id, kind) = key_for('a');
    rig.press(id, kind);
    rig.switch_to(EXCEL_EDIT);
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(NEXT_LINE));
}

#[test]
fn a_hint_that_fails_to_draw_never_blocks_enter() {
    let mut rig = Rig::new();
    rig.overlay = Overlay::Fails;
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert!(rig.fake().logs.contains(&Code::OverlayShowFailed));
    assert_eq!(rig.enter().verdict, Verdict::Pass);
}

#[test]
fn a_hint_that_was_never_confirmed_does_not_block_or_convert() {
    let mut rig = Rig::new();
    rig.overlay = Overlay::Silent;
    rig.type_text("su3cl3a8 ");
    assert!(!rig.fake().snapshot.can_convert);
    assert_eq!(rig.enter().verdict, Verdict::Pass);
    assert!(rig.fake().conversions.is_empty());
}

#[test]
fn an_old_overlay_report_is_ignored() {
    let mut rig = Rig::new();
    rig.overlay = Overlay::Silent;
    rig.type_text("su3cl3a8 ");
    let latest = rig.fake().shown.last().unwrap().2;
    assert!(latest > 1);
    rig.handle(Msg::OverlayShown { generation: latest - 1, ok: true });
    assert!(!rig.fake().snapshot.can_convert, "only the newest content counts");
    rig.handle(Msg::OverlayShown { generation: latest, ok: true });
    assert!(rig.fake().snapshot.can_convert);
}

#[test]
fn chinese_or_unknown_input_mode_is_left_alone() {
    for mode in [InputMode::Chinese, InputMode::Unknown] {
        let mut rig = Rig::new();
        rig.fake().mode = mode;
        rig.handle(Msg::Refresh);
        rig.type_text("su3cl3a8 ");
        assert_eq!(rig.shown_count(), 0, "{mode:?}");
        assert_eq!(rig.fake().locate_calls, 0);
    }
}

#[test]
fn the_input_mode_is_confirmed_again_right_before_the_first_hint() {
    let mut rig = Rig::new();
    // 使用者用滑鼠以外的方式切到了中文模式，還沒有任何事件通知到。
    rig.fake().mode = InputMode::Chinese;
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().locate_calls, 0, "the caret is not looked up once the mode check fails");
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);
}

#[test]
fn the_input_mode_is_checked_again_shortly_after_shift_is_released() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    // 單獨按一下 Shift：微軟注音切到中文模式。
    rig.fake().mode = InputMode::Chinese;
    rig.shift_tap();
    assert_eq!(
        rig.core.context().input_mode,
        InputMode::English,
        "not asked before the input method had time to react"
    );
    assert_eq!(rig.core.next_deadline(), Some(rig.fake().now - (KEY_INTERVAL_MS - KEY_HOLD_MS) + IME_REQUERY_DELAY_MS));
    rig.advance(0);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese, "requeried within the key interval");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting, "still waiting for a possible second tap");

    // 沒有第二下：使用者自己切好了，提示收掉。
    rig.advance(1_000);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert!(rig.fake().hides >= 1);
}

#[test]
fn switching_windows_closes_the_hint_and_the_next_round_is_located_again() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.switch_to(NOTEPAD);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert!(rig.fake().hides >= 1);

    rig.fake().located = Some(Located { password: false, caret: Some(NEXT_LINE) });
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().locate_calls, 2);
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(NEXT_LINE));
}

#[test]
fn a_focus_notification_for_the_same_field_changes_nothing() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    let shown = rig.shown_count();
    rig.handle(Msg::FocusMaybeChanged);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    assert_eq!((rig.shown_count(), rig.fake().hides), (shown, 0));
}

#[test]
fn disabled_apps_and_our_own_windows_are_not_watched() {
    let mut rig = Rig::new();
    rig.handle(Msg::SetApps { block_enter: vec![], disabled: vec!["NOTEPAD.EXE".into()] });
    for window in [NOTEPAD, SETTINGS_WINDOW] {
        rig.switch_to(window);
        assert!(rig.core.context().app_disabled, "window {window}");
        rig.type_text("su3cl3a8 ");
        assert_eq!(rig.shown_count(), 0, "window {window}");
    }
    rig.switch_to(LINE);
    assert!(!rig.core.context().app_disabled);
    assert!(!rig.core.context().app_blocks_enter, "the block list was emptied");
}

#[test]
fn changing_the_lists_applies_to_the_current_window_at_once() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    rig.handle(Msg::SetApps { block_enter: vec![], disabled: vec!["LINE.exe".into()] });
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn pausing_closes_the_hint_and_resuming_brings_detection_back() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.handle(Msg::SetPaused(true));
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    let shown = rig.shown_count();
    rig.type_text("a8 su3cl3");
    assert_eq!(rig.shown_count(), shown);

    rig.handle(Msg::SetPaused(false));
    rig.enter();
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn fullscreen_games_and_presentations_are_left_alone() {
    let mut rig = Rig::new();
    rig.fake().fullscreen = true;
    rig.handle(Msg::Refresh);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.shown_count(), 0);
}

#[test]
fn no_foreground_window_means_no_detection() {
    let mut rig = Rig::new();
    rig.fake().focus = None;
    rig.handle(Msg::FocusMaybeChanged);
    assert_eq!(rig.core.context().input_mode, InputMode::Unknown);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.shown_count(), 0);
}

#[test]
fn the_hint_follows_the_input_line_when_it_wraps() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().background_requests, 0, "the position was just looked up");

    rig.advance(REANCHOR_INTERVAL_MS);
    rig.type_text("a8 ");
    assert_eq!(rig.fake().background_requests, 1);
    let content = rig.last_shown();

    // 同一行：位置只有左右變化，提示框不動。
    let shown = rig.shown_count();
    rig.fake().background =
        Some(Located { password: false, caret: Some(ScreenRect { left: 460, right: 462, ..CARET }) });
    rig.handle(Msg::Located);
    assert_eq!(rig.shown_count(), shown);

    // 換行了：用同樣的內容畫到新的位置。
    rig.advance(REANCHOR_INTERVAL_MS);
    rig.type_text("su3");
    let content_after = rig.last_shown();
    assert_ne!(content, content_after);
    rig.fake().background = Some(Located { password: false, caret: Some(NEXT_LINE) });
    let shown = rig.shown_count();
    rig.handle(Msg::Located);
    assert_eq!(rig.shown_count(), shown + 1);
    assert_eq!(
        rig.fake().shown.last().map(|(content, anchor, _)| (Some(content.clone()), *anchor)),
        Some((content_after, NEXT_LINE))
    );
}

#[test]
fn a_background_lookup_for_a_field_that_lost_focus_is_dropped() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.advance(REANCHOR_INTERVAL_MS);
    rig.type_text("a8 ");
    assert_eq!(rig.fake().background_requests, 1);

    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");
    let shown = rig.shown_count();
    rig.fake().background = Some(Located { password: true, caret: Some(NEXT_LINE) });
    rig.handle(Msg::Located);
    assert_eq!(rig.shown_count(), shown);
    assert!(!rig.core.context().password_field, "the answer was about the previous field");
}

#[test]
fn a_background_lookup_can_still_discover_a_password_field() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.advance(REANCHOR_INTERVAL_MS);
    rig.type_text("a8 ");
    rig.fake().background = Some(Located { password: true, caret: Some(CARET) });
    rig.handle(Msg::Located);
    assert!(rig.core.context().password_field);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn the_converted_notice_goes_away_by_itself() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    let hides = rig.fake().hides;
    rig.advance(forgotshift_state::timing::CONVERTED_NOTICE_MS);
    assert_eq!(rig.fake().hides, hides + 1);
}

#[test]
fn undo_after_more_typing_says_it_is_too_late() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.type_text("a");
    rig.handle(Msg::UndoHotkey);
    assert!(rig.fake().undos.is_empty());
    assert_eq!(rig.last_shown(), Some(Content::Notice { text: TEXT_CANNOT_UNDO.into() }));
}

#[test]
fn clicking_the_preview_converts() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.handle(Msg::OverlayClick(OverlayTarget::Preview));
    assert_eq!(rig.fake().conversions.len(), 1);
    assert_eq!(rig.core.phase(), PhaseKind::Converted);
}

#[test]
fn hook_problems_are_logged() {
    let mut rig = Rig::new();
    rig.handle(Msg::Hook(HookEvent::InstallFailed { code: 5 }));
    rig.handle(Msg::Hook(HookEvent::HoldTimedOut));
    assert_eq!(rig.fake().logs, [Code::HookInstallFailed, Code::HoldTimedOut]);
}

#[test]
fn new_user_phrases_take_effect_on_the_next_key() {
    let mut rig = Rig::new();
    let mut user = UserPhrases::new();
    let reading: Vec<_> =
        ["ㄋㄧˇ", "ㄏㄠˇ"].iter().map(|part| forgotshift_engine::Syllable::parse_zhuyin(part).unwrap()).collect();
    assert!(user.add_manual(&reading, "妳好"));
    rig.handle(Msg::SetUserPhrases(user));
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("妳好")));
}

#[test]
fn the_snapshot_keeps_up_with_every_key() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    let seq = rig.seq;
    assert_eq!(rig.fake().snapshot.seq, seq);
    rig.handle(Msg::Tick);
    assert_eq!(rig.fake().snapshot.seq, seq);
}

#[test]
fn an_idle_program_has_nothing_to_wake_up_for() {
    let mut rig = Rig::new();
    assert_eq!(rig.core.next_deadline(), None);
    rig.type_text("s");
    assert!(rig.core.next_deadline().is_some());
    rig.advance(forgotshift_state::timing::IDLE_RESET_MS + CONTEXT_POLL_MS + 1);
    assert_eq!(rig.core.next_deadline(), None, "no polling while nothing is being typed");
}

#[test]
fn each_round_of_hints_is_located_again_even_in_the_same_field() {
    let mut rig = Rig::new();
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(CARET));

    // Enter 送出後換到下一行，同一個欄位、沒有任何視窗切換。
    assert_eq!(rig.enter().verdict, Verdict::Pass);
    rig.fake().located = Some(Located { password: false, caret: Some(NEXT_LINE) });
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().locate_calls, 2);
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(NEXT_LINE));
}

#[test]
fn the_context_is_checked_again_shortly_after_a_mouse_click() {
    let mut rig = Rig::new();
    // 使用者用滑鼠點了工作列上的中英切換：沒有任何鍵盤事件。
    rig.fake().mode = InputMode::Chinese;
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    assert_eq!(rig.core.context().input_mode, InputMode::English, "not asked before the click had time to take effect");
    rig.advance(CLICK_REQUERY_DELAY_MS);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);
}

/// 按下一個字元鍵之後，Excel 把焦點從格線換到儲存格的編輯框。
fn type_first_key_into_excel(rig: &mut Rig, c: char) {
    let (id, kind) = key_for(c);
    rig.press(id, kind);
    rig.switch_to(EXCEL_EDIT);
}

#[test]
fn excel_moving_focus_to_the_cell_editor_keeps_the_first_key() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    type_first_key_into_excel(&mut rig, 's');
    rig.type_text("u3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "the first key is still part of the buffer");

    rig.double_shift();
    let plan = rig.fake().conversions.pop().expect("a conversion starts");
    assert_eq!(plan, ConversionPlan { delete_count: 6, text: "你好".into(), replay_keys: String::new() });
    assert_eq!(rig.fake().logs, [], "a hand-over is not worth a log line");
}

#[test]
fn a_hand_over_found_only_by_the_periodic_check_also_keeps_the_keys() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    // 沒有收到切換通知：靠打字期間的定期重查才發現。
    rig.fake().focus = Some(EXCEL_EDIT);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.last_shown(), Some(hint("你好嗎")));
}

#[test]
fn a_visible_hint_is_located_again_after_a_hand_over() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(CARET));

    rig.fake().located = Some(Located { password: false, caret: Some(NEXT_LINE) });
    let (id, kind) = key_for('a');
    rig.press(id, kind);
    rig.switch_to(EXCEL_EDIT);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    assert_eq!(rig.fake().shown.last().map(|(_, anchor, _)| *anchor), Some(NEXT_LINE), "shown where the caret is now");
    assert_eq!(rig.fake().hides, 0);
}

#[test]
fn moving_to_another_field_with_tab_or_the_mouse_still_starts_over() {
    // Tab：使用者自己換了欄位。
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.type_text("su3");
    rig.press(vk::TAB as u8, KeyKind::Navigation);
    rig.switch_to(EXCEL_EDIT);
    rig.type_text("cl3");
    assert_eq!(rig.shown_count(), 0, "one syllable in the new field is below the threshold");

    // 滑鼠點了同一個視窗裡的另一個欄位。
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.type_text("su3");
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    rig.switch_to(EXCEL_EDIT);
    rig.type_text("cl3");
    assert_eq!(rig.shown_count(), 0);
}

#[test]
fn a_field_change_long_after_the_last_key_is_not_a_hand_over() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    rig.advance(FOCUS_HANDOFF_MAX_MS + 1);
    rig.switch_to(EXCEL_EDIT);
    assert_eq!(rig.core.phase(), PhaseKind::Idle, "the keys were typed in the other field");
    assert!(rig.fake().hides >= 1);
}

#[test]
fn a_change_of_window_while_typing_starts_over_and_says_why_in_the_log() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    // 別的程式自己跳到前面，使用者沒有按別的鍵也沒有點滑鼠。
    rig.switch_to(NOTEPAD);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.fake().logs, [Code::HintWithdrawn]);
    assert_eq!(rig.fake().log_details, [Some(Withdrawn::FocusMoved as i64)]);
}

#[test]
fn switching_windows_on_purpose_is_not_logged() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    rig.switch_to(NOTEPAD);
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn a_short_gap_in_the_input_mode_does_not_close_the_hint() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    // 對方程式正在忙，輸入法狀態查不到。
    rig.fake().mode = InputMode::Unknown;
    rig.type_text("a8 ");
    rig.advance(CONTEXT_POLL_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    assert_eq!(rig.last_shown(), Some(hint("你好嗎")), "the hint keeps up with the typing");
    assert_eq!(rig.fake().hides, 0);

    // 查得到了，還是英文模式：照常轉換，並留下一筆紀錄。
    rig.fake().mode = InputMode::English;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.fake().logs, [Code::ModeBlipIgnored]);
    assert!(rig.fake().log_details[0].is_some_and(|ms| ms > 0 && ms < MODE_DOUBT_MS as i64));
    rig.double_shift();
    let plan = rig.fake().conversions.pop().expect("a conversion starts");
    assert_eq!(plan.delete_count, 9);
}

#[test]
fn an_input_mode_that_stays_unknown_closes_the_hint_after_the_grace_period() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.fake().mode = InputMode::Unknown;
    rig.handle(Msg::Refresh);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    rig.advance(MODE_DOUBT_MS - 1);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.core.context().input_mode, InputMode::Unknown);
    assert_eq!(rig.fake().logs, [Code::HintWithdrawn]);
    assert_eq!(rig.fake().log_details, [Some(Withdrawn::ModeUnknown as i64)]);

    // 之後不再每 60 毫秒查一次，也不再沿用英文。
    assert_eq!(rig.core.next_deadline(), None);
    rig.type_text("su3cl3");
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn a_gap_that_ends_in_chinese_mode_closes_the_hint_at_once() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.fake().mode = InputMode::Unknown;
    rig.handle(Msg::Refresh);
    rig.fake().mode = InputMode::Chinese;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);
}

#[test]
fn a_new_hint_waits_until_the_input_mode_can_be_read_again() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    rig.fake().mode = InputMode::Unknown;
    rig.type_text("cl3");
    assert_eq!(rig.shown_count(), 0, "顯示提示之前要確認輸入法狀態");
    assert_eq!(rig.fake().locate_calls, 0);
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);
    assert!(!rig.fake().snapshot.can_convert, "nothing on screen yet, so nothing to convert or block");

    rig.fake().mode = InputMode::English;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.last_shown(), Some(hint("你好")));
    assert!(rig.fake().snapshot.can_convert);
    assert_eq!(rig.fake().logs, [], "nothing was on screen, so there is nothing to report");
}

#[test]
fn a_new_hint_is_dropped_when_the_input_mode_never_comes_back() {
    let mut rig = Rig::new();
    rig.type_text("su3");
    rig.fake().mode = InputMode::Unknown;
    rig.type_text("cl3");
    rig.advance(MODE_DOUBT_MS);
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
}

#[test]
fn excel_entering_edit_mode_with_a_gap_in_the_input_mode_keeps_every_key() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    // 進入編輯的同時，輸入法狀態有一小段時間查不到。
    rig.fake().mode = InputMode::Unknown;
    type_first_key_into_excel(&mut rig, 's');
    rig.type_text("u3");
    rig.fake().mode = InputMode::English;
    rig.type_text("cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn keys_typed_while_a_new_excel_sheet_still_reports_chinese_mode_are_kept() {
    let mut rig = Rig::new();
    // 2026-12-28 實機追蹤到的時序：剛開的活頁簿，從格線讀到的是中文模式，實際上是英文模式。
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(EXCEL_GRID);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);

    // 打完第三個按鍵，編輯框才拿到焦點，從它讀到的是英文模式。中間沒有按過 Shift。
    rig.type_text("su3");
    assert_eq!(rig.shown_count(), 0);
    rig.fake().mode = InputMode::English;
    rig.switch_to(EXCEL_EDIT);
    rig.type_text("cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "the keys typed before the editor appeared still count");

    rig.double_shift();
    let plan = rig.fake().conversions.pop().expect("a conversion starts");
    assert_eq!(plan, ConversionPlan { delete_count: 6, text: "你好".into(), replay_keys: String::new() });
    assert_eq!(rig.fake().logs, [], "nothing was on screen while the reading was in doubt");
}

#[test]
fn typing_in_real_chinese_mode_shows_nothing_and_the_doubt_ends_quietly() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.shown_count(), 0, "寧可漏掉，也不要在正常打中文時跳出來");
    assert_eq!(rig.fake().locate_calls, 0);
    assert!(!rig.fake().snapshot.can_convert);

    rig.advance(MODE_DOUBT_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);
    assert_eq!(rig.fake().logs, [], "nothing was on screen, so nothing was withdrawn");
    assert_eq!(rig.core.next_deadline(), None, "an idle program has nothing to wake up for");

    // 同一段輸入不再給第二次寬限：讀到中文模式就照中文模式處理。
    rig.type_text("su3cl3");
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.shown_count(), 0);
}

#[test]
fn a_lone_shift_tap_during_the_doubt_means_the_earlier_keys_were_typed_in_chinese() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");

    // 使用者單獨按一下 Shift 切到英文模式：前面六個按鍵是真的在中文模式下打的，不能拿來提示。
    rig.shift_tap();
    rig.fake().mode = InputMode::English;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.context().input_mode, InputMode::English);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().logs, []);

    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "only what was typed after the switch");
}

#[test]
fn holding_shift_for_one_character_does_not_end_the_doubt() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3c");

    // 按著 Shift 打一個字元（例如問號）不會切換輸入法。
    let shift_down = rig.event(vk::LSHIFT as u8, KeyKind::Shift, true, Modifiers::NONE);
    rig.send(shift_down);
    let (id, kind) = key_for('l');
    let with_shift = Modifiers { shift: true, ..Modifiers::NONE };
    let down = rig.event(id, kind, true, with_shift);
    rig.send(down);
    let up = rig.event(id, kind, false, with_shift);
    rig.send(up);
    let shift_up = rig.event(vk::LSHIFT as u8, KeyKind::Shift, false, Modifiers::NONE);
    rig.send(shift_up);

    rig.fake().mode = InputMode::English;
    rig.type_text("3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn a_mouse_click_during_the_doubt_starts_over() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3");

    // 點擊可能是按了工作列上的中英切換。
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese, "back to what was actually read");
    rig.fake().mode = InputMode::English;
    rig.advance(CLICK_REQUERY_DELAY_MS);
    rig.type_text("cl3");
    assert_eq!(rig.shown_count(), 0, "one syllable after the click is below the threshold");
}

#[test]
fn keys_typed_before_a_new_window_reports_its_input_mode_count_once_it_says_english() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Unknown;
    rig.switch_to(NOTEPAD);
    assert_eq!(rig.core.context().input_mode, InputMode::Unknown);
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0, "nothing is shown before English mode is actually read");
    assert_eq!(rig.fake().locate_calls, 0);
    assert!(!rig.fake().snapshot.can_convert);

    rig.fake().mode = InputMode::English;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.last_shown(), Some(hint("你好")));
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn keys_typed_under_an_input_mode_that_stays_unreadable_are_dropped() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Unknown;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");
    rig.advance(MODE_DOUBT_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.core.context().input_mode, InputMode::Unknown);
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().logs, []);

    // 之後才查到英文模式：從這裡重新累積。
    rig.fake().mode = InputMode::English;
    rig.handle(Msg::Refresh);
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "only the keys typed after English mode was read");
}

#[test]
fn an_unknown_input_mode_is_asked_again_soon_but_not_forever() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Unknown;
    rig.switch_to(NOTEPAD);
    assert_eq!(rig.core.next_deadline(), Some(rig.fake().now + IME_REQUERY_DELAY_MS));
    rig.advance(MODE_DOUBT_MS + IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.next_deadline(), None, "an idle program has nothing to wake up for");

    // 過了觀察期，改成每次按鍵之後查一次。
    let (id, kind) = key_for('s');
    rig.press(id, kind);
    assert_eq!(rig.core.next_deadline(), Some(rig.fake().now - KEY_INTERVAL_MS + IME_REQUERY_DELAY_MS));
    rig.advance(0);
    assert_eq!(rig.core.next_deadline(), None, "asked once after the key, still unknown");
    rig.fake().mode = InputMode::English;
    rig.press(id, kind);
    rig.advance(0);
    assert_eq!(rig.core.context().input_mode, InputMode::English);
}

#[test]
fn losing_the_caret_in_a_field_where_it_was_found_before_is_logged() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.enter();
    rig.enter();
    let logs = rig.fake().logs.len();

    rig.fake().located = Some(Located { password: false, caret: None });
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().logs[logs..], [Code::HintWithdrawn]);
    assert_eq!(rig.fake().log_details[logs..], [Some(Withdrawn::CaretLost as i64)]);

    // 從來沒查到過游標的欄位不記：那是程式本來就不支援，不是異常。
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3");
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn a_password_field_or_fullscreen_found_while_hinting_is_logged() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.fake().fullscreen = true;
    rig.handle(Msg::Refresh);
    assert_eq!(rig.fake().log_details, [Some(Withdrawn::Fullscreen as i64)]);

    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.advance(REANCHOR_INTERVAL_MS);
    rig.type_text("a8 ");
    rig.fake().background = Some(Located { password: true, caret: Some(CARET) });
    rig.handle(Msg::Located);
    assert_eq!(rig.fake().log_details, [Some(Withdrawn::Password as i64)]);
}

#[test]
fn chinese_mode_without_a_shift_tap_is_logged_but_a_shift_tap_is_not() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.fake().mode = InputMode::Chinese;
    rig.handle(Msg::Refresh);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.fake().log_details, [Some(Withdrawn::ModeChinese as i64)]);

    // 使用者自己按 Shift 切到中文：正常操作，不記。
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.fake().mode = InputMode::Chinese;
    rig.shift_tap();
    rig.advance(1_000);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn a_hint_right_after_a_notice_is_still_checked_for_a_password_field() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    rig.type_text("a");
    rig.handle(Msg::UndoHotkey);
    assert_eq!(rig.last_shown(), Some(Content::Notice { text: TEXT_CANNOT_UNDO.into() }));

    // 「無法還原」還在畫面上，使用者接著在同一個視窗的密碼欄打字。
    rig.fake().located = Some(Located { password: true, caret: Some(CARET) });
    let shown = rig.shown_count();
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), shown, "the notice's position must not let a hint skip the password check");
    assert!(rig.core.context().password_field);
}

#[test]
fn typing_in_chinese_mode_right_after_a_notice_shows_no_hint() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.double_shift();
    // 轉換把輸入法切到中文模式了。
    rig.fake().mode = InputMode::Chinese;
    rig.type_text("a");
    rig.handle(Msg::UndoHotkey);
    assert_eq!(rig.last_shown(), Some(Content::Notice { text: TEXT_CANNOT_UNDO.into() }));

    // 接著正常打中文。剛開始打字的寬限期間先沿用英文累積按鍵，但提示要等讀到英文模式才顯示。
    let shown = rig.shown_count();
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), shown, "the notice's position must not let a hint skip the input mode check");
}

#[test]
fn a_lone_shift_tap_during_the_doubt_drops_the_earlier_keys_even_when_english_is_already_read() {
    let mut rig = Rig::new();
    rig.fake().mode = InputMode::Chinese;
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");

    // 單獨按一下 Shift 切到英文模式。放開的事件輪到背景處理時，輸入法已經切好了。
    let down = rig.event(vk::LSHIFT as u8, KeyKind::Shift, true, Modifiers::NONE);
    rig.send(down);
    rig.fake().mode = InputMode::English;
    rig.fake().now += KEY_HOLD_MS;
    let up = rig.event(vk::LSHIFT as u8, KeyKind::Shift, false, Modifiers::NONE);
    rig.send(up);
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.context().input_mode, InputMode::English);
    assert_eq!(rig.core.phase(), PhaseKind::Idle);
    assert_eq!(rig.shown_count(), 0, "those six keys were typed in Chinese mode");
    assert_eq!(rig.fake().logs, []);

    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "only what was typed after the switch");
}

#[test]
fn a_blocked_box_that_fails_to_draw_stops_blocking() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    // 提示畫得出來，但 Enter 被擋下之後的琥珀框畫不出來。
    rig.overlay = Overlay::Fails;
    assert_eq!(rig.enter().verdict, Verdict::Block);
    assert_eq!(rig.core.phase(), PhaseKind::Idle, "nothing on screen means nothing is blocked (spec 4.1)");
    assert!(rig.fake().logs.contains(&Code::OverlayShowFailed));
    assert_eq!(rig.enter().verdict, Verdict::Pass);
    assert!(rig.fake().conversions.is_empty());
}

#[test]
fn a_blocked_box_with_no_position_stops_blocking_when_the_wait_runs_out() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.handle(Msg::SetApps { block_enter: vec!["excel.exe".into()], disabled: Vec::new() });
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    // 同一個視窗裡輸入欄位換手，新欄位的位置一直查不到；這時按了 Enter。
    rig.fake().located = None;
    rig.switch_to(EXCEL_EDIT);
    assert_eq!(rig.enter().verdict, Verdict::Block);
    rig.advance(ANCHOR_WAIT_MAX_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Idle, "nothing on screen means nothing is blocked (spec 4.1)");
    assert_eq!(rig.enter().verdict, Verdict::Pass);
}

#[test]
fn a_password_field_does_not_silence_the_rest_of_the_window() {
    let mut rig = Rig::new();
    rig.fake().located = Some(Located { password: true, caret: Some(CARET) });
    rig.type_text("su3cl3");
    assert!(rig.core.context().password_field);
    assert_eq!(rig.fake().locate_calls, 1);

    // 在密碼欄裡點了一下，還在同一個欄位：重查一次，仍然不提示。
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);
    assert_eq!(rig.fake().locate_calls, 2);
    assert!(rig.core.context().password_field);

    // 點了同一個視窗裡的另一個欄位。瀏覽器的網頁欄位共用同一個視窗，所以看起來沒有換地方。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.handle(Msg::Hook(HookEvent::MouseDown));
    assert!(!rig.core.context().password_field);
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn leaving_a_password_field_with_the_keyboard_brings_detection_back() {
    let mut rig = Rig::new();
    rig.fake().located = Some(Located { password: true, caret: Some(CARET) });
    rig.type_text("su3cl3");
    assert!(rig.core.context().password_field);

    // 按 Enter 送出登入，焦點在同一個視窗裡跳到別的欄位。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.enter();
    assert!(!rig.core.context().password_field);
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")));
}

#[test]
fn a_lookup_with_no_answer_is_tried_again_while_waiting() {
    let mut rig = Rig::new();
    // 查不出來，而且不會有晚到的答覆：例如問不到是不是密碼欄，這種答覆當場就收到了。
    rig.fake().located = None;
    rig.type_text("su3cl3");
    assert_eq!(rig.shown_count(), 0);
    let calls = rig.fake().locate_calls;

    // 對方恢復了，但沒有任何通知。程式要自己隔一段時間再查。
    rig.fake().located = Some(Located { password: false, caret: Some(CARET) });
    rig.advance(ANCHOR_RETRY_MS);
    assert_eq!(rig.fake().locate_calls, calls + 1);
    assert_eq!(rig.last_shown(), Some(hint("你好")));
    assert_eq!(rig.fake().logs, []);
}

#[test]
fn retries_while_waiting_stop_at_the_limit() {
    let mut rig = Rig::new();
    rig.fake().located = None;
    rig.type_text("su3cl3");
    let calls = rig.fake().locate_calls;

    // 一直查不出來：每隔一段時間查一次，到期限為止，之後這一輪不再查。
    rig.advance(ANCHOR_WAIT_MAX_MS);
    let retries = rig.fake().locate_calls - calls;
    assert!(retries >= 2, "{retries}");
    assert!(retries <= usize::try_from(ANCHOR_WAIT_MAX_MS / ANCHOR_RETRY_MS).unwrap(), "{retries}");
    assert_eq!(rig.core.phase(), PhaseKind::Idle);

    let calls = rig.fake().locate_calls;
    rig.advance(ANCHOR_WAIT_MAX_MS);
    assert_eq!(rig.fake().locate_calls, calls);
}

#[test]
fn a_converted_notice_that_fails_to_draw_does_not_swallow_escape() {
    let mut rig = Rig::new();
    rig.type_text("su3cl3");
    rig.overlay = Overlay::Fails;
    rig.double_shift();
    assert_eq!(rig.core.phase(), PhaseKind::Converted);
    assert!(!rig.fake().snapshot.swallow_escape, "nothing is on screen, so Esc belongs to the program in front");
}

#[test]
fn a_converted_notice_with_no_position_does_not_swallow_escape() {
    let mut rig = Rig::new();
    rig.switch_to(EXCEL_GRID);
    rig.type_text("su3cl3a8 ");
    assert_eq!(rig.core.phase(), PhaseKind::Hinting);

    // 同一個視窗裡輸入欄位換手，新欄位的位置一直查不到；這時連按兩下 Shift 轉換。
    rig.fake().located = None;
    rig.switch_to(EXCEL_EDIT);
    rig.double_shift();
    assert_eq!(rig.core.phase(), PhaseKind::Converted);

    // 「已轉成中文」等不到位置而放棄：畫面上沒有東西，Esc 要交給前景的程式。
    rig.advance(ANCHOR_WAIT_MAX_MS);
    assert_eq!(rig.core.phase(), PhaseKind::Converted, "the conversion can still be undone");
    assert!(!rig.fake().snapshot.swallow_escape);
}

#[test]
fn typing_right_after_a_conversion_keeps_the_first_key() {
    let mut rig = Rig::new();
    rig.switch_to(NOTEPAD);
    rig.type_text("su3cl3");
    rig.double_shift();
    // 轉換把輸入法切到中文模式，背景也讀到了。
    rig.fake().mode = InputMode::Chinese;
    rig.advance(IME_REQUERY_DELAY_MS);
    assert_eq!(rig.core.context().input_mode, InputMode::Chinese);

    // 使用者單按 Shift 切回英文，背景還沒重查就打了下一句。第一個按鍵也要算進去。
    rig.shift_tap();
    rig.fake().mode = InputMode::English;
    rig.type_text("su3cl3");
    assert_eq!(rig.last_shown(), Some(hint("你好")), "not 以好: the first key must not be dropped");
}
