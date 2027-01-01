use std::{
    sync::mpsc::{Sender, channel},
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

pub const AGAIN: u32 = WM_APP + 1;
pub const BREAK: u32 = WM_APP + 2;

pub struct Hook {
    id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hook {
    pub fn start(set: fn() -> Result<HHOOK>) -> Option<Self> {
        let (tx, rx) = channel();
        let thread = thread::Builder::new().stack_size(256 * 1024).spawn(move || listen(set, tx)).ok()?;
        rx.recv().ok().map(|id| Self { id, thread: Some(thread) })
    }

    pub fn tell(&self, m: u32) {
        let _ = unsafe { PostThreadMessageW(self.id, m, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        self.tell(WM_QUIT);
        let _ = self.thread.take().map(|t| t.join());
    }
}

fn listen(set: fn() -> Result<HHOOK>, ready: Sender<u32>) {
    unsafe {
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let Ok(mut h) = set() else { return };
        let _ = ready.send(GetCurrentThreadId());
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            match m.message {
                AGAIN if m.hwnd.is_invalid() => {
                    if let Ok(new) = set() {
                        let _ = UnhookWindowsHookEx(std::mem::replace(&mut h, new));
                    }
                }
                BREAK if m.hwnd.is_invalid() => {
                    let _ = UnhookWindowsHookEx(h);
                }
                _ => {
                    DispatchMessageW(&m);
                }
            }
        }
        let _ = UnhookWindowsHookEx(h);
    }
}
