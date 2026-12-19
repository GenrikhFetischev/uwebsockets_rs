use std::ffi::{c_char, c_int, c_void};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;

use libuwebsockets_sys::{
    uws_compress_options_t, uws_compress_options_t_DEDICATED_COMPRESSOR,
    uws_compress_options_t_DEDICATED_COMPRESSOR_128KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_16KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_256KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_32KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_3KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_4KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_64KB,
    uws_compress_options_t_DEDICATED_COMPRESSOR_8KB, uws_compress_options_t_DEDICATED_DECOMPRESSOR,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_16KB,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_1KB,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_2KB,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_32KB,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_4KB,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_512B,
    uws_compress_options_t_DEDICATED_DECOMPRESSOR_8KB, uws_compress_options_t_DISABLED,
    uws_compress_options_t_SHARED_COMPRESSOR, uws_compress_options_t_SHARED_DECOMPRESSOR,
    uws_opcode_t, uws_req_t, uws_res_t, uws_socket_behavior_t, uws_socket_context_t,
    uws_websocket_t, uws_ws_get_user_data,
};

use crate::utils::{read_buf_from_ptr, read_str_from_ptr};
use crate::websocket::{Opcode, WebSocketStruct};
use crate::{http_request::HttpRequest, http_response::HttpResponseStruct};

pub enum CompressOptions {
    /* Disabled, shared, shared are "special" values */
    Disabled,
    SharedCompressor,
    SharedDecompressor,
    /* Highest 4 Bits Describe Decompressor */
    DedicatedDecompressor32kb,
    DedicatedDecompressor16kb,
    DedicatedDecompressor8kb,
    DedicatedDecompressor4kb,
    DedicatedDecompressor2kb,
    DedicatedDecompressor1kb,
    DedicatedDecompressor512b,
    /* Same As 32kb */
    DedicatedDecompressor,

    /* Lowest 8 Bit Describe Compressor */
    DedicatedCompressor3kb,
    DedicatedCompressor4kb,
    DedicatedCompressor8kb,
    DedicatedCompressor16kb,
    DedicatedCompressor32kb,
    DedicatedCompressor64kb,
    DedicatedCompressor128kb,
    DedicatedCompressor256kb,
    /* Same As 256kb */
    DedicatedCompressor,
}

impl From<CompressOptions> for uws_compress_options_t {
    fn from(value: CompressOptions) -> Self {
        match value {
            CompressOptions::Disabled => uws_compress_options_t_DISABLED,
            CompressOptions::SharedCompressor => uws_compress_options_t_SHARED_COMPRESSOR,
            CompressOptions::SharedDecompressor => uws_compress_options_t_SHARED_DECOMPRESSOR,

            CompressOptions::DedicatedDecompressor32kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_32KB
            }
            CompressOptions::DedicatedDecompressor16kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_16KB
            }
            CompressOptions::DedicatedDecompressor8kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_8KB
            }
            CompressOptions::DedicatedDecompressor4kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_4KB
            }
            CompressOptions::DedicatedDecompressor2kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_2KB
            }
            CompressOptions::DedicatedDecompressor1kb => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_1KB
            }
            CompressOptions::DedicatedDecompressor512b => {
                uws_compress_options_t_DEDICATED_DECOMPRESSOR_512B
            }
            CompressOptions::DedicatedDecompressor => uws_compress_options_t_DEDICATED_DECOMPRESSOR,

            CompressOptions::DedicatedCompressor3kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_3KB
            }
            CompressOptions::DedicatedCompressor4kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_4KB
            }
            CompressOptions::DedicatedCompressor8kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_8KB
            }
            CompressOptions::DedicatedCompressor16kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_16KB
            }
            CompressOptions::DedicatedCompressor32kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_32KB
            }
            CompressOptions::DedicatedCompressor64kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_64KB
            }
            CompressOptions::DedicatedCompressor128kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_128KB
            }
            CompressOptions::DedicatedCompressor256kb => {
                uws_compress_options_t_DEDICATED_COMPRESSOR_256KB
            }
            CompressOptions::DedicatedCompressor => uws_compress_options_t_DEDICATED_COMPRESSOR,
        }
    }
}

pub struct WebSocketBehavior<const SSL: bool, T: 'static = ()> {
    /* Disabled compression by default - probably a bad default */
    pub compression: u32, //  = DISABLED;
    // /* Maximum message size we can receive */
    pub max_payload_length: u32,
    // /* 2 minutes timeout is good */
    pub idle_timeout: u16,
    // /* 64kb backpressure is probably good */
    pub max_backpressure: u32,
    pub close_on_backpressure_limit: bool,
    // /* This one depends on kernel timeouts and is a bad default */
    pub reset_idle_timeout_on_send: bool,
    // /* A good default, esp. for newcomers */
    pub send_pings_automatically: bool,
    // /* Maximum socket lifetime in minutes before forced closure (defaults to disabled) */
    pub max_lifetime: u16,
    pub upgrade: Option<WsUpgradeHandler<SSL, T>>,
    pub open: Option<WsOpenHandler<SSL, T>>,
    pub message: Option<WsMessageHandler<SSL, T>>,
    pub ping: Option<WsPingPongHandler<SSL, T>>,
    pub pong: Option<WsPingPongHandler<SSL, T>>,
    pub close: Option<WsCloseHandler<SSL, T>>,
    pub drain: Option<WsDrainHandler<SSL, T>>,
    pub subscription: Option<WsSubscriptionHandler<SSL, T>>,
}

pub type WsUpgradeHandler<const SSL: bool, T = ()> =
    Box<dyn Fn(HttpResponseStruct<SSL>, HttpRequest, UpgradeContext<SSL, T>)>;
pub type WsOpenHandler<const SSL: bool, T = ()> = Box<dyn Fn(&mut WebSocketStruct<SSL, T>)>;
pub type WsMessageHandler<const SSL: bool, T = ()> =
    Box<dyn Fn(&mut WebSocketStruct<SSL, T>, &[u8], Opcode)>;
pub type WsPingPongHandler<const SSL: bool, T = ()> =
    Box<dyn Fn(&mut WebSocketStruct<SSL, T>, Option<&[u8]>)>;
pub type WsCloseHandler<const SSL: bool, T = ()> =
    Box<dyn Fn(&mut WebSocketStruct<SSL, T>, i32, Option<&str>)>;
pub type WsSubscriptionHandler<const SSL: bool, T = ()> =
    Box<dyn Fn(&mut WebSocketStruct<SSL, T>, &str, i32, i32)>;
pub type WsDrainHandler<const SSL: bool, T = ()> = Box<dyn Fn(&mut WebSocketStruct<SSL, T>)>;

pub struct UserCallbacks<const SSL: bool, T: 'static = ()> {
    pub upgrade: Option<WsUpgradeHandler<SSL, T>>,
    pub open: Option<WsOpenHandler<SSL, T>>,
    pub message: Option<WsMessageHandler<SSL, T>>,
    pub ping: Option<WsPingPongHandler<SSL, T>>,
    pub pong: Option<WsPingPongHandler<SSL, T>>,
    pub close: Option<WsCloseHandler<SSL, T>>,
    pub drain: Option<WsDrainHandler<SSL, T>>,
    pub subscription: Option<WsSubscriptionHandler<SSL, T>>,
}

impl<const SSL: bool, T: 'static> From<WebSocketBehavior<SSL, T>>
    for (uws_socket_behavior_t, UserCallbacks<SSL, T>)
{
    fn from(mut value: WebSocketBehavior<SSL, T>) -> Self {
        let user_callbacks = UserCallbacks {
            upgrade: value.upgrade.take(),
            open: value.open.take(),
            message: value.message.take(),
            ping: value.ping.take(),
            pong: value.pong.take(),
            close: value.close.take(),
            drain: value.drain.take(),
            subscription: value.subscription.take(),
        };

        let upgrade = Some(upgrade_handler::<SSL, T> as _);
        let open = user_callbacks
            .open
            .as_ref()
            .map(|_| open_handler::<SSL, T> as _);
        let message = user_callbacks
            .message
            .as_ref()
            .map(|_| message_handler::<SSL, T> as _);
        let drain = user_callbacks
            .drain
            .as_ref()
            .map(|_| drain_handler::<SSL, T> as _);
        let ping = user_callbacks
            .ping
            .as_ref()
            .map(|_| ping_handler::<SSL, T> as _);
        let pong = user_callbacks
            .pong
            .as_ref()
            .map(|_| pong_handler::<SSL, T> as _);
        // Always register close_handler so owned per-socket registration user data is
        // reclaimed deterministically even when no user close callback is set.
        let close = Some(close_handler::<SSL, T> as _);
        let subscription = user_callbacks
            .subscription
            .as_ref()
            .map(|_| subscription_handler::<SSL, T> as _);

        let native = uws_socket_behavior_t {
            compression: value.compression,
            maxPayloadLength: value.max_payload_length,
            idleTimeout: value.idle_timeout,
            maxBackpressure: value.max_backpressure,
            closeOnBackpressureLimit: value.close_on_backpressure_limit,
            resetIdleTimeoutOnSend: value.reset_idle_timeout_on_send,
            sendPingsAutomatically: value.send_pings_automatically,
            maxLifetime: value.max_lifetime,
            upgrade,
            open,
            message,
            drain,
            ping,
            pong,
            close,
            subscription,
        };
        (native, user_callbacks)
    }
}

/// Thread-affine handle to a WebSocket upgrade socket context.
///
/// `UpgradeContext` is `!Send` and `!Sync` and must only be used on the
/// owning event-loop thread during an upgrade callback.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::websocket_behavior::UpgradeContext>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::websocket_behavior::UpgradeContext>();
/// ```
/// A route cannot accept a different allocation type during upgrade.
/// ```compile_fail
/// use uwebsockets_rs::{http_response::HttpResponse, websocket_behavior::UpgradeContext};
/// fn wrong(res: HttpResponse, ctx: UpgradeContext<false, String>) {
///     res.upgrade("key", None, None, ctx, Some(1u8));
/// }
/// ```
pub struct UpgradeContext<const SSL: bool = false, T: 'static = ()> {
    route: std::marker::PhantomData<*mut T>,
    pub(crate) response: std::rc::Weak<std::cell::RefCell<crate::http_response::ResponseCallbacks>>,
    pub(crate) context: *mut uws_socket_context_t,
}

#[cfg(feature = "native-access")]
impl<const SSL: bool, T> UpgradeContext<SSL, T> {
    pub fn get_context_ptr(&self) -> *mut uws_socket_context_t {
        self.context
    }
}

unsafe extern "C" fn upgrade_handler<const SSL: bool, T: 'static>(
    response: *mut uws_res_t,
    request: *mut uws_req_t,
    context: *mut uws_socket_context_t,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        let request = HttpRequest::new(request);
        let response = HttpResponseStruct::<SSL>::new(response);
        let context = UpgradeContext {
            context,
            route: std::marker::PhantomData,
            response: std::rc::Rc::downgrade(&response.callbacks),
        };
        if let Some(upgrade) = user_callbacks.upgrade.as_ref() {
            response.dispatch(request, |res, req| upgrade(res, req, context));
        } else {
            let _ = HttpResponseStruct::default_upgrade(response, request, context);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket upgrade handler");
    }
}

unsafe extern "C" fn open_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        if let Some(user_handler) = user_callbacks.open.as_ref() {
            user_handler(&mut ws);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket open handler");
    }
}

unsafe extern "C" fn message_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    message: *const c_char,
    length: usize,
    opcode: uws_opcode_t,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let opcode = match Opcode::try_from(opcode) {
            Ok(op) => op,
            Err(err) => {
                tracing::error!("[uwebsockets_rs] {err}");
                return;
            }
        };
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        let message = read_buf_from_ptr(message, length);
        if let Some(user_handler) = user_callbacks.message.as_ref() {
            user_handler(&mut ws, message, opcode);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket message handler");
    }
}

unsafe extern "C" fn ping_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    message: *const c_char,
    length: usize,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        let message = if message.is_null() {
            None
        } else {
            Some(read_buf_from_ptr(message, length))
        };
        if let Some(user_handler) = user_callbacks.ping.as_ref() {
            user_handler(&mut ws, message);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket ping handler");
    }
}

unsafe extern "C" fn pong_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    message: *const c_char,
    length: usize,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        let message = if message.is_null() {
            None
        } else {
            Some(read_buf_from_ptr(message, length))
        };
        if let Some(user_handler) = user_callbacks.pong.as_ref() {
            user_handler(&mut ws, message);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket pong handler");
    }
}

unsafe extern "C" fn drain_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        if let Some(user_handler) = user_callbacks.drain.as_ref() {
            user_handler(&mut ws);
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket drain handler");
    }
}

unsafe fn run_close_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    code: c_int,
    message: *const c_char,
    length: usize,
    callbacks_ptr: *mut c_void,
    socket_user_data_ptr: *mut c_void,
) {
    if !socket_user_data_ptr.is_null() {
        // SAFETY: upgrade registered exactly one Rc for the route's T.
        (*socket_user_data_ptr.cast::<crate::websocket::SocketState<T>>())
            .closed
            .set(true);
    }
    if catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_ptr.is_null() {
            let user_callbacks = &*(callbacks_ptr as *const UserCallbacks<SSL, T>);
            if let Some(user_handler) = user_callbacks.close.as_ref() {
                let mut ws = WebSocketStruct::<SSL, T>::new(ws);
                let message = if message.is_null() {
                    None
                } else {
                    match read_str_from_ptr(message, length) {
                        Ok(msg) => Some(msg),
                        Err(err) => {
                            tracing::warn!(
                                "[uwebsockets_rs] invalid UTF-8 in WebSocket close message: {err}"
                            );
                            None
                        }
                    }
                };
                user_handler(&mut ws, code, message);
            }
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket close handler");
    }

    // Reclaim the owned per-socket registration unconditionally after the user close
    // callback has finished (or panicked), ensuring T is dropped exactly once.
    if !socket_user_data_ptr.is_null()
        && catch_unwind(AssertUnwindSafe(|| {
            drop(std::rc::Rc::from_raw(
                socket_user_data_ptr.cast::<crate::websocket::SocketState<T>>(),
            ));
        }))
        .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught while dropping WebSocket user_data");
    }
}

unsafe extern "C" fn close_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    code: c_int,
    message: *const c_char,
    length: usize,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        let socket_user_data_ptr = if ws.is_null() {
            null_mut()
        } else {
            uws_ws_get_user_data(SSL as c_int, ws)
        };
        run_close_handler::<SSL, T>(ws, code, message, length, user_data, socket_user_data_ptr);
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket close trampoline");
    }
}

unsafe extern "C" fn subscription_handler<const SSL: bool, T: 'static>(
    ws: *mut uws_websocket_t,
    topic_name: *const c_char,
    topic_name_length: usize,
    new_number_of_subscriber: c_int,
    old_number_of_subscriber: c_int,
    user_data: *mut c_void,
) {
    if catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let mut ws = WebSocketStruct::<SSL, T>::new(ws);
        let user_callbacks = &*(user_data as *const UserCallbacks<SSL, T>);
        match read_str_from_ptr(topic_name, topic_name_length) {
            Ok(topic_name) => {
                if let Some(user_handler) = user_callbacks.subscription.as_ref() {
                    user_handler(
                        &mut ws,
                        topic_name,
                        new_number_of_subscriber,
                        old_number_of_subscriber,
                    );
                }
            }
            Err(err) => {
                tracing::warn!(
                    "[uwebsockets_rs] invalid UTF-8 in WebSocket subscription topic: {err}"
                );
            }
        }
    }))
    .is_err()
    {
        tracing::error!("[uwebsockets_rs] panic caught in WebSocket subscription handler");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct DropTracker(Arc<AtomicUsize>);

    impl Drop for DropTracker {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn empty_behavior<const SSL: bool, T: 'static>() -> WebSocketBehavior<SSL, T> {
        WebSocketBehavior {
            compression: 0,
            max_payload_length: 0,
            idle_timeout: 0,
            max_backpressure: 0,
            close_on_backpressure_limit: false,
            reset_idle_timeout_on_send: false,
            send_pings_automatically: false,
            max_lifetime: 0,
            upgrade: None,
            open: None,
            message: None,
            ping: None,
            pong: None,
            close: None,
            drain: None,
            subscription: None,
        }
    }

    #[test]
    fn dropping_app_releases_all_http_and_websocket_route_captures() {
        use crate::app::App;

        for _ in 0..8 {
            let drops = Arc::new(AtomicUsize::new(0));
            let mut app = App::new(Default::default()).unwrap();
            for index in 0..16 {
                let http = DropTracker(drops.clone());
                app.get(&format!("/http/{index}"), move |_, _| {
                    let _keep_alive = &http;
                });

                let websocket = DropTracker(drops.clone());
                let mut behavior = empty_behavior::<false, ()>();
                behavior.message = Some(Box::new(move |_, _, _| {
                    let _keep_alive = &websocket;
                }));
                app.ws(&format!("/ws/{index}"), behavior);
            }
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            drop(app);
            assert_eq!(drops.load(Ordering::SeqCst), 32);
        }
    }

    fn assert_ping_pong_dispatch<const SSL: bool>() {
        let ping_calls = Arc::new(AtomicUsize::new(0));
        let pong_calls = Arc::new(AtomicUsize::new(0));

        let ping_counter = Arc::clone(&ping_calls);
        let pong_counter = Arc::clone(&pong_calls);

        let mut behavior = empty_behavior::<SSL, ()>();
        behavior.ping = Some(Box::new(move |_ws, payload| {
            assert_eq!(payload, Some(b"ping-payload".as_slice()));
            ping_counter.fetch_add(1, Ordering::SeqCst);
        }));
        behavior.pong = Some(Box::new(move |_ws, payload| {
            assert_eq!(payload, Some(b"pong-payload".as_slice()));
            pong_counter.fetch_add(1, Ordering::SeqCst);
        }));

        let (native, callbacks) = behavior.into();
        let callbacks_ptr = (&callbacks as *const UserCallbacks<SSL, ()>) as *mut c_void;

        let ping_msg = b"ping-payload";
        let pong_msg = b"pong-payload";

        let native_ping = native.ping.expect("ping handler registered");
        let native_pong = native.pong.expect("pong handler registered");

        unsafe {
            native_ping(
                null_mut(),
                ping_msg.as_ptr() as *const c_char,
                ping_msg.len(),
                callbacks_ptr,
            );
        }
        assert_eq!(ping_calls.load(Ordering::SeqCst), 1);
        assert_eq!(pong_calls.load(Ordering::SeqCst), 0);

        unsafe {
            native_pong(
                null_mut(),
                pong_msg.as_ptr() as *const c_char,
                pong_msg.len(),
                callbacks_ptr,
            );
        }
        assert_eq!(ping_calls.load(Ordering::SeqCst), 1);
        assert_eq!(pong_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ping_and_pong_trampolines_dispatch_correctly_non_ssl() {
        assert_ping_pong_dispatch::<false>();
    }

    #[test]
    fn ping_and_pong_trampolines_dispatch_correctly_ssl() {
        assert_ping_pong_dispatch::<true>();
    }

    #[test]
    fn close_handler_drops_user_data_once_with_user_callback() {
        let drop_count = Arc::new(AtomicUsize::new(0));
        let close_calls = Arc::new(AtomicUsize::new(0));

        let mut behavior = empty_behavior::<false, DropTracker>();
        let close_calls_clone = Arc::clone(&close_calls);
        let drop_count_in_cb = Arc::clone(&drop_count);
        behavior.close = Some(Box::new(move |_ws, code, reason| {
            assert_eq!(code, 1000);
            assert_eq!(reason, Some("bye"));
            // User data must not be dropped before the user close callback runs.
            assert_eq!(drop_count_in_cb.load(Ordering::SeqCst), 0);
            close_calls_clone.fetch_add(1, Ordering::SeqCst);
        }));

        let (native, callbacks) = behavior.into();
        assert!(native.close.is_some());

        let callbacks_ptr = (&callbacks as *const UserCallbacks<false, DropTracker>) as *mut c_void;
        let boxed_user_data =
            crate::websocket::SocketState::register(Some(DropTracker(Arc::clone(&drop_count))));
        let reason = b"bye";

        unsafe {
            run_close_handler::<false, DropTracker>(
                null_mut(),
                1000,
                reason.as_ptr() as *const c_char,
                reason.len(),
                callbacks_ptr,
                boxed_user_data,
            );
        }

        assert_eq!(close_calls.load(Ordering::SeqCst), 1);
        assert_eq!(drop_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn close_handler_drops_user_data_once_without_user_callback() {
        let drop_count = Arc::new(AtomicUsize::new(0));
        let behavior = empty_behavior::<true, DropTracker>();

        let (native, callbacks) = behavior.into();
        // Close trampoline must always be registered to reclaim per-socket registration.
        assert!(native.close.is_some());

        let callbacks_ptr = (&callbacks as *const UserCallbacks<true, DropTracker>) as *mut c_void;
        let boxed_user_data =
            crate::websocket::SocketState::register(Some(DropTracker(Arc::clone(&drop_count))));

        unsafe {
            run_close_handler::<true, DropTracker>(
                null_mut(),
                1001,
                null(),
                0,
                callbacks_ptr,
                boxed_user_data,
            );
        }

        assert_eq!(drop_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn close_handler_drops_user_data_once_even_when_user_callback_panics() {
        let drop_count = Arc::new(AtomicUsize::new(0));

        let mut behavior = empty_behavior::<false, DropTracker>();
        behavior.close = Some(Box::new(|_ws, _code, _reason| {
            panic!("boom inside close callback");
        }));

        let (_native, callbacks) = behavior.into();
        let callbacks_ptr = (&callbacks as *const UserCallbacks<false, DropTracker>) as *mut c_void;
        let boxed_user_data =
            crate::websocket::SocketState::register(Some(DropTracker(Arc::clone(&drop_count))));

        unsafe {
            run_close_handler::<false, DropTracker>(
                null_mut(),
                1006,
                null(),
                0,
                callbacks_ptr,
                boxed_user_data,
            );
        }

        assert_eq!(drop_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn message_handler_ignores_unknown_opcode_and_catches_panics() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&calls);

        let mut behavior = empty_behavior::<false, ()>();
        behavior.message = Some(Box::new(move |_ws, _msg, _opcode| {
            calls_clone.fetch_add(1, Ordering::SeqCst);
            panic!("boom inside message callback");
        }));

        let (native, callbacks) = behavior.into();
        let callbacks_ptr = (&callbacks as *const UserCallbacks<false, ()>) as *mut c_void;
        let msg = b"hello";
        let native_msg = native.message.expect("message handler registered");

        // Unknown opcode must be ignored cleanly without invoking callback or panicking.
        unsafe {
            native_msg(
                null_mut(),
                msg.as_ptr() as *const c_char,
                msg.len(),
                99,
                callbacks_ptr,
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Valid opcode invokes callback and catches panic cleanly.
        unsafe {
            native_msg(
                null_mut(),
                msg.as_ptr() as *const c_char,
                msg.len(),
                Opcode::Text.into(),
                callbacks_ptr,
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
