//! 介面執行緒上，視窗程序交給主迴圈的事件。
//!
//! 視窗程序會被系統重入（例如選單開著的時候、移動視窗的時候），在裡面直接改程式狀態很容易出錯。
//! 所以視窗程序只做兩件事：畫自己的畫面、把「發生了什麼」放進這個佇列。
//! 主迴圈每送完一個訊息就把佇列處理完，這時才真正改動程式狀態。
//!
//! 主迴圈平常停在 `GetMessageW` 裡等訊息，所以每放進一個事件都要把它叫醒，見 [`wake`]。

use std::cell::RefCell;
use std::collections::VecDeque;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};

use super::form::FormKind;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiEvent {
    /// 背景執行緒有事情要介面執行緒做，內容在 `UiLink` 裡。
    Link,
    /// 使用者要系統匣的選單（按右鍵，或用鍵盤）。
    TrayMenu,
    /// 使用者點了系統匣圖示或通知。
    TrayOpen,
    /// 按了還原快捷鍵。
    UndoHotkey,
    /// 主視窗的計時器。
    Timer(usize),
    /// 電腦從睡眠恢復。
    Resumed,
    /// 工作列重新建立了（例如檔案總管重新啟動），系統匣圖示要再加一次。
    TaskbarCreated,
    /// 使用者又執行了一次本程式：把設定視窗叫出來。
    OpenSettings,
    /// 表單上的控制項發出的通知。
    Command { form: FormKind, id: u16, code: u16 },
    /// 使用者要關閉表單。
    Close(FormKind),
    /// 表單不再是作用中的視窗。
    Deactivated(FormKind),
}

thread_local! {
    static QUEUE: RefCell<VecDeque<UiEvent>> = const { RefCell::new(VecDeque::new()) };
}

pub fn push(event: UiEvent) {
    QUEUE.with(|queue| queue.borrow_mut().push_back(event));
    wake();
}

/// 讓主迴圈從等訊息的地方回來處理佇列。
///
/// `GetMessageW` 只有拿到「投遞」進訊息佇列的訊息才會返回。別的程式「傳送」過來的訊息不進佇列：
/// 系統在 `GetMessageW` 裡面直接呼叫視窗程序，處理完繼續等。系統匣圖示的滑鼠通知、電源事件、
/// 視窗失去作用中狀態都是這樣來的。這時放進佇列的事件如果沒有人叫醒主迴圈，就要等到下一個投遞的訊息
/// （例如使用者剛好打了字）才會被處理，可能是很久以後：在系統匣圖示上按右鍵，選單遲遲不出現。
///
/// 所以每放進一個事件，就投遞一個不帶內容的訊息給自己這條執行緒。它不屬於任何視窗，送出去時什麼也不會發生，
/// 作用只是讓 `GetMessageW` 返回。選單之類的系統迴圈可能把它收走；那些迴圈都是從主迴圈裡進去的，
/// 結束後一樣會回到主迴圈處理佇列。
fn wake() {
    // SAFETY：兩個函式都沒有前提；訊息不帶指標。投遞失敗（訊息佇列滿了）時事件仍在佇列裡，
    // 佇列滿表示後面還有訊息，主迴圈處理到它們的時候就會處理這個事件。
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

pub fn pop() -> Option<UiEvent> {
    QUEUE.with(|queue| queue.borrow_mut().pop_front())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use windows::Win32::Foundation::{HWND, LRESULT};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, KillTimer, MSG,
        RegisterClassExW, SendNotifyMessageW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_TIMER, WNDCLASSEXW,
    };
    use windows::core::w;

    use super::*;

    /// 測試用的視窗收到這個訊息就放一個事件進佇列，和主視窗收到系統匣通知時做的事相同。
    const WM_NOTIFY_TEST: u32 = WM_APP + 100;
    /// 保險用的計時器。主迴圈沒有被叫醒時由它讓 `GetMessageW` 返回，測試才會失敗而不是一直等下去。
    const SAFETY_TIMER: usize = 1;
    /// 等多久算「沒有被叫醒」。被叫醒的話是立刻返回，這個值只決定失敗時要等多久。
    const SAFETY_MS: u32 = 3_000;

    unsafe extern "system" fn test_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == WM_NOTIFY_TEST {
            push(UiEvent::TrayMenu);
            return LRESULT(0);
        }
        // SAFETY：把訊息原樣交給系統的預設處理。
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// 建立一個只收訊息、不顯示的視窗。
    fn test_window() -> HWND {
        let class = WNDCLASSEXW {
            // 結構的大小遠小於 u32 的上限。
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(test_proc),
            lpszClassName: w!("ForgotShift.Test.Events"),
            ..Default::default()
        };
        // SAFETY：`class` 的欄位都有效，類別名稱是以 0 結尾的字串常數；視窗沒有選單和額外參數。
        unsafe {
            RegisterClassExW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.lpszClassName,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("建立測試用的視窗")
    }

    /// 系統匣右鍵選單很久才出現的那個問題（2026-12-28）：別的執行緒「傳送」來的訊息是在 `GetMessageW`
    /// 裡面處理的，這時放進佇列的事件要能讓 `GetMessageW` 立刻返回。
    #[test]
    fn an_event_pushed_while_handling_a_sent_message_wakes_the_loop() {
        let window = test_window();
        // SAFETY：`window` 是這條執行緒剛建立的視窗。
        unsafe { SetTimer(Some(window), SAFETY_TIMER, SAFETY_MS, None) };

        // 視窗代碼不能直接帶到另一條執行緒，先轉成整數。
        let raw = window.0 as isize;
        let sender = thread::spawn(move || {
            // SAFETY：視窗在主測試執行緒結束前都存在；訊息不帶指標。從別的執行緒呼叫時，這個函式不等對方處理就返回，
            // 訊息也不進對方的訊息佇列，和檔案總管通知系統匣圖示的方式相同。
            unsafe { SendNotifyMessageW(HWND(raw as *mut _), WM_NOTIFY_TEST, WPARAM(0), LPARAM(0)) }
        });

        let mut message = MSG::default();
        let mut woke_by_safety_timer = false;
        let event = loop {
            if let Some(event) = pop() {
                break event;
            }
            // SAFETY：`message` 是有效的可寫入位置。
            let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
            assert!(result.0 > 0, "訊息迴圈不該在這裡結束");
            if message.message == WM_TIMER && message.wParam.0 == SAFETY_TIMER {
                woke_by_safety_timer = true;
            }
            // SAFETY：`message` 是剛取得的訊息。
            unsafe { DispatchMessageW(&message) };
        };

        sender.join().expect("傳送訊息的執行緒").expect("傳送訊息");
        // SAFETY：計時器和視窗都是這個測試建立的。
        unsafe {
            let _ = KillTimer(Some(window), SAFETY_TIMER);
            let _ = DestroyWindow(window);
        }
        assert_eq!(event, UiEvent::TrayMenu);
        assert!(!woke_by_safety_timer, "事件放進佇列後主迴圈沒有被叫醒，等到 {SAFETY_MS} 毫秒後的計時器才處理");
    }

    #[test]
    fn events_come_out_in_the_order_they_went_in() {
        push(UiEvent::TrayOpen);
        push(UiEvent::Resumed);
        assert_eq!(pop(), Some(UiEvent::TrayOpen));
        assert_eq!(pop(), Some(UiEvent::Resumed));
        assert_eq!(pop(), None);
    }
}
