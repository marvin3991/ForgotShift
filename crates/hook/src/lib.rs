//! 鍵盤與滑鼠攔截。
//!
//! Windows 規定低階攔截程式要在時限內回應，逾時會被系統靜默移除。所以攔截端只做三件事：
//! 把事件整理成 [`KeyEvent`]、讓 [`Gate`] 用已經備妥的 [`Snapshot`] 決定放行或擋下、
//! 把事件交給背景執行緒。不查詞庫，不呼叫其他程式。
//!
//! 唯一的等待是設計上允許的那一種：按下 Enter（以及同樣需要最新狀態的 Esc、放開 Shift）時，
//! 背景執行緒還沒處理完前面的按鍵，最多等 [`ENTER_DECISION_WAIT_MS`] 毫秒，等不到就放行。
//!
//! 實際向 Windows 安裝攔截的部分在 `thread` 模組，只在 Windows 上編譯。
//! 其餘是和作業系統無關的共用狀態，在任何平台都可以測試。

#[cfg(windows)]
mod thread;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use forgotshift_state::key::Hotkey;
use forgotshift_state::timing::{ENTER_DECISION_WAIT_MS, KEY_HOLD_MAX_MS};
use forgotshift_state::{Decision, Gate, KeyEvent, KeyKind, Modifiers, Snapshot};

#[cfg(windows)]
pub use thread::{HookThread, replay_held_keys};

/// 本程式送出的模擬按鍵都把這個數值放在 `dwExtraInfo`，攔截端看到就略過。
///
/// 數值是 ASCII 的 `FSHF`，沒有其他意義，只要不容易和別的程式相同即可。
pub const INJECT_SIGNATURE: usize = 0x4653_4846;

/// 定期重新安裝攔截的間隔。
///
/// 攔截被系統移除時不會有通知，只能定期重裝。
/// 驗收條件是睡眠喚醒或解鎖後 10 秒內恢復偵測，所以用 10 秒。
pub const REINSTALL_INTERVAL_MS: u32 = 10_000;

/// 暫存按鍵的保險時限。
///
/// 背景執行緒正常時會在 [`KEY_HOLD_MAX_MS`] 加上刪字需要的時間內結束暫存。超過這個時限還沒結束，
/// 代表背景執行緒卡住了：攔截執行緒自己放掉並補送，鍵盤不能因此沒反應。
/// 取 [`KEY_HOLD_MAX_MS`] 的三倍，留給背景執行緒排程延遲的餘裕；
/// 刪字需要的時間由 [`Shared::begin_hold_for`] 另外加上去。
pub const HOLD_FAILSAFE_MS: u64 = KEY_HOLD_MAX_MS * 3;
const _: () = assert!(HOLD_FAILSAFE_MS > KEY_HOLD_MAX_MS);

/// 攔截端送給背景執行緒的事件。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HookEvent {
    /// 使用者的一個按鍵，以及攔截端對它的處理。
    Key { key: KeyEvent, decision: Decision, seq: u64 },
    /// 其他程式送出的模擬按鍵（按下）。一律放行。
    ForeignKey(KeyKind),
    /// 滑鼠按下，不包含點在提示框上。
    MouseDown,
    /// 攔截安裝失敗。`code` 是 Windows 的錯誤代碼。
    InstallFailed { code: i32 },
    /// 暫存超過 [`HOLD_FAILSAFE_MS`]，攔截執行緒已經自己放掉並補送。
    HoldTimedOut,
}

/// 轉換期間被暫存的按鍵，之後照原樣補送。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HeldKey {
    /// 虛擬鍵碼。
    pub vk: u16,
    /// 掃描碼。
    pub scan: u16,
    /// 延伸鍵（例如數字鍵盤的 Enter、方向鍵）。
    pub extended: bool,
    /// `true` 是放開。
    pub up: bool,
}

/// 螢幕座標的矩形，右與下不包含在內。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// 攔截執行緒和其他執行緒共用的狀態。
#[derive(Default)]
pub struct Shared {
    gate: Mutex<Gate>,
    snapshot: Mutex<Snapshot>,
    snapshot_changed: Condvar,
    /// 暫存的按鍵與攔截端當時看到的事件。放進去和取出來都要先拿到 `gate` 的鎖（見 [`Shared::decide`]）。
    held: Mutex<Vec<(HeldKey, KeyEvent)>>,
    /// 這一次暫存是什麼時候開始的。沒有在暫存時是 `None`。
    hold_since: Mutex<Option<Instant>>,
    /// 有一次暫存是被保險時限放掉的，背景執行緒還沒問過。
    hold_expired: AtomicBool,
    /// 這一次暫存期間使用者按過滑鼠。暫存結束時清掉。
    hold_clicked: AtomicBool,
    /// 這一次暫存的保險時限要比 [`HOLD_FAILSAFE_MS`] 多幾毫秒。暫存結束時歸零。
    hold_extra_ms: AtomicU64,
    undo_hotkey: Mutex<Option<Hotkey>>,
    overlay_rect: Mutex<Option<ScreenRect>>,
    /// 已經發出去的最後一個按鍵序號。
    seq: AtomicU64,
    /// 測試模式：其他程式送出的模擬按鍵也當成使用者打的字。平常是關閉的。
    accept_simulated: AtomicBool,
}

/// 即使別的執行緒在持有鎖的時候當掉，攔截端也不能跟著當掉：直接取用裡面的資料。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn new() -> Arc<Shared> {
        Arc::new(Shared::default())
    }

    /// 背景執行緒每處理完一個事件，就把最新的狀態放在這裡。
    pub fn publish(&self, snapshot: Snapshot) {
        *lock(&self.snapshot) = snapshot;
        self.snapshot_changed.notify_all();
    }

    /// 轉換或還原開始：之後的按鍵先暫存。
    pub fn begin_hold(&self) {
        let mut gate = lock(&self.gate);
        gate.begin_hold();
        lock(&self.hold_since).get_or_insert_with(Instant::now);
    }

    /// 轉換或還原開始，而且知道這一次大約要花多久（毫秒）：保險時限跟著加長這麼多。
    ///
    /// 刪字是一個一個送 Backspace，句子長的時候轉換本身就會超過 [`HOLD_FAILSAFE_MS`]；
    /// 不加長的話，使用者這時打的字會在轉換做到一半時被補送出去。
    pub fn begin_hold_for(&self, expected_ms: u64) {
        self.hold_extra_ms.store(expected_ms, Ordering::Relaxed);
        self.begin_hold();
    }

    /// 這一次暫存還要多等這麼久（毫秒）：保險時限跟著加長。沒有在暫存時不做任何事。
    ///
    /// 轉換的最後一步要等對方的程式回應時用。不加長的話，等的時間一超過保險時限，
    /// 使用者這時打的字就會在輸入法切好之前被補送出去，那一次轉換也不能還原。
    pub fn extend_hold(&self, extra_ms: u64) {
        // 和結束暫存用同一把鎖：不會剛好加到已經結束、或下一次才開始的暫存上。
        let _gate = lock(&self.gate);
        if lock(&self.hold_since).is_some() {
            self.hold_extra_ms.fetch_add(extra_ms, Ordering::Relaxed);
        }
    }

    /// 立刻停止暫存，並取回還沒補送的按鍵。
    ///
    /// 從這裡返回到按鍵真的補送出去之間，使用者新打的按鍵會先到畫面上。
    /// 背景執行緒正常結束轉換時改用 [`Shared::next_held_batch`]，順序才不會亂。
    pub fn release(&self) -> Vec<HeldKey> {
        let mut gate = lock(&self.gate);
        self.release_locked(&mut gate).into_iter().map(|(raw, _)| raw).collect()
    }

    /// 停止暫存並取走佇列。呼叫端必須已經拿著 `gate` 的鎖：
    /// 攔截端判定「暫存」和把按鍵放進佇列是在同一把鎖裡做的，這樣就不會有按鍵在取走之後才進來。
    fn release_locked(&self, gate: &mut Gate) -> Vec<(HeldKey, KeyEvent)> {
        gate.release();
        *lock(&self.hold_since) = None;
        self.hold_extra_ms.store(0, Ordering::Relaxed);
        self.hold_clicked.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&self.held))
    }

    /// 取走目前暫存的按鍵去補送，但繼續暫存；已經沒有按鍵時結束暫存並回傳 `None`。
    ///
    /// 補送是把按鍵重新交給系統，需要一點時間。這段時間使用者新打的按鍵如果直接放行，
    /// 會排到還沒補送完的按鍵前面。所以要一批一批取，取到空了才算結束：
    ///
    /// ```text
    /// while let Some(batch) = shared.next_held_batch() { 補送(batch) }
    /// ```
    pub fn next_held_batch(&self) -> Option<Vec<(HeldKey, KeyEvent)>> {
        let mut gate = lock(&self.gate);
        let batch = std::mem::take(&mut *lock(&self.held));
        if batch.is_empty() {
            self.release_locked(&mut gate);
            return None;
        }
        Some(batch)
    }

    pub fn is_holding(&self) -> bool {
        lock(&self.gate).is_holding()
    }

    /// 有沒有暫存被保險時限放掉、而背景執行緒還沒問過。
    ///
    /// 被放掉代表使用者的按鍵已經補送到畫面上：轉換原本算好要刪的字數對不上了，
    /// 還沒開始的不能再開始，做到一半的要停下，做完的也不能再還原。
    pub fn hold_expired(&self) -> bool {
        self.hold_expired.load(Ordering::Relaxed)
    }

    /// 這一次暫存期間使用者有沒有按過滑鼠（不包含點在提示框上）。
    ///
    /// 滑鼠點擊不會被暫存，點了之後游標可能已經移到別處。在同一個視窗裡換位置（例如網頁上的另一個欄位）
    /// 從視窗代碼看不出來，所以要另外記。
    pub fn clicked_during_hold(&self) -> bool {
        self.hold_clicked.load(Ordering::Relaxed)
    }

    /// 讀取並清掉 [`Shared::hold_expired`]。
    pub fn take_hold_expired(&self) -> bool {
        self.hold_expired.swap(false, Ordering::Relaxed)
    }

    /// 目前被暫存、系統還不知道已經按下的修飾鍵。
    pub fn held_modifiers(&self) -> Modifiers {
        lock(&self.gate).held_modifiers()
    }

    /// 設定還原快捷鍵。`None` 表示沒有註冊成功，不需要特別處理。
    pub fn set_undo_hotkey(&self, hotkey: Option<Hotkey>) {
        *lock(&self.undo_hotkey) = hotkey;
    }

    /// 開啟或關閉測試模式：其他程式送出的模擬按鍵要不要當成使用者打的字。
    ///
    /// 本程式自己送出的按鍵（帶有 [`INJECT_SIGNATURE`]）不受影響，一律略過。
    pub fn set_accept_simulated_keys(&self, accept: bool) {
        self.accept_simulated.store(accept, Ordering::Relaxed);
    }

    /// 提示框目前在螢幕上的位置。點在裡面的滑鼠由提示框自己處理，不算重新計算。
    pub fn set_overlay_rect(&self, rect: Option<ScreenRect>) {
        *lock(&self.overlay_rect) = rect;
    }
}

/// 以下只給攔截執行緒使用。
#[cfg_attr(not(windows), allow(dead_code))]
impl Shared {
    fn undo_hotkey(&self) -> Option<Hotkey> {
        *lock(&self.undo_hotkey)
    }

    fn accepts_simulated_keys(&self) -> bool {
        self.accept_simulated.load(Ordering::Relaxed)
    }

    fn overlay_contains(&self, x: i32, y: i32) -> bool {
        lock(&self.overlay_rect).is_some_and(|rect| rect.contains(x, y))
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// 取得決定這個按鍵要用的狀態。
    ///
    /// `must_be_current` 為真時，背景執行緒必須已經處理完序號 `seq` 之前的所有按鍵；
    /// 等了 [`ENTER_DECISION_WAIT_MS`] 還沒跟上就回傳 `None`（放行）。
    fn snapshot_for(&self, seq: u64, must_be_current: bool) -> Option<Snapshot> {
        let guard = lock(&self.snapshot);
        if !must_be_current {
            return Some(*guard);
        }
        let caught_up = |snapshot: &Snapshot| snapshot.seq + 1 >= seq;
        let (guard, _) = self
            .snapshot_changed
            .wait_timeout_while(guard, Duration::from_millis(ENTER_DECISION_WAIT_MS), |snapshot| !caught_up(snapshot))
            .unwrap_or_else(PoisonError::into_inner);
        caught_up(&guard).then_some(*guard)
    }

    /// 讓 [`Gate`] 決定一個按鍵，並記下被暫存的按鍵。
    fn decide(&self, key: &KeyEvent, raw: HeldKey, seq: u64, must_be_current: bool) -> Decision {
        let snapshot = self.snapshot_for(seq, must_be_current);
        let mut gate = lock(&self.gate);
        let decision = gate.decide(snapshot, key);
        if gate.is_holding() {
            // 連按兩下 Shift 是由 Gate 自己開始暫存的，這裡補記開始時間。
            lock(&self.hold_since).get_or_insert_with(Instant::now);
        }
        if decision.verdict == forgotshift_state::Verdict::Hold {
            // 還拿著 `gate` 的鎖：結束暫存也要這把鎖，所以這個按鍵不是在它之前進佇列，就是不會被判成暫存。
            lock(&self.held).push((raw, *key));
        }
        decision
    }

    /// 暫存已經超過保險時限時，結束暫存並取回按鍵；否則回傳 `None`。
    fn take_expired_hold(&self, now: Instant) -> Option<Vec<HeldKey>> {
        // 整段都在 `gate` 的鎖裡：檢查和放掉之間，背景執行緒不能剛好結束這一次暫存又開始下一次。
        let mut gate = lock(&self.gate);
        let since = (*lock(&self.hold_since))?;
        let limit = HOLD_FAILSAFE_MS.saturating_add(self.hold_extra_ms.load(Ordering::Relaxed));
        if now.saturating_duration_since(since) < Duration::from_millis(limit) {
            return None;
        }
        self.hold_expired.store(true, Ordering::Relaxed);
        Some(self.release_locked(&mut gate).into_iter().map(|(raw, _)| raw).collect())
    }

    fn mouse_down(&self) {
        let mut gate = lock(&self.gate);
        gate.on_mouse_down();
        if gate.is_holding() {
            self.hold_clicked.store(true, Ordering::Relaxed);
        }
    }
}

/// 這個按鍵的決定是否需要背景執行緒的最新狀態。
///
/// 只有三種：單純的 Enter 與 Esc 按下（要不要擋），以及 Shift 放開（是不是連按兩下的轉換）。
/// 其他按鍵的處理只看攔截端自己記的狀態。
#[cfg_attr(not(windows), allow(dead_code))]
fn needs_current_snapshot(key: &KeyEvent) -> bool {
    if key.down {
        !key.repeat && !key.mods.any() && matches!(key.kind, KeyKind::Enter | KeyKind::Escape)
    } else {
        key.kind == KeyKind::Shift
    }
}

/// 把 Windows 回報的 HRESULT 換成記錄檔與設定頁用的錯誤代碼。
///
/// 系統呼叫失敗時拿到的是包過一層的 HRESULT（`0x8007xxxx`，印出來是很大的負數）。
/// 使用者查得到的是裡面那個 Windows 錯誤代碼，例如 1404，所以取出來；其他種類的 HRESULT 照原值。
pub fn win32_code(hresult: i32) -> i32 {
    /// 系統錯誤包成 HRESULT 之後的高 16 位元（嚴重性加上 FACILITY_WIN32）。
    const WIN32_PREFIX: u32 = 0x8007_0000;
    const PREFIX_MASK: u32 = 0xFFFF_0000;
    const CODE_MASK: u32 = 0x0000_FFFF;
    // 只是把同樣的 32 個位元換一種看法。
    let bits = hresult as u32;
    if bits & PREFIX_MASK == WIN32_PREFIX { (bits & CODE_MASK) as i32 } else { hresult }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_system_error_is_reported_as_its_windows_error_code() {
        // 0x8007057C 是包過的 1404（無效的攔截代碼），0x80070581 是 1409（快捷鍵已經被登記）。
        assert_eq!(super::win32_code(0x8007_057C_u32 as i32), 1404);
        assert_eq!(super::win32_code(0x8007_0581_u32 as i32), 1409);
        // 不是系統錯誤的 HRESULT 照原值，例如 E_FAIL。
        assert_eq!(super::win32_code(0x8000_4005_u32 as i32), 0x8000_4005_u32 as i32);
        assert_eq!(super::win32_code(0), 0);
    }

    use super::*;
    use forgotshift_engine::Key;
    use forgotshift_state::{EnterRule, Intent, Verdict};

    const ENTER: u8 = 0x0D;

    fn key(id: u8, kind: KeyKind, down: bool) -> KeyEvent {
        KeyEvent { id, kind, down, repeat: false, mods: Modifiers::NONE, caps_lock: false, time_ms: 0 }
    }

    fn raw(id: u8, up: bool) -> HeldKey {
        HeldKey { vk: u16::from(id), scan: 0, extended: false, up }
    }

    #[test]
    fn only_enter_escape_and_shift_release_wait_for_the_worker() {
        assert!(needs_current_snapshot(&key(ENTER, KeyKind::Enter, true)));
        assert!(needs_current_snapshot(&key(0x1B, KeyKind::Escape, true)));
        assert!(needs_current_snapshot(&key(0xA0, KeyKind::Shift, false)));

        assert!(!needs_current_snapshot(&key(ENTER, KeyKind::Enter, false)));
        assert!(!needs_current_snapshot(&key(0xA0, KeyKind::Shift, true)));
        assert!(!needs_current_snapshot(&key(0x41, KeyKind::Char(Key::Plain('a')), true)));
        let mut repeat = key(ENTER, KeyKind::Enter, true);
        repeat.repeat = true;
        assert!(!needs_current_snapshot(&repeat));
        let mut shifted = key(ENTER, KeyKind::Enter, true);
        shifted.mods.shift = true;
        assert!(!needs_current_snapshot(&shifted));
    }

    #[test]
    fn enter_passes_when_the_worker_has_not_caught_up_in_time() {
        let shared = Shared::new();
        shared.publish(Snapshot { seq: 3, enter: EnterRule::Warn, can_convert: true, swallow_escape: true });
        // 背景只處理到第 3 個，這是第 6 個：等不到，放行。
        let started = std::time::Instant::now();
        let decision = shared.decide(&key(ENTER, KeyKind::Enter, true), raw(ENTER, false), 6, true);
        assert_eq!(decision, Decision::PASS);
        assert!(started.elapsed() >= Duration::from_millis(ENTER_DECISION_WAIT_MS));
        assert!(started.elapsed() < Duration::from_millis(ENTER_DECISION_WAIT_MS * 20), "不能等太久");
    }

    #[test]
    fn enter_is_blocked_as_soon_as_the_worker_catches_up() {
        let shared = Shared::new();
        shared.publish(Snapshot { seq: 4, ..Snapshot::default() });
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(5));
                shared.publish(Snapshot { seq: 5, enter: EnterRule::Warn, can_convert: true, swallow_escape: true });
            })
        };
        let decision = shared.decide(&key(ENTER, KeyKind::Enter, true), raw(ENTER, false), 6, true);
        worker.join().unwrap();
        assert_eq!(decision, Decision { verdict: Verdict::Block, intent: Some(Intent::Warn) });
    }

    #[test]
    fn a_snapshot_that_is_already_current_is_used_without_waiting() {
        let shared = Shared::new();
        shared.publish(Snapshot { seq: 5, enter: EnterRule::Warn, can_convert: true, swallow_escape: true });
        let started = std::time::Instant::now();
        let decision = shared.decide(&key(ENTER, KeyKind::Enter, true), raw(ENTER, false), 6, true);
        assert_eq!(decision.verdict, Verdict::Block);
        assert!(started.elapsed() < Duration::from_millis(ENTER_DECISION_WAIT_MS));
    }

    #[test]
    fn held_keys_are_returned_in_order_and_only_once() {
        let shared = Shared::new();
        shared.begin_hold();
        assert!(shared.is_holding());
        for (index, id) in [0x41u8, 0x42, 0x43].into_iter().enumerate() {
            let event = key(id, KeyKind::Char(Key::Plain('x')), true);
            let decision = shared.decide(&event, raw(id, false), index as u64 + 1, false);
            assert_eq!(decision.verdict, Verdict::Hold);
        }
        let held = shared.release();
        assert_eq!(held.iter().map(|key| key.vk).collect::<Vec<_>>(), [0x41, 0x42, 0x43]);
        assert!(!shared.is_holding());
        assert!(shared.release().is_empty());

        // 停止暫存之後的按鍵照常放行，不再進佇列。
        let event = key(0x44, KeyKind::Char(Key::Plain('d')), true);
        assert_eq!(shared.decide(&event, raw(0x44, false), 4, false), Decision::PASS);
        assert!(shared.release().is_empty());
    }

    #[test]
    fn a_hold_that_outlives_the_failsafe_is_released_with_its_keys() {
        let shared = Shared::new();
        shared.begin_hold();
        let event = key(0x41, KeyKind::Char(Key::Plain('a')), true);
        assert_eq!(shared.decide(&event, raw(0x41, false), 1, false).verdict, Verdict::Hold);

        let started = Instant::now();
        let just_before = started + Duration::from_millis(HOLD_FAILSAFE_MS - 50);
        assert_eq!(shared.take_expired_hold(just_before), None);
        assert!(shared.is_holding());

        // 開始時間是在 begin_hold 記下的，比 started 早一點，所以加上整個時限一定已經超過。
        let after = started + Duration::from_millis(HOLD_FAILSAFE_MS);
        let keys = shared.take_expired_hold(after).expect("超過時限要放掉");
        assert_eq!(keys.iter().map(|key| key.vk).collect::<Vec<_>>(), [0x41]);
        assert!(!shared.is_holding());
        // 已經放掉了，不會再放第二次，背景執行緒之後也拿不到重複的按鍵。
        assert_eq!(shared.take_expired_hold(after + Duration::from_secs(10)), None);
        assert!(shared.release().is_empty());
    }

    #[test]
    fn a_conversion_that_is_expected_to_take_long_gets_a_longer_failsafe() {
        // 例如 100 個 Backspace，每個間隔 10 毫秒。
        const EXPECTED_MS: u64 = 1_000;
        let shared = Shared::new();
        shared.begin_hold_for(EXPECTED_MS);
        let event = key(0x41, KeyKind::Char(Key::Plain('a')), true);
        assert_eq!(shared.decide(&event, raw(0x41, false), 1, false).verdict, Verdict::Hold);

        // 平常的時限到了還不放：這一次轉換本來就要花這麼久。
        let started = Instant::now();
        let usual = started + Duration::from_millis(HOLD_FAILSAFE_MS);
        assert_eq!(shared.take_expired_hold(usual), None);
        assert!(shared.is_holding());

        let after = started + Duration::from_millis(HOLD_FAILSAFE_MS + EXPECTED_MS);
        let keys = shared.take_expired_hold(after).expect("超過加長後的時限要放掉");
        assert_eq!(keys.iter().map(|key| key.vk).collect::<Vec<_>>(), [0x41]);

        // 加長只算那一次：下一次暫存回到平常的時限。
        shared.begin_hold();
        let started = Instant::now();
        assert!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS)).is_some());
    }

    #[test]
    fn the_longer_failsafe_also_applies_when_the_hold_was_started_by_the_gate() {
        // 連按兩下 Shift 時是攔截端自己先開始暫存，背景執行緒之後才知道要刪幾個字。
        const EXPECTED_MS: u64 = 1_000;
        let shared = Shared::new();
        shared.begin_hold();
        shared.begin_hold_for(EXPECTED_MS);
        let started = Instant::now();
        assert_eq!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS)), None);
        assert!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS + EXPECTED_MS)).is_some());
    }

    /// 切換輸入法時等對方回應的上限（platform 的 `IME_NO_ANSWER_WAIT_MS`）。
    const WAIT_MS: u64 = 1_500;

    #[test]
    fn a_hold_can_be_extended_while_the_conversion_waits_for_the_other_program() {
        let shared = Shared::new();
        shared.begin_hold();
        let event = key(0x41, KeyKind::Char(Key::Plain('a')), true);
        assert_eq!(shared.decide(&event, raw(0x41, false), 1, false).verdict, Verdict::Hold);
        shared.extend_hold(WAIT_MS);

        // 平常的時限到了還不放：背景執行緒說了它還在等。
        let started = Instant::now();
        assert_eq!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS)), None);
        assert!(shared.is_holding());

        let keys = shared
            .take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS + WAIT_MS))
            .expect("超過加長後的時限要放掉");
        assert_eq!(keys.iter().map(|key| key.vk).collect::<Vec<_>>(), [0x41]);

        // 加長只算那一次：下一次暫存回到平常的時限。
        shared.begin_hold();
        let started = Instant::now();
        assert!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS)).is_some());
    }

    #[test]
    fn extending_adds_to_the_time_already_allowed_for_deleting() {
        const DELETE_MS: u64 = 200;
        let shared = Shared::new();
        shared.begin_hold_for(DELETE_MS);
        shared.extend_hold(WAIT_MS);
        let started = Instant::now();
        assert_eq!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS + WAIT_MS)), None);
        assert!(
            shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS + DELETE_MS + WAIT_MS)).is_some()
        );
    }

    #[test]
    fn extending_does_nothing_when_no_hold_is_in_progress() {
        let shared = Shared::new();
        shared.extend_hold(WAIT_MS);
        // 沒有暫存時說要加長，不能算到下一次暫存上。
        shared.begin_hold();
        let started = Instant::now();
        assert!(shared.take_expired_hold(started + Duration::from_millis(HOLD_FAILSAFE_MS)).is_some());
    }

    fn letter(id: u8) -> KeyEvent {
        key(id, KeyKind::Char(Key::Plain('x')), true)
    }

    #[test]
    fn held_keys_can_be_replayed_in_batches_without_letting_new_keys_jump_the_queue() {
        let shared = Shared::new();
        shared.begin_hold();
        for (index, id) in [0x41u8, 0x42].into_iter().enumerate() {
            assert_eq!(shared.decide(&letter(id), raw(id, false), index as u64 + 1, false).verdict, Verdict::Hold);
        }

        // 第一批取走去補送。這時暫存還沒結束：補送途中打的字要排在後面，不能先交出去。
        let batch = shared.next_held_batch().expect("有兩個按鍵要補送");
        assert_eq!(batch.iter().map(|(raw, _)| raw.vk).collect::<Vec<_>>(), [0x41, 0x42]);
        assert_eq!(batch[0].1, letter(0x41), "原本的事件要一併交回，補送之後才能接著累積");
        assert!(shared.is_holding());
        assert_eq!(shared.decide(&letter(0x43), raw(0x43, false), 3, false).verdict, Verdict::Hold);

        let batch = shared.next_held_batch().expect("補送途中又多了一個");
        assert_eq!(batch.iter().map(|(raw, _)| raw.vk).collect::<Vec<_>>(), [0x43]);
        assert!(shared.is_holding());

        // 沒有新的按鍵了：到這裡才結束暫存。
        assert_eq!(shared.next_held_batch(), None);
        assert!(!shared.is_holding());
        assert_eq!(shared.decide(&letter(0x44), raw(0x44, false), 4, false), Decision::PASS);
        assert_eq!(shared.next_held_batch(), None);
    }

    #[test]
    fn a_hold_ended_by_the_failsafe_is_remembered_until_it_is_asked_about() {
        let shared = Shared::new();
        shared.begin_hold();
        assert!(!shared.hold_expired());
        let later = Instant::now() + Duration::from_millis(HOLD_FAILSAFE_MS);
        assert!(shared.take_expired_hold(later).is_some());
        // 背景執行緒要知道這件事：使用者的按鍵已經被補送到畫面上，原本算好的字數對不上了。
        assert!(shared.hold_expired());
        assert!(shared.hold_expired(), "只是查看，不會清掉");
        assert!(shared.take_hold_expired());
        assert!(!shared.hold_expired());
        assert!(!shared.take_hold_expired());

        // 正常結束的暫存不算。
        shared.begin_hold();
        shared.release();
        assert!(!shared.hold_expired());
        shared.begin_hold();
        assert_eq!(shared.next_held_batch(), None);
        assert!(!shared.hold_expired());
    }

    #[test]
    fn a_click_during_a_hold_is_remembered_until_the_hold_ends() {
        let shared = Shared::new();
        shared.mouse_down();
        assert!(!shared.clicked_during_hold(), "沒有在暫存時的點擊不算");
        shared.begin_hold();
        assert!(!shared.clicked_during_hold());
        // 滑鼠點擊不會被暫存。點了之後游標可能已經不在原處，正在送的按鍵不能再送。
        shared.mouse_down();
        assert!(shared.clicked_during_hold());
        shared.release();
        assert!(!shared.clicked_during_hold());

        // 分批補送結束時也一樣清掉。
        shared.begin_hold();
        shared.mouse_down();
        assert_eq!(shared.next_held_batch(), None);
        assert!(!shared.clicked_during_hold());
    }

    #[test]
    fn modifiers_held_back_from_the_system_are_reported() {
        const LCTRL: u8 = 0xA2;
        let shared = Shared::new();
        assert_eq!(shared.held_modifiers(), Modifiers::NONE);
        shared.begin_hold();
        let ctrl = key(LCTRL, KeyKind::Modifier, true);
        assert_eq!(shared.decide(&ctrl, raw(LCTRL, false), 1, false).verdict, Verdict::Hold);
        assert_eq!(shared.held_modifiers(), Modifiers { ctrl: true, ..Modifiers::NONE });
        // 補送之後系統就知道了。
        shared.release();
        assert_eq!(shared.held_modifiers(), Modifiers::NONE);
    }

    #[test]
    fn a_key_decided_while_the_hold_is_ending_is_never_left_behind() {
        // 判定「暫存」和放進佇列之間如果被結束暫存插隊，那個按鍵會留在佇列裡，到下一次轉換才被補送。
        // 這裡讓兩條執行緒搶同一段：結束暫存之後馬上再取一次，一定要是空的。
        const ROUNDS: usize = 100_000;
        let shared = Shared::new();
        let typist = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                for seq in 1..=ROUNDS as u64 * 4 {
                    shared.decide(&letter(0x41), raw(0x41, false), seq, false);
                }
            })
        };
        let mut stranded = 0;
        for _ in 0..ROUNDS {
            shared.begin_hold();
            std::thread::yield_now();
            shared.release();
            stranded += shared.release().len();
        }
        typist.join().unwrap();
        assert_eq!(stranded, 0);
    }

    #[test]
    fn nothing_expires_when_no_hold_is_active() {
        let shared = Shared::new();
        assert_eq!(shared.take_expired_hold(Instant::now() + Duration::from_secs(60)), None);
    }

    #[test]
    fn sequence_numbers_start_at_one_and_increase() {
        let shared = Shared::new();
        assert_eq!(shared.next_seq(), 1);
        assert_eq!(shared.next_seq(), 2);
    }

    #[test]
    fn clicks_inside_the_overlay_are_recognized() {
        let shared = Shared::new();
        assert!(!shared.overlay_contains(10, 10));
        shared.set_overlay_rect(Some(ScreenRect { left: 0, top: 0, right: 100, bottom: 50 }));
        assert!(shared.overlay_contains(0, 0));
        assert!(shared.overlay_contains(99, 49));
        assert!(!shared.overlay_contains(100, 49));
        assert!(!shared.overlay_contains(99, 50));
        assert!(!shared.overlay_contains(-1, 10));
        shared.set_overlay_rect(None);
        assert!(!shared.overlay_contains(10, 10));
    }

    #[test]
    fn a_poisoned_lock_does_not_stop_the_hook() {
        let shared = Shared::new();
        let poisoner = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                let _guard = shared.gate.lock().unwrap();
                panic!("故意讓鎖中毒");
            })
        };
        assert!(poisoner.join().is_err());
        let event = key(0x41, KeyKind::Char(Key::Plain('a')), true);
        assert_eq!(shared.decide(&event, raw(0x41, false), 1, false), Decision::PASS);
    }
}
