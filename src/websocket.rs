use std::ffi::{c_char, c_int, c_void};
use std::fmt::Debug;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

pub(crate) struct SocketState<T> {
    pub(crate) closed: Cell<bool>,
    data: RefCell<Option<T>>,
}
impl<T> SocketState<T> {
    pub(crate) fn register(data: Option<T>) -> *mut c_void {
        Rc::into_raw(Rc::new(Self {
            closed: Cell::new(false),
            data: RefCell::new(data),
        })) as *mut c_void
    }
}
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null;

use libuwebsockets_sys::{
    uws_websocket_t, uws_ws_close, uws_ws_cork, uws_ws_end, uws_ws_get_buffered_amount,
    uws_ws_get_remote_address, uws_ws_get_remote_address_as_text, uws_ws_get_user_data,
    uws_ws_is_subscribed, uws_ws_iterate_topics, uws_ws_publish, uws_ws_publish_with_options,
    uws_ws_send, uws_ws_send_first_fragment, uws_ws_send_first_fragment_with_opcode,
    uws_ws_send_fragment, uws_ws_send_last_fragment, uws_ws_send_with_options, uws_ws_subscribe,
    uws_ws_unsubscribe,
};

use crate::utils::{read_bytes_from_with_ssl, read_str_from_ptr, read_str_from_with_ssl};
use crate::UwsError;

pub type WebSocket<T = ()> = WebSocketStruct<false, T>;
pub type WebSocketSSL<T = ()> = WebSocketStruct<true, T>;

/// Thread-affine handle to a WebSocket connection.
///
/// `WebSocketStruct` is `!Send`, `!Sync`, and `!Clone` and must only be
/// accessed on the owning event-loop thread.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::websocket::WebSocketStruct<false>>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::websocket::WebSocketStruct<false>>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_clone<T: Clone>() {}
/// assert_clone::<uwebsockets_rs::websocket::WebSocketStruct<false>>();
/// ```
pub struct WebSocketStruct<const SSL: bool, T: 'static = ()> {
    native: *mut uws_websocket_t,
    state: Weak<SocketState<T>>,
}

impl<const SSL: bool, T: 'static> WebSocketStruct<SSL, T> {
    pub(crate) fn new(native: *mut uws_websocket_t) -> Self {
        let state = if native.is_null() {
            Weak::new()
        } else {
            // SAFETY: all routes install a typed registration during upgrade.
            // Borrow its raw strong count without consuming it until close.
            let ptr = unsafe { uws_ws_get_user_data(SSL as c_int, native) };
            if ptr.is_null() {
                Weak::new()
            } else {
                let owner = std::mem::ManuallyDrop::new(unsafe {
                    Rc::from_raw(ptr.cast::<SocketState<T>>())
                });
                Rc::downgrade(&owner)
            }
        };
        Self { native, state }
    }

    /// Retain an independently owned, loop-local handle from a callback borrow.
    /// All handles share close invalidation and user-data borrow checks.
    pub fn handle(&self) -> Result<Self, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        Ok(Self {
            native: self.native,
            state: self.state.clone(),
        })
    }

    fn live(&self) -> bool {
        self.state.upgrade().is_some_and(|s| !s.closed.get())
    }

    pub fn close(&self) {
        if !self.live() {
            return;
        }
        unsafe {
            uws_ws_close(SSL as c_int, self.native);
        }
    }

    pub fn send_first_fragment_with_opcode(
        &self,
        message: &[u8],
        compress: bool,
        opcode: Opcode,
    ) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send_first_fragment_with_opcode(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                opcode.into(),
                compress,
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn send_first_fragment(
        &self,
        message: &[u8],
        compress: bool,
    ) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send_first_fragment(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                compress,
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn send_fragment(&self, message: &[u8], compress: bool) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send_fragment(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                compress,
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn send_last_fragment(
        &self,
        message: &[u8],
        compress: bool,
    ) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send_last_fragment(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                compress,
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn send(&self, message: &[u8], opcode: Opcode) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                opcode.into(),
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn send_with_options(
        &self,
        message: &[u8],
        opcode: Opcode,
        compress: bool,
        fin: bool,
    ) -> Result<SendStatus, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        let message_ptr = message.as_ptr() as *const c_char;
        let message_len = message.len();
        let send_status = unsafe {
            uws_ws_send_with_options(
                SSL as c_int,
                self.native,
                message_ptr,
                message_len,
                opcode.into(),
                compress,
                fin,
            )
        };
        SendStatus::try_from(send_status)
    }

    pub fn end(&self, code: i32, message: Option<&str>) {
        if !self.live() {
            return;
        }
        let (message_ptr, message_len) = if let Some(message) = message {
            let message_ptr = message.as_ptr() as *const c_char;
            let message_len = message.len();
            (message_ptr, message_len)
        } else {
            (null(), 0)
        };

        unsafe { uws_ws_end(SSL as c_int, self.native, code, message_ptr, message_len) }
    }

    /// Corks writes performed inside `handler` into a single TCP packet when possible.
    ///
    /// `uws_ws_cork` invokes `handler` synchronously before returning, so no
    /// heap allocation or `'static` bound is required.
    pub fn cork<F>(&mut self, handler: F)
    where
        F: FnOnce(&mut Self),
    {
        if !self.live() {
            return;
        }
        let mut ctx = CorkContext {
            ws: self,
            f: Some(handler),
        };
        let native = ctx.ws.native;
        unsafe {
            uws_ws_cork(
                SSL as c_int,
                native,
                Some(on_cork_trampoline::<SSL, T, F>),
                (&mut ctx as *mut CorkContext<'_, SSL, T, F>).cast::<c_void>(),
            );
        }
    }

    pub fn subscribe(&self, topic: &str) -> bool {
        if !self.live() {
            return false;
        }
        let topic_ptr = topic.as_ptr() as *const c_char;
        let topic_len = topic.len();
        unsafe { uws_ws_subscribe(SSL as c_int, self.native, topic_ptr, topic_len) }
    }

    pub fn unsubscribe(&self, topic: &str) -> bool {
        if !self.live() {
            return false;
        }
        let topic_ptr = topic.as_ptr() as *const c_char;
        let topic_len = topic.len();
        unsafe { uws_ws_unsubscribe(SSL as c_int, self.native, topic_ptr, topic_len) }
    }

    pub fn is_subscribed(&self, topic: &str) -> bool {
        if !self.live() {
            return false;
        }
        let topic_ptr = topic.as_ptr() as *const c_char;
        let topic_len = topic.len();
        unsafe { uws_ws_is_subscribed(SSL as c_int, self.native, topic_ptr, topic_len) }
    }

    pub fn iterate_topics(&self) -> Vec<Result<String, UwsError>> {
        if !self.live() {
            return Vec::new();
        }
        let mut buf: Vec<Result<String, UwsError>> = Vec::new();
        let buf_ptr: *mut Vec<Result<String, UwsError>> = &mut buf;
        unsafe {
            uws_ws_iterate_topics(
                SSL as c_int,
                self.native,
                Some(topic_iterator),
                buf_ptr as *mut c_void,
            );
        }

        buf
    }

    pub fn publish(&self, topic: &str, message: &[u8]) -> bool {
        if !self.live() {
            return false;
        }
        unsafe {
            let topic_ptr = topic.as_ptr() as *const c_char;
            let topic_len = topic.len();
            let message_ptr = message.as_ptr() as *const c_char;
            let message_len = message.len();
            uws_ws_publish(
                SSL as c_int,
                self.native,
                topic_ptr,
                topic_len,
                message_ptr,
                message_len,
            )
        }
    }

    pub fn publish_with_options(
        &self,
        topic: &str,
        message: &[u8],
        opcode: Opcode,
        compress: bool,
    ) -> bool {
        if !self.live() {
            return false;
        }
        unsafe {
            let topic_ptr = topic.as_ptr() as *const c_char;
            let topic_len = topic.len();
            let message_ptr = message.as_ptr() as *const c_char;
            let message_len = message.len();
            uws_ws_publish_with_options(
                SSL as c_int,
                self.native,
                topic_ptr,
                topic_len,
                message_ptr,
                message_len,
                opcode.into(),
                compress,
            )
        }
    }

    pub fn get_buffered_amount(&self) -> u32 {
        if !self.live() {
            return 0;
        }
        unsafe { uws_ws_get_buffered_amount(SSL as c_int, self.native) }
    }

    pub fn get_remote_address(&self) -> Vec<u8> {
        if !self.live() {
            return Vec::new();
        }
        unsafe {
            read_bytes_from_with_ssl::<SSL, _, uws_websocket_t>(
                self,
                self.native,
                uws_ws_get_remote_address,
            )
            .to_vec()
        }
    }

    pub fn get_remote_address_as_text(&self) -> Result<String, UwsError> {
        if !self.live() {
            return Err(UwsError::Closed);
        }
        unsafe {
            read_str_from_with_ssl::<SSL, _, uws_websocket_t>(
                self,
                self.native,
                uws_ws_get_remote_address_as_text,
            )
            .map(str::to_owned)
        }
    }

    /// A temporary strong reference keeps data alive across reentrant close.
    pub fn with_user_data<R>(&self, f: impl FnOnce(&T) -> R) -> Result<Option<R>, UwsError> {
        let state = self.state.upgrade().ok_or(UwsError::Closed)?;
        let data = state
            .data
            .try_borrow()
            .map_err(|_| UwsError::BorrowConflict)?;
        Ok(data.as_ref().map(f))
    }

    pub fn with_user_data_mut<R>(
        &self,
        f: impl FnOnce(&mut T) -> R,
    ) -> Result<Option<R>, UwsError> {
        let state = self.state.upgrade().ok_or(UwsError::Closed)?;
        let mut data = state
            .data
            .try_borrow_mut()
            .map_err(|_| UwsError::BorrowConflict)?;
        Ok(data.as_mut().map(f))
    }
}

#[cfg(feature = "native-access")]
impl<const SSL: bool, T: 'static> WebSocketStruct<SSL, T> {
    pub fn get_native_ws(&self) -> *mut uws_websocket_t {
        self.native
    }
}

#[derive(Debug, Eq, PartialEq, Clone, Copy)]
pub enum SendStatus {
    Backpressure,
    Success,
    Dropped,
}

impl TryFrom<u32> for SendStatus {
    type Error = UwsError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(SendStatus::Backpressure),
            1 => Ok(SendStatus::Success),
            2 => Ok(SendStatus::Dropped),
            other => Err(UwsError::UnknownSendStatus(other)),
        }
    }
}

#[derive(Debug, Eq, PartialEq, Clone, Copy)]
pub enum Opcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl From<Opcode> for u32 {
    fn from(value: Opcode) -> Self {
        match value {
            Opcode::Continuation => 0,
            Opcode::Text => 1,
            Opcode::Binary => 2,
            Opcode::Close => 8,
            Opcode::Ping => 9,
            Opcode::Pong => 10,
        }
    }
}

impl TryFrom<u32> for Opcode {
    type Error = UwsError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Opcode::Continuation),
            1 => Ok(Opcode::Text),
            2 => Ok(Opcode::Binary),
            8 => Ok(Opcode::Close),
            9 => Ok(Opcode::Ping),
            10 => Ok(Opcode::Pong),
            other => Err(UwsError::UnknownOpcode(other)),
        }
    }
}

struct CorkContext<'a, const SSL: bool, T: 'static, F> {
    ws: &'a mut WebSocketStruct<SSL, T>,
    f: Option<F>,
}

unsafe extern "C" fn on_cork_trampoline<const SSL: bool, T: 'static, F>(user_data: *mut c_void)
where
    F: FnOnce(&mut WebSocketStruct<SSL, T>),
{
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let ctx = &mut *(user_data as *mut CorkContext<'_, SSL, T, F>);
        if let Some(f) = ctx.f.take() {
            f(ctx.ws);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket cork callback");
    }
}

unsafe extern "C" fn topic_iterator(topic: *const c_char, length: usize, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let topic = read_str_from_ptr(topic, length);
        let buf = &mut *(user_data as *mut Vec<Result<String, UwsError>>);
        buf.push(topic.map(str::to_owned));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn send_status_try_from_valid_and_invalid() {
        assert_eq!(SendStatus::try_from(0).unwrap(), SendStatus::Backpressure);
        assert_eq!(SendStatus::try_from(1).unwrap(), SendStatus::Success);
        assert_eq!(SendStatus::try_from(2).unwrap(), SendStatus::Dropped);

        assert!(matches!(
            SendStatus::try_from(3),
            Err(UwsError::UnknownSendStatus(3))
        ));
        assert!(matches!(
            SendStatus::try_from(u32::MAX),
            Err(UwsError::UnknownSendStatus(u32::MAX))
        ));
    }

    #[test]
    fn opcode_try_from_valid_and_invalid() {
        assert_eq!(Opcode::try_from(0).unwrap(), Opcode::Continuation);
        assert_eq!(Opcode::try_from(1).unwrap(), Opcode::Text);
        assert_eq!(Opcode::try_from(2).unwrap(), Opcode::Binary);
        assert_eq!(Opcode::try_from(8).unwrap(), Opcode::Close);
        assert_eq!(Opcode::try_from(9).unwrap(), Opcode::Ping);
        assert_eq!(Opcode::try_from(10).unwrap(), Opcode::Pong);

        assert!(matches!(
            Opcode::try_from(3),
            Err(UwsError::UnknownOpcode(3))
        ));
        assert!(matches!(
            Opcode::try_from(99),
            Err(UwsError::UnknownOpcode(99))
        ));
    }

    #[test]
    fn cork_trampoline_invokes_non_static_closure_and_catches_panics() {
        fn invoke_cork<const SSL: bool, T: 'static, F: FnOnce(&mut WebSocketStruct<SSL, T>)>(
            ws: &mut WebSocketStruct<SSL, T>,
            f: F,
        ) {
            let mut ctx = CorkContext { ws, f: Some(f) };
            unsafe {
                on_cork_trampoline::<SSL, T, F>(
                    (&mut ctx as *mut CorkContext<'_, SSL, T, F>).cast::<c_void>(),
                );
            }
        }

        let mut ws = WebSocketStruct::<false, String>::new(null_mut());
        let mut local_counter = 0usize;

        invoke_cork(&mut ws, |socket| {
            assert!(socket.native.is_null());
            assert!(socket.with_user_data(|_| ()).is_err());
            local_counter += 7;
        });
        assert_eq!(local_counter, 7);

        // Panicking cork closure must be caught without unwinding.
        invoke_cork(&mut ws, |_socket| {
            panic!("boom inside ws cork");
        });
    }
}
