use libuwebsockets_sys::{us_listen_socket_close, us_listen_socket_t};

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
#[derive(Clone, Copy, Debug)]
pub struct ListenSocket {
    pub(crate) listen_socket_ptr: *mut us_listen_socket_t,
}

#[cfg(feature = "native-access")]
impl ListenSocket {
    pub fn get_native(&self) -> *mut us_listen_socket_t {
        self.listen_socket_ptr
    }
}

pub fn listen_socket_close<const SSL: bool>(listen_socket: ListenSocket) {
    unsafe {
        us_listen_socket_close(SSL.into(), listen_socket.listen_socket_ptr);
    }
}
