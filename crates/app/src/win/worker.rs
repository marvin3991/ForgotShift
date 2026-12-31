//! 背景執行緒：擁有 [`Core`]，一次處理一個訊息。
//!
//! 詞庫在這條執行緒上載入，介面不用等它。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use forgotshift_engine::Engine;
use forgotshift_hook::Shared;
use forgotshift_platform::Prober;

use super::link::UiLink;
use super::platform::WinPlatform;
use crate::core::{Core, Msg, Platform, SharedNoHint};
use crate::logfile::Logger;

/// 送給背景執行緒的訊息。
pub enum WorkerMsg {
    Core(Msg),
    /// 程式要結束了。
    Quit,
}

/// 背景執行緒需要的東西。
pub struct Setup {
    pub shared: Arc<Shared>,
    pub link: UiLink,
    pub logger: Arc<Logger>,
    pub no_hint: SharedNoHint,
    pub no_hint_path: PathBuf,
    /// 送訊息給自己：查詢游標位置的執行緒查完時用。
    pub sender: Sender<WorkerMsg>,
    pub receiver: Receiver<WorkerMsg>,
}

pub fn spawn(setup: Setup) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("forgotshift-worker".to_owned()).spawn(move || run(setup))
}

fn run(setup: Setup) {
    let Setup { shared, link, logger, no_hint, no_hint_path, sender, receiver } = setup;
    let prober = Prober::spawn(move || {
        // 主程式結束後送不出去，沒有需要處理的事。
        let _ = sender.send(WorkerMsg::Core(Msg::Located));
    });
    let platform = WinPlatform::new(shared, prober, link, logger, no_hint_path);
    let mut core = Core::new(platform, Engine::with_builtin_dictionary(), no_hint);
    core.handle(Msg::Refresh);
    loop {
        let message = match core.next_deadline() {
            Some(deadline) => {
                let wait = deadline.saturating_sub(core.platform().now_ms());
                match receiver.recv_timeout(Duration::from_millis(wait)) {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout) => WorkerMsg::Core(Msg::Tick),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match receiver.recv() {
                Ok(message) => message,
                Err(_) => break,
            },
        };
        match message {
            WorkerMsg::Core(message) => core.handle(message),
            WorkerMsg::Quit => break,
        }
    }
    // 結束前把還暫存著的按鍵還給使用者。
    core.platform().release_held_keys();
}
