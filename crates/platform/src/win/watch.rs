//! 監看前景視窗與鍵盤焦點的變化（切換視窗或輸入欄位時要重新計算）。

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

thread_local! {
    static CALLBACK: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// 監看中的登記。丟棄時取消監看。
///
/// 系統會在安裝監看的那條執行緒取訊息時呼叫回呼，所以這條執行緒必須有訊息迴圈，
/// 而且要在同一條執行緒上丟棄。
pub struct FocusWatch {
    hooks: Vec<HWINEVENTHOOK>,
}

impl FocusWatch {
    /// 開始監看。`callback` 只表示「可能變了」，是不是真的換了視窗或欄位由呼叫端自己比對。
    ///
    /// 本程式自己的視窗不會觸發。一條執行緒只能有一個監看，後裝的會取代先裝的回呼。
    pub fn start(callback: impl Fn() + 'static) -> FocusWatch {
        CALLBACK.with_borrow_mut(|slot| *slot = Some(Box::new(callback)));
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hooks = [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_FOCUS]
            .into_iter()
            .map(|event| {
                // SAFETY：回呼是本檔案裡符合 WINEVENTPROC 簽章的函式，程式執行期間一直存在。
                unsafe { SetWinEventHook(event, event, None, Some(on_event), 0, 0, flags) }
            })
            .filter(|hook| !hook.is_invalid())
            .collect();
        FocusWatch { hooks }
    }

    /// 是否至少有一種事件登記成功。
    pub fn is_active(&self) -> bool {
        !self.hooks.is_empty()
    }
}

impl Drop for FocusWatch {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            // SAFETY：`hook` 是 SetWinEventHook 傳回、還沒取消過的代碼。
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        CALLBACK.with_borrow_mut(|slot| *slot = None);
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    CALLBACK.with(|slot| {
        // 回呼執行途中又收到事件時借用會失敗：放掉這一次，之後的按鍵還會再比對一次。
        if let Ok(slot) = slot.try_borrow()
            && let Some(callback) = slot.as_ref()
        {
            callback();
        }
    });
}
