use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::thread::{self, ThreadId};

use crate::UwsError;
use libuwebsockets_sys::{uws_rs_v1_defer, uws_rs_v1_loop, uws_rs_v1_release_loop};
use std::sync::Arc;

#[derive(Debug)]
struct Gate(*mut c_void);
// SAFETY: native dispatch and teardown share a mutex. The Arc keeps the
// handle alive for all callers and the native handle permits cross-thread drop.
unsafe impl Send for Gate {}
unsafe impl Sync for Gate {}
impl Drop for Gate {
    fn drop(&mut self) {
        // SAFETY: this is the unique last Arc for the native allocation.
        unsafe { uws_rs_v1_release_loop(self.0) }
    }
}

#[derive(Clone, Debug)]
pub struct EventLoopHandle {
    gate: Arc<Gate>,
    owner_thread: ThreadId,
}

pub type UwsLoop = EventLoopHandle;
impl EventLoopHandle {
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
    pub fn defer(&self, cb: impl FnOnce() + Send + 'static) -> Result<(), UwsError> {
        let boxed_cb = CallbackWrapper { cb: Box::new(cb) };
        let cb_ptr = Box::into_raw(Box::new(boxed_cb));

        // SAFETY: the native queue consumes the box once via run or cancel.
        let accepted = unsafe {
            uws_rs_v1_defer(
                self.gate.0,
                cb_ptr.cast(),
                loop_defer_callback,
                cancel_callback,
            )
        };
        if accepted {
            Ok(())
        } else {
            Err(UwsError::LoopClosed)
        }
    }
}

unsafe extern "C" fn cancel_callback(state: *mut c_void) {
    // SAFETY: only called for a queued callback that never ran.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        drop(unsafe { Box::from_raw(state.cast::<CallbackWrapper>()) })
    }));
}

pub fn get_loop() -> UwsLoop {
    UwsLoop {
        // SAFETY: each call transfers one handle to this Arc.
        gate: Arc::new(Gate(unsafe { uws_rs_v1_loop() })),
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
pub fn loop_defer(uws_loop: UwsLoop, cb: impl FnOnce() + Send + 'static) -> Result<(), UwsError> {
    uws_loop.defer(cb)
}

unsafe extern "C" fn loop_defer_callback(user_data: *mut c_void) {
    if user_data.is_null() {
        tracing::error!("uwebsockets_rs: loop_defer_callback invoked with null user_data");
        return;
    }

    let callback_wrapper = Box::from_raw(user_data as *mut CallbackWrapper);
    let callback = callback_wrapper.cb;
    if catch_unwind(AssertUnwindSafe(callback)).is_err() {
        tracing::error!("uwebsockets_rs: panic in loop_defer callback");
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
    fn owner_exit_releases_queued_and_racing_callbacks() {
        let (tx, rx) = std::sync::mpsc::channel();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let other = barrier.clone();
        let owner = thread::spawn(move || {
            tx.send(get_loop()).unwrap();
            other.wait();
        });
        let handle = rx.recv().unwrap();
        let probe = Arc::new(());
        let queued = probe.clone();
        handle.defer(move || drop(queued)).unwrap();
        barrier.wait();
        for _ in 0..128 {
            let item = probe.clone();
            if handle.defer(move || drop(item)).is_err() {
                break;
            }
        }
        owner.join().unwrap();
        assert_eq!(Arc::strong_count(&probe), 1);
        assert!(matches!(handle.defer(|| {}), Err(UwsError::LoopClosed)));
    }

    #[test]
    fn dispatch_after_owner_exit_fails() {
        let handle = thread::spawn(get_loop).join().unwrap();
        assert!(matches!(
            handle.defer(|| panic!("must never run")),
            Err(UwsError::LoopClosed)
        ));
    }

    #[test]
    fn owner_thread_tracks_creating_thread() {
        let current = thread::current().id();
        let uws_loop = get_loop();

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
