//! Linux with a Wayland desktop: throws away messages of the desktop that nobody else reads.
//!
//! With NVIDIA's driver the desktop sends one for every picture of the window ("done with it"), into
//! the queue that belongs to the program itself. The libraries below HomeTube only read queues of
//! their own. So it filled up for as long as the app was open, by 60 messages a second.

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

/// `wl_display_dispatch_pending`: reads what has arrived in that queue. It never waits.
type Dispatch = unsafe extern "C" fn(*mut c_void) -> c_int;

fn dispatch() -> Option<Dispatch> {
    static KNOWN: OnceLock<Option<Dispatch>> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        // SAFETY: the window came from this library, so its start-up code has run already.
        let lib = unsafe { libloading::Library::new("libwayland-client.so.0") }.ok()?;
        // It stays loaded for the life of the program, and so does the function.
        let lib: &'static libloading::Library = Box::leak(Box::new(lib));
        // SAFETY: the type is the one in wayland-client-core.h.
        unsafe { lib.get(b"wl_display_dispatch_pending\0") }
            .ok()
            .map(|f| *f)
    })
}

/// Call it with each picture, on the thread that draws.
pub fn read_leftovers(window: &impl HasDisplayHandle) {
    let Ok(handle) = window.display_handle() else {
        return;
    };
    if let RawDisplayHandle::Wayland(w) = handle.as_raw() {
        // SAFETY: the window that lent the handle is open, so the connection is too.
        unsafe { read(w.display.as_ptr()) };
    }
}

/// How many messages there were.
///
/// # Safety
/// `display` is an open connection, and no other thread reads this queue.
unsafe fn read(display: *mut c_void) -> c_int {
    let Some(dispatch) = dispatch() else { return 0 };
    // SAFETY: as the caller promises. What belongs to other queues isn't touched.
    unsafe { dispatch(display) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn messages_nobody_reads_do_not_pile_up() {
        // SAFETY: as in `dispatch`.
        let Ok(lib) = (unsafe { libloading::Library::new("libwayland-client.so.0") }) else {
            return eprintln!("no Wayland on this computer, so nothing to test");
        };
        let (mut desktop, app) = UnixStream::pair().unwrap();
        // SAFETY: types as in wayland-client-core.h; the connection is closed only at the end.
        unsafe {
            type Of<T> = unsafe extern "C" fn(*mut c_void) -> T;
            let connect: unsafe extern "C" fn(c_int) -> *mut c_void =
                *lib.get(b"wl_display_connect_to_fd\0").unwrap();
            let ask: unsafe extern "C" fn(*mut c_void, u32, *const c_void, ...) -> *mut c_void =
                *lib.get(b"wl_proxy_marshal_constructor\0").unwrap();
            let kind: *const c_void = *lib.get(b"wl_registry_interface\0").unwrap();
            let prepare: Of<c_int> = *lib.get(b"wl_display_prepare_read\0").unwrap();
            let take: Of<c_int> = *lib.get(b"wl_display_read_events\0").unwrap();
            let forget: Of<()> = *lib.get(b"wl_proxy_destroy\0").unwrap();
            let close: Of<()> = *lib.get(b"wl_display_disconnect\0").unwrap();

            let display = connect(app.into_raw_fd());
            assert!(!display.is_null());
            // "What is there?" is request 1, and the answers go to object 2.
            let list = ask(display, 1, kind, std::ptr::null::<c_void>());
            for n in 0..5u32 {
                let words = [2, 24 << 16, n, 2, u32::from_ne_bytes(*b"x\0\0\0"), 1];
                desktop
                    .write_all(&words.map(u32::to_ne_bytes).concat())
                    .unwrap();
            }
            assert_eq!(prepare(display), 0);
            assert_eq!(take(display), 0);
            assert_eq!(prepare(display), -1, "they wait to be read");
            assert_eq!(read(display), 5);
            assert_eq!(read(display), 0);
            assert_eq!(prepare(display), 0, "none is left");
            forget(list);
            close(display);
        }
    }
}
