//! 向 Windows 安裝低階鍵盤與滑鼠攔截，並在專用的執行緒上跑訊息迴圈。
//!
//! 低階攔截的回呼是由安裝它的執行緒在取訊息時被呼叫的，所以這條執行緒必須一直在取訊息，
//! 而且不能做任何會卡住的事。

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use forgotshift_state::key::{classify, key_for_char, vk};
use forgotshift_state::{KeyEvent, KeyKind, Modifiers};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CAPITAL, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, KillTimer, LLKHF_EXTENDED, LLKHF_INJECTED,
    LLKHF_UP, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN,
    WM_TIMER, WM_USER, WM_XBUTTONDOWN,
};

use crate::{HeldKey, HookEvent, INJECT_SIGNATURE, REINSTALL_INTERVAL_MS, Shared, needs_current_snapshot};

/// 要求攔截執行緒立刻重新安裝攔截的執行緒訊息。
const MSG_REINSTALL: u32 = WM_APP + 1;

/// 暫存期間多久檢查一次是否超過保險時限。
///
/// 只在有按鍵被暫存時才計時；100 毫秒讓實際放掉的時間最多比時限晚這麼多。
const HOLD_CHECK_INTERVAL_MS: u32 = 100;

/// 虛擬鍵碼的數量：一個位元組能表示的範圍。
const KEY_COUNT: usize = 256;

type Sink = Box<dyn Fn(HookEvent)>;

/// 攔截執行緒自己的狀態。回呼沒有參數可以帶資料，所以放在執行緒區域變數裡。
struct State {
    shared: Arc<Shared>,
    sink: Sink,
    keyboard: Option<HHOOK>,
    mouse: Option<HHOOK>,
    /// 目前按著的鍵，用來認出按住不放的連發（低階攔截不會標示連發）。
    down: [bool; KEY_COUNT],
    /// 檢查暫存時限的計時器，0 表示沒有在計時。
    hold_timer: usize,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// 執行中的攔截執行緒。丟棄時會移除攔截並結束執行緒。
pub struct HookThread {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HookThread {
    /// 啟動攔截執行緒。`sink` 會在攔截執行緒上被呼叫，必須立刻返回，例如只把事件放進佇列。
    ///
    /// 安裝失敗時回傳 Windows 的錯誤代碼。
    pub fn spawn(shared: Arc<Shared>, sink: impl Fn(HookEvent) + Send + 'static) -> Result<HookThread, i32> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("forgotshift-hook".to_owned())
            .spawn(move || run(shared, Box::new(sink), &ready_tx))
            .map_err(|error| error.raw_os_error().unwrap_or(-1))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(HookThread { thread_id, join: Some(join) }),
            Ok(Err(code)) => {
                let _ = join.join();
                Err(code)
            }
            Err(_) => Err(-1),
        }
    }

    /// 立刻重新安裝攔截。睡眠喚醒、解除鎖定之後呼叫。
    pub fn reinstall(&self) {
        // 執行緒已經結束時會失敗，沒有需要處理的事。
        // SAFETY：只傳遞數值，沒有指標。
        let _ = unsafe { PostThreadMessageW(self.thread_id, MSG_REINSTALL, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        // SAFETY：只傳遞數值，沒有指標。
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(shared: Arc<Shared>, sink: Sink, ready: &mpsc::Sender<Result<u32, i32>>) {
    // 先讓系統替這條執行緒建立訊息佇列，之後別的執行緒才能對它投遞訊息。
    let mut message = MSG::default();
    // SAFETY：`message` 是有效的可寫入位置；PM_NOREMOVE 不會取走任何訊息。
    let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };

    STATE.with_borrow_mut(|state| {
        *state = Some(State { shared, sink, keyboard: None, mouse: None, down: [false; KEY_COUNT], hold_timer: 0 });
    });
    if let Err(code) = install() {
        uninstall();
        STATE.with_borrow_mut(|state| *state = None);
        let _ = ready.send(Err(code));
        return;
    }
    // SAFETY：GetCurrentThreadId 沒有前提。
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    // SAFETY：不指定視窗的計時器，訊息會投遞到這條執行緒的佇列。
    let timer = unsafe { SetTimer(None, 0, REINSTALL_INTERVAL_MS, None) };
    loop {
        // SAFETY：`message` 是有效的可寫入位置。
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        // 0 是 WM_QUIT，-1 是錯誤：兩者都結束。
        if result.0 <= 0 {
            break;
        }
        let is_reinstall_timer = message.message == WM_TIMER && message.wParam.0 == timer;
        if message.message == MSG_REINSTALL || is_reinstall_timer {
            uninstall();
            if let Err(code) = install() {
                emit(HookEvent::InstallFailed { code });
            }
        } else if message.message == WM_TIMER {
            check_hold();
        }
    }
    stop_hold_timer();
    if timer != 0 {
        // SAFETY：`timer` 是上面 SetTimer 傳回的識別碼。
        let _ = unsafe { KillTimer(None, timer) };
    }
    uninstall();
    STATE.with_borrow_mut(|state| *state = None);
}

fn install() -> Result<(), i32> {
    // SAFETY：傳入空指標取得本程式自己的模組代碼。
    let module = unsafe { GetModuleHandleW(None) }.map_err(|error| crate::win32_code(error.code().0))?;
    let instance = HINSTANCE(module.0);
    // SAFETY：回呼是本檔案裡符合 HOOKPROC 簽章的函式，程式執行期間一直存在。
    let keyboard = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(instance), 0) }
        .map_err(|error| crate::win32_code(error.code().0))?;
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.keyboard = Some(keyboard);
        }
    });
    // SAFETY：同上。
    let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(instance), 0) }
        .map_err(|error| crate::win32_code(error.code().0))?;
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.mouse = Some(mouse);
        }
    });
    Ok(())
}

fn uninstall() {
    let hooks = STATE.with_borrow_mut(|state| match state {
        Some(state) => [state.keyboard.take(), state.mouse.take()],
        None => [None, None],
    });
    for hook in hooks.into_iter().flatten() {
        // 攔截已經被系統移除時會失敗，那正是需要重裝的情況，不用處理。
        // SAFETY：`hook` 是 SetWindowsHookExW 傳回、還沒被這裡移除過的代碼。
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }
}

/// 把暫存的按鍵照原樣補送給前景程式。回傳是否全部送出。
///
/// 補送的按鍵帶有 [`INJECT_SIGNATURE`]，攔截端看到會略過，不會被當成新的輸入。
pub fn replay_held_keys(keys: &[HeldKey]) -> bool {
    if keys.is_empty() {
        return true;
    }
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|key| {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if key.up {
                flags |= KEYEVENTF_KEYUP;
            }
            if key.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(key.vk),
                        wScan: key.scan,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: INJECT_SIGNATURE,
                    },
                },
            }
        })
        .collect();
    // INPUT 的大小遠小於 i32 的上限。
    let size = size_of::<INPUT>() as i32;
    // SAFETY：`inputs` 是完整初始化的 INPUT 陣列，`size` 是單一元素的大小。
    let sent = unsafe { SendInput(&inputs, size) };
    sent as usize == inputs.len()
}

/// 有按鍵被暫存時開始計時，之後由 [`check_hold`] 定期檢查。
fn start_hold_timer() {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        let Some(state) = state.as_mut() else { return };
        if state.hold_timer == 0 {
            // SAFETY：不指定視窗的計時器，訊息會投遞到這條執行緒的佇列。
            state.hold_timer = unsafe { SetTimer(None, 0, HOLD_CHECK_INTERVAL_MS, None) };
        }
    });
}

fn stop_hold_timer() {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return };
        let Some(state) = state.as_mut() else { return };
        let timer = std::mem::take(&mut state.hold_timer);
        if timer != 0 {
            // SAFETY：`timer` 是 SetTimer 傳回、還沒被取消過的識別碼。
            let _ = unsafe { KillTimer(None, timer) };
        }
    });
}

/// 暫存超過保險時限就自己放掉並補送；暫存已經正常結束就停止計時。
fn check_hold() {
    let Some(shared) = STATE.with(|state| {
        let state = state.try_borrow().ok()?;
        Some(Arc::clone(&state.as_ref()?.shared))
    }) else {
        return;
    };
    if let Some(keys) = shared.take_expired_hold(Instant::now()) {
        stop_hold_timer();
        // 送不出去時沒有別的辦法補救，照樣通知背景執行緒留下紀錄。
        let _ = replay_held_keys(&keys);
        emit(HookEvent::HoldTimedOut);
    } else if !shared.is_holding() {
        stop_hold_timer();
    }
}

fn emit(event: HookEvent) {
    // 回呼有可能在處理事件的途中被系統再次呼叫（重入），這時借用會失敗：放掉這個事件。
    STATE.with(|state| {
        if let Ok(state) = state.try_borrow()
            && let Some(state) = state.as_ref()
        {
            (state.sink)(event);
        }
    });
}

/// 這個鍵現在是否按著。不算正在處理的這個鍵自己。
fn is_down(vk: u16, current: u32) -> bool {
    // GetAsyncKeyState 在低階攔截裡回報的是這個事件發生之前的狀態。
    // SAFETY：GetAsyncKeyState 接受任何數值。
    u32::from(vk) != current && unsafe { GetAsyncKeyState(i32::from(vk)) } < 0
}

fn modifiers(current: u32) -> Modifiers {
    Modifiers {
        shift: is_down(VK_LSHIFT.0, current) || is_down(VK_RSHIFT.0, current),
        ctrl: is_down(VK_LCONTROL.0, current) || is_down(VK_RCONTROL.0, current),
        alt: is_down(VK_LMENU.0, current) || is_down(VK_RMENU.0, current),
        win: is_down(VK_LWIN.0, current) || is_down(VK_RWIN.0, current),
    }
}

/// 處理一個鍵盤事件。回傳 `true` 表示不要交給其他程式。
fn on_key(info: &KBDLLHOOKSTRUCT) -> bool {
    if info.dwExtraInfo == INJECT_SIGNATURE {
        return false;
    }
    let down = !info.flags.contains(LLKHF_UP);
    let Some(shared) = STATE.with(|state| {
        let state = state.try_borrow().ok()?;
        Some(Arc::clone(&state.as_ref()?.shared))
    }) else {
        return false;
    };
    // 暫存期間按下的修飾鍵沒有交給系統，系統查不到它們按著：補上去，這段期間的組合鍵才認得出來。
    let mods = modifiers(info.vkCode).or(shared.held_modifiers());
    let injected = info.flags.contains(LLKHF_INJECTED);
    let simulated = injected && shared.accepts_simulated_keys();
    // 測試模式：其他程式以 Unicode 直接送出的字元（鍵碼是 VK_PACKET，掃描碼的位置放的是字元），
    // 換成英文鍵盤上打出同一個字元的按鍵。
    let typed = if simulated && info.vkCode == vk::PACKET {
        char::from_u32(info.scanCode).and_then(key_for_char)
    } else {
        None
    };
    let (vk_code, kind) = match typed {
        Some(found) => found,
        None if shared.undo_hotkey().is_some_and(|hotkey| hotkey.matches(info.vkCode, mods)) => {
            (info.vkCode, KeyKind::UndoHotkey)
        }
        None => (info.vkCode, classify(info.vkCode, mods.shift)),
    };
    // 其他程式的模擬按鍵平常不列入偵測，只通知背景執行緒重新計算。
    // 測試模式下，換不成按鍵的文字（例如直接送出的中文字）也一樣。
    if injected && (!simulated || kind == KeyKind::Text) {
        if down {
            emit(HookEvent::ForeignKey(kind));
        }
        return false;
    }
    // 超出一個位元組的鍵碼不是實體鍵盤會送出的，不處理。
    let Ok(id) = u8::try_from(vk_code) else { return false };

    let repeat = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else { return false };
        let Some(state) = state.as_mut() else { return false };
        let was_down = std::mem::replace(&mut state.down[usize::from(id)], down);
        down && was_down
    });
    // SAFETY：GetKeyState 接受任何數值。最低位元是切換狀態。
    let caps_lock = unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) } & 1 != 0;
    // SAFETY：GetTickCount64 沒有前提。
    let time_ms = unsafe { GetTickCount64() };
    let key = KeyEvent { id, kind, down, repeat, mods, caps_lock, time_ms };
    let raw = HeldKey {
        vk: u16::from(id),
        // 掃描碼只有低 16 位元有意義。從 Unicode 字元換來的按鍵沒有掃描碼。
        scan: if typed.is_some() { 0 } else { (info.scanCode & 0xFFFF) as u16 },
        extended: info.flags.contains(LLKHF_EXTENDED),
        up: !down,
    };

    let seq = shared.next_seq();
    let decision = shared.decide(&key, raw, seq, needs_current_snapshot(&key));
    if decision.verdict == forgotshift_state::Verdict::Hold {
        start_hold_timer();
    }
    emit(HookEvent::Key { key, decision, seq });
    decision.verdict != forgotshift_state::Verdict::Pass
}

fn on_mouse(message: u32, info: &MSLLHOOKSTRUCT) {
    if !matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        return;
    }
    let Some(shared) = STATE.with(|state| {
        let state = state.try_borrow().ok()?;
        Some(Arc::clone(&state.as_ref()?.shared))
    }) else {
        return;
    };
    if shared.overlay_contains(info.pt.x, info.pt.y) {
        return;
    }
    shared.mouse_down();
    emit(HookEvent::MouseDown);
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY：code 是 HC_ACTION 時，系統保證 lparam 指向一個有效的 KBDLLHOOKSTRUCT。
        let info = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if on_key(&info) {
            return LRESULT(1);
        }
    }
    // SAFETY：把原本的參數原封不動交給下一個攔截程式。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // 訊息代碼都在 32 位元以內。
        let message = wparam.0 as u32;
        // 滑鼠移動的事件非常多，先用訊息代碼篩掉，不碰任何鎖。
        if message != windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE {
            // SAFETY：code 是 HC_ACTION 時，系統保證 lparam 指向一個有效的 MSLLHOOKSTRUCT。
            let info = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
            on_mouse(message, &info);
        }
    }
    // SAFETY：把原本的參數原封不動交給下一個攔截程式。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
