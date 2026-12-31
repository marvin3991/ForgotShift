//! 背景執行緒通知介面執行緒的管道。
//!
//! 內容放在共用的佇列，再對主視窗送一個不帶資料的訊息把介面執行緒叫醒。
//! 這樣訊息本身不帶指標，視窗已經不在時也只是沒有人來取。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use forgotshift_hook::ScreenRect;
use forgotshift_overlay::Content;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// 叫醒介面執行緒去取 [`UiMsg`] 的視窗訊息。
pub const WM_UI_LINK: u32 = WM_APP + 1;

/// 背景執行緒要介面執行緒做的事。
#[derive(Clone, Debug)]
pub enum UiMsg {
    /// 顯示或更新提示框，畫完回報 `generation`。
    Show {
        content: Content,
        anchor: ScreenRect,
        generation: u64,
    },
    Hide,
    /// 不提示清單有新增，設定頁開著的話要重新整理。
    NoHintChanged,
}

#[derive(Clone)]
pub struct UiLink {
    queue: Arc<Mutex<VecDeque<UiMsg>>>,
    /// 主視窗。以整數保存，才能交給別的執行緒。
    window: isize,
}

impl UiLink {
    pub fn new(window: HWND) -> UiLink {
        UiLink { queue: Arc::default(), window: window.0 as isize }
    }

    /// 可以在任何執行緒上呼叫。
    pub fn post(&self, msg: UiMsg) {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).push_back(msg);
        // 視窗已經銷毀時會失敗，這時程式正在結束，不用處理。
        // SAFETY：訊息不帶指標；視窗代碼無效時函式只會回報錯誤。
        let _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_UI_LINK, WPARAM(0), LPARAM(0)) };
    }

    /// 介面執行緒取出下一個要做的事。
    pub fn take(&self) -> Option<UiMsg> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).pop_front()
    }
}
