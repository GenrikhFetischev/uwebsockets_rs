use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::thread::{self, ThreadId};

use libuwebsockets_sys::{us_loop_t, uws_get_loop, uws_loop_defer};

#[derive(Clone, Copy, Debug)]
pub struct UwsLoop {
    pub(crate) loop_ptr: *mut us_loop_t,
    owner_thread: ThreadId,
}

impl UwsLoop {
    /// Returns the [`ThreadId`] of the thread on which this event loop was obtained.
    pub fn owner_thread(&self) -> ThreadId {
        self.owner_thread
    }

    /// Returns `true` if the current thread is the owning event-loop thread.
    pub fn is_on_loop_thread(&self) -> bool {
        thread::current().id() == self.owner_thread
    }

    /// Schedules `cb` to run on the uWebSockets event-loop thread.
    ///
    /// Because `cb` may cross threads to execute on the event loop, it must be
    /// [`Send`] + `'static`.
    ///
    /// ```compile_fail
    /// use std::rc::Rc;
    /// use uwebsockets_rs::uws_loop::UwsLoop;
    ///
    /// fn check_not_send(uws_loop: UwsLoop) {
    ///     let non_send = Rc::new(42);
    ///     uws_loop.defer(move || {
    ///         let _ = &non_send;
    ///     });
    /// }
    /// ```
    pub fn defer(&self, cb: impl FnOnce() + Send + 'static) {
        let boxed_cb = CallbackWrapper { cb: Box::new(cb) };
        let cb_ptr = Box::into_raw(Box::new(boxed_cb));

        unsafe {
            uws_loop_defer(
                self.loop_ptr,
                Some(loop_defer_callback),
                cb_ptr as *mut c_void,
            );
        }
    }
}

#[cfg(feature = "native-access")]
impl UwsLoop {
    pub fn get_native(&self) -> *mut us_loop_t {
        self.loop_ptr
    }
}

unsafe impl Send for UwsLoop {}

unsafe impl Sync for UwsLoop {}

pub fn get_loop() -> UwsLoop {
    let loop_ptr = unsafe { uws_get_loop() };

    UwsLoop {
        loop_ptr,
        owner_thread: thread::current().id(),
    }
}

/// Schedules `cb` to run on the uWebSockets event-loop thread.
///
/// ```compile_fail
/// use std::rc::Rc;
/// use uwebsockets_rs::uws_loop::{loop_defer, UwsLoop};
///
/// fn check_not_send(uws_loop: UwsLoop) {
///     let non_send = Rc::new(42);
///     loop_defer(uws_loop, move || {
///         let _ = &non_send;
///     });
/// }
/// ```
pub fn loop_defer(uws_loop: UwsLoop, cb: impl FnOnce() + Send + 'static) {
    uws_loop.defer(cb);
}

unsafe extern "C" fn loop_defer_callback(user_data: *mut c_void) {
    if user_data.is_null() {
        log::error!("uwebsockets_rs: loop_defer_callback invoked with null user_data");
        return;
    }

    let callback_wrapper = Box::from_raw(user_data as *mut CallbackWrapper);
    let callback = callback_wrapper.cb;
    if let Err(payload) = catch_unwind(AssertUnwindSafe(callback)) {
        if let Some(msg) = payload.downcast_ref::<&str>() {
            log::error!("uwebsockets_rs: panic in loop_defer callback: {msg}");
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            log::error!("uwebsockets_rs: panic in loop_defer callback: {msg}");
        } else {
            log::error!("uwebsockets_rs: panic in loop_defer callback (non-string payload)");
        }
    }
}

struct CallbackWrapper {
    cb: Box<dyn FnOnce() + Send>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[test]
    fn loop_defer_callback_executes_closure() {
        let ran = Arc::new(AtomicBool::new(false));
        let ran_clone = Arc::clone(&ran);
        let wrapper = CallbackWrapper {
            cb: Box::new(move || {
                ran_clone.store(true, Ordering::SeqCst);
            }),
        };
        let cb_ptr = Box::into_raw(Box::new(wrapper));

        unsafe {
            loop_defer_callback(cb_ptr as *mut c_void);
        }

        assert!(ran.load(Ordering::SeqCst));
    }

    #[test]
    fn loop_defer_callback_catches_panic() {
        let wrapper = CallbackWrapper {
            cb: Box::new(|| {
                panic!("boom in deferred callback");
            }),
        };
        let cb_ptr = Box::into_raw(Box::new(wrapper));

        unsafe {
            loop_defer_callback(cb_ptr as *mut c_void);
        }
    }

    #[test]
    fn loop_defer_callback_handles_null() {
        unsafe {
            loop_defer_callback(null_mut());
        }
    }

    #[test]
    fn owner_thread_tracks_creating_thread() {
        let current = thread::current().id();
        let uws_loop = UwsLoop {
            loop_ptr: null_mut(),
            owner_thread: current,
        };

        assert_eq!(uws_loop.owner_thread(), current);
        assert!(uws_loop.is_on_loop_thread());

        let is_on_loop_from_other = thread::spawn(move || uws_loop.is_on_loop_thread())
            .join()
            .expect("worker thread should not panic");
        assert!(!is_on_loop_from_other);
    }

    #[test]
    fn uws_loop_is_send_sync_clone() {
        fn assert_send_sync_clone<T: Send + Sync + Clone>() {}
        assert_send_sync_clone::<UwsLoop>();
    }
}
