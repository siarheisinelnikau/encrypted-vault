//! Owns the desktop instance before the primary process touches application state.

use super::{RESTORE, class_name, wide};
use crate::error::Result;
use std::{
    io, ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, SetLastError},
    System::Threading::CreateMutexW,
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
        SMTO_BLOCK, SMTO_ERRORONEXIT, SendMessageTimeoutW,
    },
};

// Keep the existing session-local names so a running preview still receives relaunches.
const MUTEX_NAME: &str = "Local\\EncryptedVault.Main.0.1";
// Startup and a racing shutdown may briefly leave no HWND. Bound the total secondary wait.
const HANDOFF_LIMIT: Duration = Duration::from_secs(8);
const PROBE_INTERVAL: Duration = Duration::from_millis(40);
const MESSAGE_LIMIT: Duration = Duration::from_millis(500);
pub(super) const RETRY_ACTIVATION: isize = -1;

pub(super) struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: this RAII value owns exactly one live kernel handle.
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn acquire(activate_existing: bool) -> Result<Option<Instance>> {
    let name = wide(MUTEX_NAME);
    if !activate_existing {
        return claim(&name);
    }
    let class = class_name();
    let deadline = Instant::now() + HANDOFF_LIMIT;
    loop {
        if let Some(owner) = claim(&name)? {
            return Ok(Some(owner));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || activate(&class, remaining.min(MESSAGE_LIMIT)) {
            return Ok(None);
        }
        // Poll only in this short-lived secondary. It may become the next owner after a quit.
        thread::sleep(remaining.min(PROBE_INTERVAL));
    }
}

fn claim(name: &[u16]) -> Result<Option<Instance>> {
    // SAFETY: the name is nul terminated and alive. A null security descriptor uses the default.
    let (handle, status) = unsafe {
        SetLastError(0);
        let handle = CreateMutexW(ptr::null(), 0, name.as_ptr());
        (handle, GetLastError())
    };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    let handle = Instance(handle);
    // Drop a secondary handle here so its wait cannot keep the mutex name alive after shutdown.
    Ok((status != ERROR_ALREADY_EXISTS).then_some(handle))
}

fn activate(class: &[u16], timeout: Duration) -> bool {
    // SAFETY: the private class name is nul terminated. The message carries no pointers, and
    // SMTO_ERRORONEXIT handles an HWND whose thread or window disappears during the send.
    unsafe {
        let window = FindWindowW(class.as_ptr(), ptr::null());
        if window.is_null() {
            return false;
        }
        let mut process_id = 0;
        if GetWindowThreadProcessId(window, &mut process_id) == 0 {
            return false;
        }
        AllowSetForegroundWindow(process_id);
        let mut result = 0;
        let delivered = SendMessageTimeoutW(
            window,
            RESTORE,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            (timeout.as_millis() as u32).max(1),
            &mut result,
        );
        delivered != 0 && result != RETRY_ACTIVATION as usize
    }
}

#[cfg(test)]
mod tests {
    use super::{claim, wide};

    #[test]
    fn a_secondary_probe_does_not_keep_ownership_alive() {
        let name = wide(&format!(
            "Local\\EncryptedVault.Test.{}",
            crate::crypto::new_id().unwrap()
        ));
        let owner = claim(&name).unwrap().unwrap();
        assert!(claim(&name).unwrap().is_none());
        drop(owner);
        assert!(claim(&name).unwrap().is_some());
    }
}
