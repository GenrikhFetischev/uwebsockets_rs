use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use std::{
    ffi::{c_void, CString},
    pin::Pin,
};

use libuwebsockets_sys::{
    us_listen_socket_t, uws_app_any, uws_app_close, uws_app_connect, uws_app_delete,
    uws_app_destroy, uws_app_get, uws_app_listen, uws_app_listen_config_t, uws_app_options,
    uws_app_patch, uws_app_post, uws_app_put, uws_app_run, uws_app_t, uws_app_trace,
    uws_constructor_failed, uws_create_app, uws_method_handler, uws_req_t, uws_res_t, uws_ws,
};

use crate::error::UwsError;
use crate::http_request::HttpRequest;
use crate::http_response::HttpResponseStruct;
use crate::listen_socket::ListenSocket;
use crate::us_socket_context_options::{UsSocketContextOptions, UsSocketContextOptionsCRepr};
use crate::websocket_behavior::WebSocketBehavior;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

/// One server's connection counters, including idle and upgraded sockets.
#[derive(Default)]
pub struct ConnectionStats {
    active: AtomicUsize,
    rejected: AtomicUsize,
}
impl ConnectionStats {
    pub fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }
    pub fn rejected(&self) -> usize {
        self.rejected.load(Ordering::Relaxed)
    }
    fn closed(&self) {
        self.active.fetch_sub(1, Ordering::Release);
    }
}
struct ConnectionLimit {
    max: usize,
    stats: Arc<ConnectionStats>,
}

unsafe extern "C" fn count_connection<const SSL: bool>(
    res: *mut uws_res_t,
    delta: c_int,
    data: *mut c_void,
) {
    // The box is held through app destruction. Closing an excess socket
    // calls this handler recursively with -1, balancing the increment.
    let limit = unsafe { &*data.cast::<ConnectionLimit>() };
    if delta < 0 {
        limit.stats.closed();
    } else if limit.stats.active.fetch_add(1, Ordering::Relaxed) >= limit.max {
        limit.stats.rejected.fetch_add(1, Ordering::Relaxed);
        unsafe { libuwebsockets_sys::uws_rs_v1_abort_response(SSL as c_int, res) };
    }
}

type ListenHandler = Box<dyn FnOnce(*mut us_listen_socket_t)>;
type HttpHandler<const SSL: bool> = Box<dyn Fn(HttpResponseStruct<SSL>, HttpRequest)>;
type RoutesData<const SSL: bool> = Vec<Pin<Box<HttpHandler<SSL>>>>;

struct OwnedWsCallbacks {
    ptr: *mut c_void,
    drop_fn: unsafe fn(*mut c_void),
}

impl OwnedWsCallbacks {
    fn new<T: 'static>(value: T) -> Self {
        unsafe fn drop_erased<T>(ptr: *mut c_void) {
            drop(Box::from_raw(ptr as *mut T));
        }
        Self {
            ptr: Box::into_raw(Box::new(value)) as *mut c_void,
            drop_fn: drop_erased::<T>,
        }
    }

    fn as_ptr(&self) -> *mut c_void {
        self.ptr
    }
}

impl Drop for OwnedWsCallbacks {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { (self.drop_fn)(self.ptr) };
        }
    }
}

/// Thread-affine handle to a uWebSockets application.
///
/// `Application` is `!Send` and `!Sync` and must remain on the event-loop thread
/// that created it.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::app::Application<false>>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::app::Application<false>>();
/// ```
pub struct Application<const SSL: bool> {
    routes_data: RoutesData<SSL>,
    ws_callbacks_data: Vec<OwnedWsCallbacks>,
    _socket_context_options: UsSocketContextOptionsCRepr,
    limit: Option<Box<ConnectionLimit>>,
    native: NativeApp,
}

impl<const SSL: bool> Application<SSL> {
    pub fn new(socket_config: UsSocketContextOptions) -> Result<Self, UwsError> {
        let socket_context_options = UsSocketContextOptionsCRepr::try_from(socket_config)?;
        // Never silently downgrade a TLS application in a plain-only build.
        if SSL && !cfg!(feature = "tls") {
            return Err(UwsError::AppCreationFailed);
        }
        let native_config = socket_context_options.to_ffi();

        let app_ptr = unsafe { uws_create_app(SSL as c_int, native_config) };
        let failed = app_ptr.is_null() || unsafe { uws_constructor_failed(SSL as c_int, app_ptr) };
        if failed {
            if !app_ptr.is_null() {
                unsafe { uws_app_destroy(SSL as c_int, app_ptr) };
            }
            return Err(UwsError::AppCreationFailed);
        }

        Ok(Self {
            routes_data: Vec::new(),
            ws_callbacks_data: Vec::new(),
            _socket_context_options: socket_context_options,
            limit: None,
            native: NativeApp {
                app_ptr,
                live: std::rc::Rc::new(std::cell::Cell::new(true)),
                ssl: SSL,
            },
        })
    }

    /// Configure exactly once before registering routes or listening.
    pub fn limit_connections(&mut self, max: usize, stats: Arc<ConnectionStats>) {
        assert!(
            self.limit.is_none()
                && self.ws_callbacks_data.is_empty()
                && self.routes_data.is_empty()
        );
        let mut limit = Box::new(ConnectionLimit { max, stats });
        let ptr = std::ptr::from_mut(limit.as_mut()).cast();
        self.limit = Some(limit);
        unsafe {
            libuwebsockets_sys::uws_filter(
                SSL as c_int,
                self.native.app_ptr,
                Some(count_connection::<SSL>),
                ptr,
            )
        }
    }

    pub fn ws<T: 'static>(
        &mut self,
        pattern: &str,
        mut websocket_behavior: WebSocketBehavior<SSL, T>,
    ) -> &mut Self {
        let pattern_c = CString::new(pattern).expect("route pattern contains interior NUL byte");
        // Upgrade adopts the HTTP socket, bypassing the HTTP close filter.
        if let Some(limit) = &self.limit {
            let stats = limit.stats.clone();
            let close = websocket_behavior.close.take();
            websocket_behavior.close = Some(Box::new(move |ws, code, reason| {
                // Publish capacity only after teardown observers have run, even on panic.
                struct OnClose<'a>(&'a ConnectionStats);
                impl Drop for OnClose<'_> {
                    fn drop(&mut self) {
                        self.0.closed();
                    }
                }
                let _closed = OnClose(&stats);
                if let Some(handler) = &close {
                    handler(ws, code, reason);
                }
            }));
        }
        let (behavior, user_callbacks) = websocket_behavior.into();
        let owned = OwnedWsCallbacks::new(user_callbacks);
        let user_callbacks_ptr = owned.as_ptr();
        self.ws_callbacks_data.push(owned);
        unsafe {
            uws_ws(
                SSL as i32,
                self.native.app_ptr,
                pattern_c.as_ptr(),
                behavior,
                user_callbacks_ptr,
            );
        }
        self
    }

    fn register_http_handler<H>(
        &mut self,
        pattern: &str,
        handler: H,
        registrar: unsafe extern "C" fn(
            c_int,
            *mut uws_app_t,
            *const c_char,
            uws_method_handler,
            *mut c_void,
        ),
    ) -> &mut Self
    where
        H: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        let pattern_c = CString::new(pattern).expect("route pattern contains interior NUL byte");

        unsafe {
            self.routes_data.push(Box::pin(Box::new(handler)));
            let handler = self.routes_data.last().unwrap();

            let user_data = Pin::as_ref(handler).get_ref();
            let user_data_ptr: *const HttpHandler<SSL> = user_data;

            registrar(
                SSL as i32,
                self.native.app_ptr,
                pattern_c.as_ptr(),
                Some(http_handler::<SSL>),
                user_data_ptr as *mut c_void,
            )
        }
        self
    }

    pub fn get<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_get)
    }

    pub fn post<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_post)
    }

    pub fn patch<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_patch)
    }

    pub fn delete<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_delete)
    }

    pub fn options<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_options)
    }

    pub fn put<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_put)
    }

    pub fn trace<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_trace)
    }

    pub fn connect<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_connect)
    }

    pub fn any<T>(&mut self, pattern: &str, handler: T) -> &mut Self
    where
        T: Fn(HttpResponseStruct<SSL>, HttpRequest) + 'static + Unpin,
    {
        self.register_http_handler(pattern, handler, uws_app_any)
    }

    pub fn run(&mut self) {
        unsafe { uws_app_run(SSL as i32, self.native.app_ptr) }
    }

    pub fn close(&self) {
        let _ = self.native.close();
    }

    /// Returns a lightweight, thread-affine [`NativeApp`] handle for this application.
    pub fn get_native_app(&self) -> NativeApp {
        self.native.clone()
    }

    pub fn listen(
        &mut self,
        port: i32,
        handler: Option<impl FnOnce(Option<ListenSocket>) + 'static + Unpin>,
    ) -> &mut Self {
        self.listen_inner(port, None, handler)
    }

    pub fn listen_addr(
        &mut self,
        addr: std::net::SocketAddr,
        handler: Option<impl FnOnce(Option<ListenSocket>) + 'static + Unpin>,
    ) -> &mut Self {
        let host = CString::new(addr.ip().to_string()).expect("IP display contains no NUL");
        self.listen_inner(addr.port().into(), Some(host), handler)
    }

    fn listen_inner(
        &mut self,
        port: i32,
        host: Option<CString>,
        handler: Option<impl FnOnce(Option<ListenSocket>) + 'static + Unpin>,
    ) -> &mut Self {
        let user_data = if let Some(handler) = handler {
            let live = self.native.live.clone();
            let listen_handler: Box<ListenHandler> = Box::new(Box::new(move |listen_socket_ptr| {
                handler((!listen_socket_ptr.is_null()).then_some(ListenSocket {
                    listen_socket_ptr,
                    live,
                    ssl: SSL,
                }))
            }));
            let user_data_ptr = Box::into_raw(listen_handler);
            user_data_ptr as *mut c_void
        } else {
            null_mut()
        };

        // SAFETY: uWS binds and invokes on_listen synchronously. The host
        // CString remains alive throughout and the callback consumes its box.
        unsafe {
            if let Some(host) = host {
                let config = uws_app_listen_config_t {
                    port,
                    host: host.as_ptr(),
                    options: 0,
                };
                libuwebsockets_sys::uws_app_listen_with_config(
                    SSL as i32,
                    self.native.app_ptr,
                    config,
                    Some(on_listen),
                    user_data,
                );
            } else {
                uws_app_listen(
                    SSL as i32,
                    self.native.app_ptr,
                    port,
                    Some(on_listen),
                    user_data,
                );
            }
        }
        self
    }
}

impl<const SSL: bool> Drop for Application<SSL> {
    fn drop(&mut self) {
        self.native.live.set(false);
        if !self.native.app_ptr.is_null() {
            unsafe { uws_app_destroy(SSL as c_int, self.native.app_ptr) };
            self.native.app_ptr = null_mut();
        }
    }
}

unsafe extern "C" fn http_handler<const SSL: bool>(
    response: *mut uws_res_t,
    request: *mut uws_req_t,
    user_data: *mut std::os::raw::c_void,
) {
    if user_data.is_null() {
        return;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let req = HttpRequest::new(request);
        let response = HttpResponseStruct::<SSL>::new(response);
        let user_handler = user_data as *const HttpHandler<SSL>;
        if let Some(user_handler) = user_handler.as_ref() {
            response.dispatch(req, user_handler);
        }
    }));
    if result.is_err() {
        tracing::error!("[uwebsockets_rs] panic caught in HTTP route handler");
    }
}

unsafe extern "C" fn on_listen(
    listen_socket_ptr: *mut us_listen_socket_t,
    _: uws_app_listen_config_t,
    user_data: *mut std::os::raw::c_void,
) {
    if user_data.is_null() {
        return;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: listen_inner transfers one boxed callback to this invocation.
        let handler = Box::from_raw(user_data.cast::<ListenHandler>());
        handler(listen_socket_ptr);
    }));
    if result.is_err() {
        tracing::error!("[uwebsockets_rs] panic caught in listen callback");
    }
}

pub type SSLApp = Application<true>;
pub type App = Application<false>;

/// Lightweight, thread-affine handle to the underlying uWebSockets application.
///
/// `NativeApp` is `!Send` and `!Sync` and must only be used on the owning
/// event-loop thread (for example, inside a callback scheduled via
/// [`crate::uws_loop::UwsLoop::defer`]).
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::app::NativeApp>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::app::NativeApp>();
/// ```
#[derive(Clone, Debug)]
pub struct NativeApp {
    live: std::rc::Rc<std::cell::Cell<bool>>,
    ssl: bool,
    pub(crate) app_ptr: *mut uws_app_t,
}

impl NativeApp {
    /// Closes the underlying uWebSockets application.
    ///
    /// Must be called on the event-loop thread that owns this application.
    pub fn close(&self) -> Result<(), UwsError> {
        if !self.live.replace(false) {
            return Err(UwsError::Closed);
        }
        // SAFETY: the owner invalidates all thread-affine aliases before destruction.
        unsafe { uws_app_close(self.ssl as i32, self.app_ptr) }
        Ok(())
    }
}

#[cfg(feature = "native-access")]
impl NativeApp {
    pub fn get_native(&self) -> *mut uws_app_t {
        self.app_ptr
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct DropCounter(Arc<AtomicUsize>);

    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn owned_ws_callbacks_drops_stored_value_once() {
        let drops = Arc::new(AtomicUsize::new(0));
        let owned = OwnedWsCallbacks::new(DropCounter(Arc::clone(&drops)));
        assert!(!owned.as_ptr().is_null());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(owned);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stale_application_handle_cannot_close_destroyed_app() {
        let handle = App::new(Default::default()).unwrap().get_native_app();
        assert!(matches!(handle.close(), Err(UwsError::Closed)));
    }

    #[test]
    fn app_new_rejects_interior_nul_in_socket_options() {
        let options = UsSocketContextOptions {
            cert_file_name: Some(String::from("bad\0cert.pem")),
            ..Default::default()
        };
        let err = App::new(options)
            .err()
            .expect("interior NUL in socket options should fail");
        assert!(matches!(err, UwsError::InteriorNul(_)));
    }

    #[test]
    fn app_listen_reports_ephemeral_port_and_closes_cleanly() {
        let bound_port = Arc::new(AtomicUsize::new(0));
        let bound_port_cb = Arc::clone(&bound_port);

        let mut app = App::new(UsSocketContextOptions::default())
            .expect("creating plain App with default options should succeed");
        app.listen(
            0,
            Some(move |socket: Option<ListenSocket>| {
                let socket = socket.expect("listening on ephemeral port 0 should succeed");
                let port = socket
                    .local_port()
                    .expect("bound listen socket should report a non-zero port");
                bound_port_cb.store(usize::from(port), Ordering::SeqCst);
                socket.close();
            }),
        );
        app.run();

        assert!(
            bound_port.load(Ordering::SeqCst) > 0,
            "expected listen callback to observe a non-zero ephemeral port"
        );
    }
}
