//! Single-instance guard (Windows named mutex) and window activation.
//!
//! Two VoiceChanger processes writing to the same output (and both opening
//! the microphone) caused doubled/competing audio. A second launch now
//! detects the running instance and asks the existing window to come to the
//! foreground instead of starting another engine.
//!
//! Only Windows APIs already available in the process are used through raw
//! `extern "system"` declarations (no new crate dependency):
//! `CreateMutexW`/`GetLastError`/`CloseHandle` from kernel32 and
//! `FindWindowW`/`IsIconic`/`ShowWindow`/`SetForegroundWindow`/
//! `AllowSetForegroundWindow`/`GetWindowThreadProcessId`/`BringWindowToTop`
//! from user32.
//!
//! Updater restart compatibility: `updater::install_update` starts the new
//! executable with [`UPDATE_RESTART_ARG`]; the new process skips the
//! "bring forward and quit" path and waits briefly for the old process to
//! release the mutex before taking ownership, so a self-update still starts
//! the new version.

/// Command-line argument passed to the executable spawned by the updater.
pub const UPDATE_RESTART_ARG: &str = "--restarted-by-update";

/// True when the command line asks for the updater-restart path.
pub fn args_request_update_restart<I: IntoIterator<Item = String>>(args: I) -> bool {
    args.into_iter().any(|arg| arg == UPDATE_RESTART_ARG)
}

/// True when this process was started by the in-app updater.
pub fn is_update_restart() -> bool {
    args_request_update_restart(std::env::args())
}

/// Outcome of trying to become the single running instance.
pub enum Acquire {
    /// This process owns the guard; keep it alive for the whole run.
    Primary(InstanceGuard),
    /// Another VoiceChanger instance already owns the guard.
    AlreadyRunning,
}

/// Owner of the named mutex. Dropping it releases the name.
pub struct InstanceGuard {
    #[cfg(windows)]
    handle: *mut core::ffi::c_void,
}

// The raw handle is only closed in `Drop`; it is safe to move between threads.
unsafe impl Send for InstanceGuard {}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if !self.handle.is_null() {
            // SAFETY: handle came from CreateMutexW and is closed exactly once.
            unsafe {
                imp::close_handle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Acquire, InstanceGuard};
    use core::ffi::c_void;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SW_RESTORE: i32 = 9;
    const SW_SHOW: i32 = 5;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            attributes: *mut c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(class_name: *const u16, window_title: *const u16) -> *mut c_void;
        fn IsIconic(hwnd: *mut c_void) -> i32;
        fn ShowWindow(hwnd: *mut c_void, command: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn BringWindowToTop(hwnd: *mut c_void) -> i32;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
        fn AllowSetForegroundWindow(process_id: u32) -> i32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Closes a mutex handle from [`super::InstanceGuard`]'s `Drop`.
    ///
    /// # Safety
    /// `handle` must be a valid handle returned by `CreateMutexW` and not
    /// closed elsewhere.
    pub(super) unsafe fn close_handle(handle: *mut c_void) {
        unsafe {
            CloseHandle(handle);
        }
    }

    /// Window title used by `eframe::run_native("VoiceChanger", ...)`.
    const WINDOW_TITLE: &str = "VoiceChanger";
    /// Per-session (Local\) mutex name.
    const MUTEX_NAME: &str = "Local\\VoiceChanger.SingleInstance.v1";

    pub fn acquire() -> Acquire {
        acquire_named(MUTEX_NAME)
    }

    pub fn acquire_named(name: &str) -> Acquire {
        let wide_name = wide(name);
        // SAFETY: valid NUL-terminated UTF-16 name; null attributes/owner.
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide_name.as_ptr()) };
        if handle.is_null() {
            // Could not create the mutex: never block the app from starting.
            return Acquire::Primary(InstanceGuard {
                handle: std::ptr::null_mut(),
            });
        }
        // SAFETY: GetLastError reads the calling thread's last error right
        // after CreateMutexW.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            // SAFETY: we still own a reference to the existing mutex.
            unsafe {
                CloseHandle(handle);
            }
            Acquire::AlreadyRunning
        } else {
            Acquire::Primary(InstanceGuard { handle })
        }
    }

    /// Brings the existing VoiceChanger window to the foreground (restoring
    /// it first when minimized). Returns `false` when no window was found.
    /// Never called by tests (headless rule); only by a second real launch.
    pub fn bring_existing_window_forward() -> bool {
        let title = wide(WINDOW_TITLE);
        // SAFETY: null class name and valid NUL-terminated title.
        let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: hwnd is a valid window handle returned by FindWindowW.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 {
                // Lets the existing process take the foreground even if the
                // new (short-lived) process is the one with foreground rights.
                AllowSetForegroundWindow(pid);
            }
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
        true
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Acquire, InstanceGuard};

    pub fn acquire() -> Acquire {
        Acquire::Primary(InstanceGuard {})
    }

    pub fn bring_existing_window_forward() -> bool {
        false
    }
}

pub use imp::acquire;
#[cfg(windows)]
pub use imp::bring_existing_window_forward;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updater_restart_argument_is_recognised() {
        assert!(args_request_update_restart(
            ["voicechanger.exe", UPDATE_RESTART_ARG].map(String::from)
        ));
        assert!(!args_request_update_restart(
            ["voicechanger.exe", "--other"].map(String::from)
        ));
        assert!(!args_request_update_restart(Vec::<String>::new()));
    }

    #[cfg(windows)]
    #[test]
    fn named_mutex_reports_second_instance_until_the_guard_is_dropped() {
        let name = format!(
            "Local\\VoiceChanger.Test.{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let first = imp::acquire_named(&name);
        assert!(
            matches!(first, Acquire::Primary(_)),
            "first acquisition must be primary"
        );
        // A second process (or a second CreateMutexW in this one) sees the
        // existing mutex and gets `AlreadyRunning` without owning it.
        assert!(matches!(imp::acquire_named(&name), Acquire::AlreadyRunning));
        drop(first);
        // Once the first guard is released the name is free again.
        let again = imp::acquire_named(&name);
        assert!(matches!(again, Acquire::Primary(_)));
        drop(again);
    }
}
