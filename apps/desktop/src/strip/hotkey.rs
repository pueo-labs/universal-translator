//! The global shortcut on Windows.
//!
//! `RegisterHotKey` delivers its message to the thread that registered it, so
//! one thread registers the key and then waits in its own message loop. It
//! owns no window and installs no keyboard hook. It sends no keys. On a press
//! it notes which window is in front and hands that to the caller.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    SetForegroundWindow, WM_HOTKEY, WM_QUIT,
};

/// The identifier of our one hot key within its thread.
const ID: i32 = 0x5554;
/// The virtual-key code of the letter T.
const KEY_T: u32 = 0x54;

/// A key and the modifiers held with it.
#[derive(Debug, Clone, Copy)]
pub struct Combination {
    modifiers: HOT_KEY_MODIFIERS,
    key: u32,
}

/// Ctrl+Alt+T. Holding the keys down does not repeat the press.
pub fn control_alt_t() -> Combination {
    Combination {
        modifiers: MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
        key: KEY_T,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Another program, or another part of this one, holds the combination.
    Taken,
    Other,
}

/// A registered shortcut. Dropping it unregisters the key and ends the thread.
#[derive(Debug)]
pub struct Hotkey {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: Posts a plain message to a thread id. If the thread has
        // already ended the call fails and nothing else happens.
        let posted = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(join) = self.join.take()
            && posted.is_ok()
        {
            let _ = join.join();
        }
    }
}

/// Ask Windows to put one of our own windows in front. Windows allows it
/// after a shortcut press or from our window that is in front. No key is sent.
pub fn bring_forward(handle: isize) {
    // SAFETY: Accepts any value, including a stale handle, and then fails.
    let _ = unsafe { SetForegroundWindow(HWND(handle as *mut std::ffi::c_void)) };
}

/// Register `combination` and call `on_press` on each press with the handle
/// of the window in front at that moment, or 0 when there is none. The call
/// runs on the shortcut's own thread.
pub fn register(
    combination: Combination,
    on_press: impl Fn(isize) + Send + 'static,
) -> Result<Hotkey, Failure> {
    let (report, registered) = mpsc::channel();
    let join = thread::Builder::new()
        .name("shortcut".into())
        .spawn(move || {
            let mut message = MSG::default();
            // SAFETY: `message` is valid for the call. Looking at the queue
            // creates it, so a message posted to this thread is not lost.
            let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
            // SAFETY: Plain values. No window: the message comes to this thread.
            let result =
                unsafe { RegisterHotKey(None, ID, combination.modifiers, combination.key) }
                    .map_err(|error| {
                        if error.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
                            Failure::Taken
                        } else {
                            Failure::Other
                        }
                    });
            let ok = result.is_ok();
            // SAFETY: No arguments.
            let thread = unsafe { GetCurrentThreadId() };
            let told = report.send(result.map(|()| thread)).is_ok();
            if !ok {
                return;
            }
            if !told {
                // Nobody is waiting for the shortcut. Give it back.
                // SAFETY: Pairs with the successful registration above.
                let _ = unsafe { UnregisterHotKey(None, ID) };
                return;
            }
            loop {
                // SAFETY: `message` is valid for the call. It waits for the
                // next message for this thread.
                let got = unsafe { GetMessageW(&mut message, None, 0, 0) };
                // Zero is WM_QUIT. Below zero is an error.
                if got.0 <= 0 {
                    break;
                }
                if message.message == WM_HOTKEY && message.wParam.0 == ID as usize {
                    // SAFETY: No arguments. May be null, which becomes 0.
                    let front = unsafe { GetForegroundWindow() };
                    on_press(front.0 as isize);
                }
            }
            // SAFETY: Pairs with the successful registration on this thread.
            let _ = unsafe { UnregisterHotKey(None, ID) };
        })
        .map_err(|_| Failure::Other)?;
    match registered.recv() {
        Ok(Ok(thread)) => Ok(Hotkey {
            thread,
            join: Some(join),
        }),
        Ok(Err(failure)) => {
            let _ = join.join();
            Err(failure)
        }
        Err(_) => Err(Failure::Other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::Win32::UI::Input::KeyboardAndMouse::MOD_SHIFT;

    /// A combination nobody types. F24 is not on ordinary keyboards. The
    /// tests never register the real shortcut, so a running copy of the app
    /// is not disturbed.
    fn unlikely(key: u32) -> Combination {
        Combination {
            modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            key,
        }
    }

    /// A session without an interactive desktop, such as a build service,
    /// cannot hold a hot key at all. The test has nothing to check there.
    fn or_skip<T>(registered: Result<T, Failure>) -> Option<T> {
        match registered {
            Ok(held) => Some(held),
            Err(Failure::Other) => {
                eprintln!("skipped: this session cannot register a hot key");
                None
            }
            Err(Failure::Taken) => panic!("the test combination is already held"),
        }
    }

    #[test]
    fn a_press_reaches_the_caller_and_dropping_ends_the_thread() {
        const F24: u32 = 0x87;
        let (seen, presses) = mpsc::channel();
        let Some(hotkey) = or_skip(register(unlikely(F24), move |window| {
            let _ = seen.send(window);
        })) else {
            return;
        };
        // Stand in for the key press. No key is sent to the system.
        // SAFETY: Posts a plain message to the thread registered above.
        unsafe {
            PostThreadMessageW(hotkey.thread, WM_HOTKEY, WPARAM(ID as usize), LPARAM(0))
                .expect("post");
        }
        presses
            .recv_timeout(Duration::from_secs(5))
            .expect("the press was not passed on");
        // A hot key with another identifier is not ours.
        // SAFETY: As above.
        unsafe {
            PostThreadMessageW(hotkey.thread, WM_HOTKEY, WPARAM(1), LPARAM(0)).expect("post");
        }
        assert!(presses.recv_timeout(Duration::from_millis(200)).is_err());
        drop(hotkey);
        // The sender lived in the thread. It is gone once the thread ended.
        assert_eq!(
            presses.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_combination_that_is_held_is_reported_as_taken_and_freed_on_drop() {
        const F23: u32 = 0x86;
        let Some(first) = or_skip(register(unlikely(F23), |_| {})) else {
            return;
        };
        assert_eq!(
            register(unlikely(F23), |_| {}).map(|_| ()),
            Err(Failure::Taken)
        );
        drop(first);
        register(unlikely(F23), |_| {}).expect("free again after the drop");
    }
}
