//! [`Platform`] 在 Windows 上的實作：把背景執行緒要做的事交給 `platform`、`hook` 與介面執行緒。
//!
//! 轉換與還原的送鍵順序在這裡。2026-12-29 在記事本、LINE、Chrome、Edge、Excel
//! 實測過；其他程式沒有測過。

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use forgotshift_hook::{HeldKey, ScreenRect, Shared, replay_held_keys};
use forgotshift_overlay::Content;
use forgotshift_platform::timing::{BACKSPACE_GAP_MS, IME_NO_ANSWER_WAIT_MS, IME_SETTLE_MS};
use forgotshift_platform::{
    Focus, Probe, Prober, Replaced, activate_layout, input_mode, is_english_layout, is_fullscreen, keyboard_layout,
    modifiers_are_down, process_file_name, release_modifiers, replace_text, switch_to_chinese, switch_to_english,
    type_keys,
};
use forgotshift_state::timing::KEY_HOLD_MAX_MS;
use forgotshift_state::{ConversionOutcome, ConversionPlan, InputMode, KeyEvent, KeyKind, Snapshot, UndoPlan};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentProcessId;

use super::link::{UiLink, UiMsg};
use crate::core::{Located, Platform};
use crate::logfile::{Code, Logger, Module};
use crate::nohint::{self, NoHintList};

/// 轉換開始時修飾鍵還按著的話，最多等多久讓它放開。
///
/// 連按兩下 Shift 的第二下是在放開的瞬間觸發轉換，系統可能還沒把按鍵狀態更新成「已放開」。
/// 等一下再看，還按著才算使用者真的按著，這時取消轉換。起始值，未實測。
const MODIFIER_SETTLE_WAIT_MS: u64 = 30;

/// 還原開始時最多等多久讓使用者放開快捷鍵的修飾鍵，之後就替他放開。起始值，未實測。
const UNDO_MODIFIER_WAIT_MS: u64 = 150;

/// 等待修飾鍵放開時，多久看一次。
const MODIFIER_POLL_MS: u64 = 2;

/// 文字送出之後，至少留多久給輸入法切換模式。
///
/// 刪字是一個一個送 Backspace（`BACKSPACE_GAP_MS`），句子長的時候會把暫存按鍵的時限
/// （`KEY_HOLD_MAX_MS`）用完，輸入法就完全沒有機會切換。最多設定三次、每次等 `IME_SETTLE_MS`
/// 再讀回來確認，約 120 毫秒；多留一點。起始值，未實測。
const IME_SWITCH_MIN_MS: u64 = 150;

/// 逐一送 `count` 個 Backspace 大約要花多久（毫秒）。
fn backspace_time_ms(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(BACKSPACE_GAP_MS)
}

/// `deadline` 和「現在起 `min_ms` 毫秒後」兩者比較晚的那一個。
fn at_least(deadline: Instant, min_ms: u64) -> Instant {
    deadline.max(Instant::now() + Duration::from_millis(min_ms))
}

/// 等修飾鍵放開。回傳是否已經全部放開。
fn wait_for_modifiers(limit_ms: u64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(limit_ms);
    while modifiers_are_down() {
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(MODIFIER_POLL_MS));
    }
    true
}

pub struct WinPlatform {
    shared: Arc<Shared>,
    prober: Option<Prober>,
    ui: UiLink,
    logger: Arc<Logger>,
    no_hint_path: PathBuf,
    own_process: u32,
    /// 最近一次轉換之前的鍵盤配置。原本是英文鍵盤的話，還原時要換回去。
    layout_before: Option<isize>,
    /// 已經記過「UI Automation 建不起來」，不重複記。
    automation_reported: bool,
    /// 最近一次結束暫存時補送回畫面上的使用者按鍵（只有按下的事件）。
    replayed: Vec<KeyEvent>,
}

impl WinPlatform {
    pub fn new(
        shared: Arc<Shared>,
        prober: Option<Prober>,
        ui: UiLink,
        logger: Arc<Logger>,
        no_hint_path: PathBuf,
    ) -> WinPlatform {
        if prober.is_none() {
            logger.record(Module::Platform, Code::ProbeUnavailable, None);
        }
        // SAFETY：沒有前提。
        let own_process = unsafe { GetCurrentProcessId() };
        WinPlatform {
            shared,
            prober,
            ui,
            logger,
            no_hint_path,
            own_process,
            layout_before: None,
            automation_reported: false,
            replayed: Vec::new(),
        }
    }

    fn still_at(focus: &Focus) -> bool {
        Focus::current().is_some_and(|now| now.same_target(focus))
    }

    /// 切換輸入法時對方的程式沒有回應、要等它的時候做的事：暫存按鍵的保險時限跟著加長。
    ///
    /// 不加長的話，等的時間一超過保險時限，使用者這時打的字就會在輸入法切好之前被補送出去，
    /// 沒打完的音節放不回去，這一次也不能還原。對方本來就沒有回應，這段時間按鍵晚一點到沒有差別。
    fn keep_holding_while_waiting(&self) {
        self.shared.extend_hold(IME_NO_ANSWER_WAIT_MS);
    }

    /// 轉換的步驟：確認還在原處而且修飾鍵已放開、刪字、送出中文、把輸入法設成中文。暫存與補送使用者的按鍵由呼叫端處理。
    fn run_conversion(&mut self, focus: &Focus, plan: &ConversionPlan, deadline: Instant) -> ConversionOutcome {
        if !Self::still_at(focus) || !wait_for_modifiers(MODIFIER_SETTLE_WAIT_MS) {
            return ConversionOutcome::Cancelled;
        }
        self.layout_before = Some(keyboard_layout(focus));
        let proceed = self.proceed_check(focus);
        match replace_text(plan.delete_count, &plan.text, &proceed) {
            Replaced::Done => {}
            // 一個按鍵都沒送：和一開始就不在同一個欄位一樣，當成取消。
            Replaced::Untouched => return ConversionOutcome::Cancelled,
            Replaced::Interrupted => return ConversionOutcome::Failed,
        }
        let ime_switched =
            switch_to_chinese(focus, at_least(deadline, IME_SWITCH_MIN_MS), &|| self.keep_holding_while_waiting());
        if !plan.replay_keys.is_empty() {
            // 沒打完的音節要放回原處。使用者已經離開這個欄位的話放不回去：
            // 畫面上的文字和這一次轉換的紀錄對不上了，不能再提供還原。
            if !proceed() {
                return ConversionOutcome::Failed;
            }
            if ime_switched {
                // 還沒打完的音節照原樣重打，讓輸入法接著組字。
                type_keys(&plan.replay_keys);
            } else {
                // 輸入法沒切成功：把這幾個按鍵原樣放回去，不能讓使用者打的字不見。
                replace_text(0, &plan.replay_keys, &proceed);
            }
        }
        ConversionOutcome::Done { ime_switched, user_keys_replayed: false }
    }

    /// 送鍵途中每一步都要問的條件：使用者還在同一個輸入欄位、這段期間沒有按過滑鼠，
    /// 而且攔截端沒有因為等太久把暫存的按鍵放掉。
    /// 任何一個不成立，接下來的 Backspace 和文字就可能落在別的地方，或刪到使用者後來打的字。
    fn proceed_check(&self, focus: &Focus) -> impl Fn() -> bool + use<> {
        let shared = Arc::clone(&self.shared);
        let focus = *focus;
        move || Self::still_at(&focus) && !shared.clicked_during_hold() && !shared.hold_expired()
    }

    /// 還原。回傳 `false` 表示沒有還原成功：多半是已經不在同一個欄位、沒有動任何文字，
    /// 也可能是按鍵送到一半失敗，這時文字可能已經被刪掉一部分。
    fn run_undo(&mut self, focus: &Focus, plan: &UndoPlan, tail_len: usize, deadline: Instant) -> bool {
        if !Self::still_at(focus) {
            return false;
        }
        // 重打的未完成音節還在輸入法的組字區，先用 Backspace 刪掉，再刪轉換時送出的中文。
        // 不用 Esc 取消組字：沒有組字時，Esc 可能會關掉聊天視窗或清空整個輸入欄位。
        let composing = if plan.cancel_composition { tail_len } else { 0 };
        let proceed = self.proceed_check(focus);
        if replace_text(plan.delete_count + composing, "", &proceed) != Replaced::Done {
            return false;
        }
        // 讓輸入法先處理完組字區的刪除，再切換模式。
        sleep(Duration::from_millis(IME_SETTLE_MS));
        match self.layout_before.take() {
            Some(layout) if is_english_layout(layout) => {
                activate_layout(focus, layout);
            }
            _ => {
                switch_to_english(focus, at_least(deadline, IME_SWITCH_MIN_MS), &|| self.keep_holding_while_waiting());
            }
        }
        // 原文送不出去就是沒有還原成功：這時中文已經刪掉了，不能回報成功，
        // 否則這段原文會被記進不提示清單，畫面上也不會有任何說明。
        replace_text(0, &plan.text, &proceed) == Replaced::Done
    }

    /// 補送暫存的使用者按鍵並結束暫存。回傳有沒有補送會改動文字的按鍵：
    /// 修飾鍵自己不會改動文字，還原快捷鍵是用來還原的，都不算。
    ///
    /// 一批一批補送，補到沒有新的才結束暫存：補送途中使用者又打的字會排在後面，不會搶到前面去。
    /// 每一批是一次系統呼叫，遠比按鍵連發的間隔短，所以很快就會遇到空的一批。
    fn finish_hold(&mut self) -> bool {
        self.replayed.clear();
        while let Some(batch) = self.shared.next_held_batch() {
            let keys: Vec<HeldKey> = batch.iter().map(|(raw, _)| *raw).collect();
            replay_held_keys(&keys);
            self.replayed.extend(batch.into_iter().map(|(_, event)| event).filter(|event| event.down));
        }
        self.replayed
            .iter()
            .any(|event| !matches!(event.kind, KeyKind::Shift | KeyKind::Modifier | KeyKind::UndoHotkey))
    }
}

impl Platform for WinPlatform {
    type Focus = Focus;

    fn now_ms(&self) -> u64 {
        // 和鍵盤攔截記在事件上的時間同一個來源。
        // SAFETY：沒有前提。
        unsafe { GetTickCount64() }
    }

    fn focus(&mut self) -> Option<Focus> {
        Focus::current()
    }

    fn same_target(&self, a: &Focus, b: &Focus) -> bool {
        a.same_target(b)
    }

    fn same_window(&self, a: &Focus, b: &Focus) -> bool {
        a.window == b.window
    }

    fn is_own_window(&self, focus: &Focus) -> bool {
        focus.process == self.own_process
    }

    fn app_name(&mut self, focus: &Focus) -> Option<String> {
        process_file_name(focus.process)
    }

    fn input_mode(&mut self, focus: &Focus) -> InputMode {
        input_mode(focus)
    }

    fn has_password_style(&mut self, focus: &Focus) -> bool {
        focus.has_password_style()
    }

    fn is_fullscreen(&mut self) -> bool {
        is_fullscreen()
    }

    fn locate(&mut self, focus: &Focus) -> Option<Located> {
        let prober = self.prober.as_ref()?;
        let located = located_from(prober.probe(*focus)?);
        if located.is_none() && !self.automation_reported && prober.automation_unavailable() {
            // 不是這一次剛好查不出來，而是整次執行都查不出來：留一筆紀錄，否則看起來像無緣無故沒有提示。
            self.automation_reported = true;
            self.logger.record(Module::Platform, Code::ProbeUnavailable, None);
        }
        located
    }

    fn request_locate(&mut self, focus: &Focus) -> bool {
        self.prober.as_ref().is_some_and(|prober| prober.request(*focus))
    }

    fn take_located(&mut self) -> Option<Located> {
        let probe = self.prober.as_ref()?.take()?;
        // 查不出是不是密碼欄的答覆沒有可用的內容，但仍然要交出去：
        // 背景流程可能正在等「查詢有回來了」這件事（見 `Core::on_located`）。
        Some(located_from(probe).unwrap_or(Located { password: false, caret: None }))
    }

    fn show(&mut self, content: &Content, anchor: ScreenRect, generation: u64) {
        self.ui.post(UiMsg::Show { content: content.clone(), anchor, generation });
    }

    fn hide(&mut self) {
        self.ui.post(UiMsg::Hide);
    }

    fn convert(&mut self, focus: &Focus, plan: &ConversionPlan) -> ConversionOutcome {
        // 攔截端替這一次轉換開始的暫存（連按兩下 Shift、擋下之後的 Enter）如果已經被保險時限放掉，
        // 使用者後來打的字已經補送到畫面上、接在亂碼後面：照原本算好的字數刪字會刪錯。不轉換。
        if self.shared.take_hold_expired() {
            self.finish_hold();
            return ConversionOutcome::Cancelled;
        }
        // 使用者的按鍵暫存到轉換做完。刪字要花的時間先告訴攔截端，保險時限才會跟著加長。
        self.shared.begin_hold_for(backspace_time_ms(plan.delete_count));
        // 刪字以外的步驟（主要是切換輸入法）共用這個時限。
        let deadline = Instant::now() + Duration::from_millis(KEY_HOLD_MAX_MS);
        let outcome = self.run_conversion(focus, plan, deadline);
        // 做到一半才被放掉的話，那些按鍵是攔截端補送的，這裡拿不到，但一樣已經在畫面上了。
        let expired = self.shared.take_hold_expired();
        let user_keys_replayed = self.finish_hold() || expired;
        match outcome {
            ConversionOutcome::Done { ime_switched, .. } => {
                ConversionOutcome::Done { ime_switched, user_keys_replayed }
            }
            other => other,
        }
    }

    fn undo(&mut self, focus: &Focus, plan: &UndoPlan, tail_len: usize) -> bool {
        // 還原快捷鍵含修飾鍵，按著它們送 Backspace 會變成別的指令。
        if !wait_for_modifiers(UNDO_MODIFIER_WAIT_MS) {
            release_modifiers();
        }
        // 還原自己開始暫存，之前留下的記號和它無關。
        self.shared.take_hold_expired();
        // 最多要刪掉轉換時送出的中文，加上重打的未完成音節。
        self.shared.begin_hold_for(backspace_time_ms(plan.delete_count.saturating_add(tail_len)));
        let deadline = Instant::now() + Duration::from_millis(KEY_HOLD_MAX_MS);
        let changed = self.run_undo(focus, plan, tail_len, deadline);
        self.finish_hold();
        self.shared.take_hold_expired();
        changed
    }

    fn release_held_keys(&mut self) {
        self.finish_hold();
        self.shared.take_hold_expired();
    }

    fn take_replayed_keys(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.replayed)
    }

    fn publish(&mut self, snapshot: Snapshot) {
        self.shared.publish(snapshot);
    }

    fn no_hint_changed(&mut self, list: &NoHintList) {
        if let Err(error) = nohint::save(&self.no_hint_path, list) {
            self.logger.record(Module::Settings, Code::NoHintSaveFailed, error.raw_os_error().map(i64::from));
        }
        self.ui.post(UiMsg::NoHintChanged);
    }

    fn log(&mut self, module: Module, code: Code, detail: Option<i64>) {
        self.logger.record(module, code, detail);
    }
}

/// 把平台層的查詢結果換成背景流程用的形式。
///
/// 是不是密碼欄查不出來時回傳 `None`，和逾時一樣處理：要確定不是密碼欄才顯示提示，
/// 查不出來不能當成不是。
fn located_from(probe: Probe) -> Option<Located> {
    let password = probe.password?;
    Some(Located { password, caret: probe.caret.map(|(rect, _)| rect) })
}

#[cfg(test)]
mod tests {
    use forgotshift_platform::CaretSource;

    use super::*;

    const CARET: ScreenRect = ScreenRect { left: 10, top: 20, right: 12, bottom: 40 };

    #[test]
    fn an_unknown_password_state_is_never_passed_on_as_not_a_password_field() {
        let probe = Probe { password: None, caret: Some((CARET, CaretSource::Accessible)) };
        assert_eq!(located_from(probe), None);
    }

    #[test]
    fn a_known_state_is_passed_on_with_the_position() {
        let probe = Probe { password: Some(false), caret: Some((CARET, CaretSource::System)) };
        assert_eq!(located_from(probe), Some(Located { password: false, caret: Some(CARET) }));
        let probe = Probe { password: Some(true), caret: None };
        assert_eq!(located_from(probe), Some(Located { password: true, caret: None }));
    }
}
