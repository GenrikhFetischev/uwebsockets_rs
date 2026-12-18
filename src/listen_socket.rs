use std::ffi::c_int;

use libuwebsockets_sys::{
    us_listen_socket_close, us_listen_socket_t, us_socket_local_port, us_socket_t,
};

/// Thread-affine handle to a uWebSockets listen socket.
///
/// `ListenSocket` is `!Send` and `!Sync` and must only be used on the owning
/// event-loop thread.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::listen_socket::ListenSocket>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::listen_socket::ListenSocket>();
/// ```
#[derive(Debug)]
pub struct ListenSocket {
    pub(crate) live: std::rc::Rc<std::cell::Cell<bool>>,
    pub(crate) ssl: bool,
    pub(crate) listen_socket_ptr: *mut us_listen_socket_t,
}

impl ListenSocket {
    /// Returns the local port this listen socket is bound to, or `None` if the
    /// handle is null or the underlying port query fails.
    pub fn local_port(&self) -> Option<u16> {
        if !self.live.get() || self.listen_socket_ptr.is_null() {
            return None;
        }
        // `us_listen_socket_t` starts with `struct us_socket_t s` as its first member.
        let port = unsafe {
            us_socket_local_port(
                self.ssl as c_int,
                self.listen_socket_ptr as *mut us_socket_t,
            )
        };
        if port > 0 {
            u16::try_from(port).ok()
        } else {
            None
        }
    }

    /// Closes this listen socket on the owning event-loop thread.
    pub fn close(self) {
        if !self.live.get() || self.listen_socket_ptr.is_null() {
            return;
        }
        unsafe {
            us_listen_socket_close(self.ssl as c_int, self.listen_socket_ptr);
        }
    }
}

#[cfg(feature = "native-access")]
impl ListenSocket {
    pub fn get_native(&self) -> *mut us_listen_socket_t {
        self.listen_socket_ptr
    }
}
