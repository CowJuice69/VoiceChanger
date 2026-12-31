//! Single-instance guard (Windows named mutex), window activation and
//! no-window user feedback.
//!
//! Two VoiceChanger processes writing to the same output (and both opening
//! the microphone) caused doubled/competing audio. A second launch now
//! detects the running instance, asks it to show itself and exits instead of
//! starting another engine.
//!
//! Only Windows APIs already available in the process are used through raw
//! `extern "system"` declarations (no new crate dependency):
//! `CreateMutexW`/`CreateEventW`/`OpenEventW`/`SetEvent`/`WaitForSingleObject`/
//! `CreateEvent`/`OpenProcess`/`QueryFullProcessImageNameW`/`CloseHandle` from
//! kernel32 and `EnumWindows`/`GetWindowTextW`/`GetWindowThreadProcessId`/
//! `IsIconic`/`ShowWindow`/`SetForegroundWindow`/`AllowSetForegroundWindow`/
//! `BringWindowToTop`/`MessageBoxW` from user32.
//!
//! Matching a running window: top-level windows are enumerated and a window
//! is accepted only when it belongs to **another** process whose executable
//! image name is `voicechanger.exe` and whose title is `VoiceChanger`. A
//! folder window or another program that happens to use that title is never
//! touched.
//!
//! Hidden-in-tray case: `close_to_tray` hides the window with egui's
//! `ViewportCommand::Visible(false)`, which leaves the native window existing
//! (hidden). The primary instance creates an auto-reset named show event; the
//! secondary signals it. The primary checks it in `App::tick` (which runs even
//! while the window is hidden) and calls its own `show_window` path — the
//! same one the tray "Show window" item uses (`Visible(true)`,
//! `Minimized(false)`, `Focus`) — so the app's egui state agrees that the
//! window is visible again. The secondary also calls the native
//! show/foreground APIs so an older instance (without the event) still comes
//! forward.
//!
//! Updater restart compatibility: `updater::install_update` starts the new
//! executable with [`UPDATE_RESTART_ARG`]; the new process does not try to
//! bring an old window forward, waits briefly for the old process to release
//! the mutex and then becomes the primary instance.

use std::sync::atomic::{AtomicIsize, Ordering};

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

/// Owner of the named mutex and of the show-request event. Dropping it
/// releases both names.
pub struct InstanceGuard {
    #[cfg(windows)]
    handle: *mut core::ffi::c_void,
    #[cfg(windows)]
    event: *mut core::ffi::c_void,
}

// The raw handles are only closed in `Drop`; they are safe to move.
unsafe impl Send for InstanceGuard {}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if !self.handle.is_null() {
                // SAFETY: handle came from CreateMutexW and is closed once.
                unsafe {
                    imp::close_handle(self.handle);
                }
            }
            if !self.event.is_null() {
                // SAFETY: event came from CreateEventW and is closed once.
                unsafe {
                    imp::close_handle(self.event);
                }
            }
        }
    }
}

/// Event handle of the primary instance, for [`take_show_request`].
static PRIMARY_EVENT: AtomicIsize = AtomicIsize::new(0);

/// True when the primary instance was asked (by a second launch) to show its
/// window. Auto-resets, so each request is delivered once.
pub fn take_show_request() -> bool {
    let raw = PRIMARY_EVENT.load(Ordering::Relaxed);
    if raw == 0 {
        return false;
    }
    imp::wait_event(raw as *mut core::ffi::c_void)
}

/// Message shown when another instance exists but no VoiceChanger window can
/// be found (for example it is still starting or has no window yet).
pub fn already_running_message(pt: bool) -> &'static str {
    if pt {
        "O VoiceChanger já está em execução, mas a janela não foi encontrada para ser trazida para a frente. Procure o ícone do VoiceChanger na área de notificação (bandeja do sistema) e clique nele."
    } else {
        "VoiceChanger is already running, but its window could not be found to bring it forward. Look for the VoiceChanger icon in the notification area (system tray) and click it."
    }
}

/// True only for a window of another process whose image is
/// `voicechanger.exe` and whose title is `VoiceChanger`.
pub fn window_matches_voicechanger(
    title: &str,
    exe_basename: &str,
    own_pid: u32,
    window_pid: u32,
) -> bool {
    title == "VoiceChanger"
        && exe_basename.eq_ignore_ascii_case("voicechanger.exe")
        && window_pid != 0
        && window_pid != own_pid
}

#[cfg(windows)]
mod imp {
    use super::{Acquire, InstanceGuard};
    use core::ffi::c_void;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SW_RESTORE: i32 = 9;
    const SW_SHOW: i32 = 5;
    const WAIT_OBJECT_0: u32 = 0;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const MB_OK: u32 = 0x0;
    const MB_ICONINFORMATION: u32 = 0x40;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            attributes: *mut c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn CreateEventW(
            attributes: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn SetEvent(event: *mut c_void) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            callback: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32>,
            lparam: *mut c_void,
        ) -> i32;
        fn GetWindowTextW(hwnd: *mut c_void, text: *mut u16, max_count: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
        fn IsIconic(hwnd: *mut c_void) -> i32;
        fn ShowWindow(hwnd: *mut c_void, command: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn BringWindowToTop(hwnd: *mut c_void) -> i32;
        fn AllowSetForegroundWindow(process_id: u32) -> i32;
        fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Closes a handle from [`super::InstanceGuard`]'s `Drop`.
    ///
    /// # Safety
    /// `handle` must be a valid handle and must not be closed elsewhere.
    pub(super) unsafe fn close_handle(handle: *mut c_void) {
        unsafe {
            CloseHandle(handle);
        }
    }

    pub(super) fn wait_event(event: *mut c_void) -> bool {
        // SAFETY: event is a live auto-reset event handle; timeout 0 polls.
        unsafe { WaitForSingleObject(event, 0) == WAIT_OBJECT_0 }
    }

    /// Window title used by `eframe::run_native("VoiceChanger", ...)`.
    const WINDOW_TITLE: &str = "VoiceChanger";
    /// Per-session (Local\) mutex name and show-event name.
    const MUTEX_NAME: &str = "Local\\VoiceChanger.SingleInstance.v1";

    fn event_name(mutex_name: &str) -> String {
        format!("{mutex_name}.ShowWindow")
    }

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
                event: std::ptr::null_mut(),
            });
        }
        // SAFETY: reads the calling thread's last error right after CreateMutexW.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            // SAFETY: we still own a reference to the existing mutex.
            unsafe {
                close_handle(handle);
            }
            Acquire::AlreadyRunning
        } else {
            // Auto-reset show-request event owned by the primary instance.
            let wide_event = wide(&event_name(name));
            // SAFETY: valid NUL-terminated UTF-16 name; manual_reset = false.
            let event = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, wide_event.as_ptr()) };
            Acquire::Primary(InstanceGuard { handle, event })
        }
    }

    /// Signals the primary instance's show event (if it exists).
    pub fn request_show_named(name: &str) -> bool {
        let wide_event = wide(&event_name(name));
        // SAFETY: valid NUL-terminated UTF-16 name.
        let event = unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, wide_event.as_ptr()) };
        if event.is_null() {
            return false;
        }
        // SAFETY: event was opened with EVENT_MODIFY_STATE.
        let signalled = unsafe { SetEvent(event) != 0 };
        // SAFETY: handle is ours and closed once.
        unsafe {
            close_handle(event);
        }
        signalled
    }

    /// Tells the user there is already an instance but no window was found.
    pub fn show_already_running_message(pt: bool) {
        let text = wide(super::already_running_message(pt));
        let caption = wide(WINDOW_TITLE);
        // SAFETY: valid NUL-terminated strings; blocking OK dialog owned by no
        // window. Only reached on a real second launch, never in tests.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
            );
        }
    }

    #[derive(Default)]
    struct Candidate {
        hwnd: *mut c_void,
        pid: u32,
    }

    struct EnumState {
        own_pid: u32,
        found: Candidate,
    }

    /// Basename of the executable image of `process_id` (lowercased by the
    /// comparison helper, not here).
    fn process_basename(process_id: u32) -> Option<String> {
        // SAFETY: OpenProcess with query-limited-information access.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: valid output buffer and length; flags must be 0.
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) };
        // SAFETY: handle is ours and closed once.
        unsafe {
            close_handle(process);
        }
        if ok == 0 || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        path.rsplit(['\\', '/']).next().map(|s| s.to_string())
    }

    /// True when `hwnd` is a top-level VoiceChanger window of another
    /// `voicechanger.exe` process (not this one).
    fn is_voicechanger_window(hwnd: *mut c_void, own_pid: u32) -> Option<u32> {
        let mut title = [0u16; 256];
        // SAFETY: valid output buffer.
        let title_len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if title_len <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&title[..title_len as usize]);
        if title != WINDOW_TITLE {
            return None;
        }
        let mut pid = 0u32;
        // SAFETY: valid out pointer; return value (thread id) not needed.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 || pid == own_pid {
            return None;
        }
        let exe = process_basename(pid)?;
        super::window_matches_voicechanger(&title, &exe, own_pid, pid).then_some(pid)
    }

    unsafe extern "system" fn enum_proc(hwnd: *mut c_void, lparam: *mut c_void) -> i32 {
        // SAFETY: lparam is the &mut EnumState passed to EnumWindows below.
        let state = unsafe { &mut *(lparam as *mut EnumState) };
        if let Some(pid) = is_voicechanger_window(hwnd, state.own_pid) {
            state.found = Candidate { hwnd, pid };
            return 0; // stop enumeration at the first match
        }
        1
    }

    /// Finds the existing VoiceChanger window (another `voicechanger.exe`
    /// process, title `VoiceChanger`, even when hidden in the tray), asks it
    /// to show itself and brings it to the foreground. Returns `false` when
    /// no such window exists (the caller then tells the user).
    /// Not called by tests (headless rule).
    pub fn bring_existing_window_forward() -> bool {
        // SAFETY: reads our own process id.
        let own_pid = unsafe { GetCurrentProcessId() };
        let mut state = EnumState {
            own_pid,
            found: Candidate::default(),
        };
        // SAFETY: callback and opaque state pointer are valid for the call.
        unsafe {
            EnumWindows(
                Some(enum_proc),
                (&mut state as *mut EnumState).cast::<c_void>(),
            );
        }
        let Candidate { hwnd, pid } = state.found;
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: valid hwnd/pid found by EnumWindows.
        unsafe {
            AllowSetForegroundWindow(pid);
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
        // Ask the primary instance to run its own show_window path so its
        // egui state agrees that the (possibly tray-hidden) window is shown.
        // An older instance without this event still got the native calls.
        let _ = request_show_named(MUTEX_NAME);
        true
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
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

    pub fn show_already_running_message(_pt: bool) {}

    pub(super) fn wait_event(_event: *mut core::ffi::c_void) -> bool {
        false
    }
}

/// Tries to become the primary instance. Sets the show-request event handle
/// used by [`take_show_request`].
pub fn acquire() -> Acquire {
    match imp::acquire() {
        Acquire::Primary(guard) => {
            #[cfg(windows)]
            PRIMARY_EVENT.store(guard.event as isize, Ordering::Relaxed);
            Acquire::Primary(guard)
        }
        other => other,
    }
}

#[cfg(windows)]
pub use imp::bring_existing_window_forward;

/// Tells the user (localized OK dialog) that another instance exists but no
/// window could be found to bring forward. Only called on a real second
/// launch, never in tests.
pub fn show_already_running_message(pt: bool) {
    imp::show_already_running_message(pt);
}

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

    #[test]
    fn only_another_voicechanger_window_with_the_exact_title_matches() {
        assert!(window_matches_voicechanger(
            "VoiceChanger",
            "voicechanger.exe",
            100,
            200
        ));
        // Case-insensitive image name from Windows.
        assert!(window_matches_voicechanger(
            "VoiceChanger",
            "VoiceChanger.EXE",
            100,
            200
        ));
        // Explorer folder or another program with the same title is rejected.
        assert!(!window_matches_voicechanger(
            "VoiceChanger",
            "explorer.exe",
            100,
            200
        ));
        assert!(!window_matches_voicechanger(
            "VoiceChanger",
            "notepad.exe",
            100,
            200
        ));
        // Our own window is never a target.
        assert!(!window_matches_voicechanger(
            "VoiceChanger",
            "voicechanger.exe",
            100,
            100
        ));
        // Another title in a voicechanger.exe process (tray helper etc.).
        assert!(!window_matches_voicechanger(
            "",
            "voicechanger.exe",
            100,
            200
        ));
        assert!(!window_matches_voicechanger(
            "VoiceChanger - other",
            "voicechanger.exe",
            100,
            200
        ));
        assert!(!window_matches_voicechanger(
            "VoiceChanger",
            "voicechanger.exe",
            100,
            0
        ));
    }

    #[test]
    fn already_running_message_is_localized_and_tells_where_to_look() {
        let en = already_running_message(false);
        assert!(en.contains("already running"));
        assert!(en.contains("notification area"));
        let pt = already_running_message(true);
        assert!(pt.contains("já está em execução"));
        assert!(pt.contains("bandeja do sistema"));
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

    #[cfg(windows)]
    #[test]
    fn show_request_event_is_delivered_once_to_the_primary_instance() {
        let name = format!(
            "Local\\VoiceChanger.Test.Show.{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let Acquire::Primary(guard) = imp::acquire_named(&name) else {
            panic!("first acquisition must be primary");
        };
        assert!(!guard.event.is_null(), "primary must own the show event");
        // Nothing requested yet.
        assert!(!imp::wait_event(guard.event));
        // A second launch signals the primary's show event.
        assert!(imp::request_show_named(&name));
        // Delivered exactly once (auto-reset event).
        assert!(imp::wait_event(guard.event));
        assert!(!imp::wait_event(guard.event));
        // When the primary is gone the request cannot be delivered.
        drop(guard);
        assert!(!imp::request_show_named(&name));
    }
}
