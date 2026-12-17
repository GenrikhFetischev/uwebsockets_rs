use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::panic::AssertUnwindSafe;
use std::ptr::{null, null_mut};
use std::rc::Rc;

use libuwebsockets_sys::{
    uws_res_cork, uws_res_end, uws_res_end_without_body, uws_res_get_remote_address,
    uws_res_get_remote_address_as_text, uws_res_get_write_offset, uws_res_has_responded,
    uws_res_on_aborted, uws_res_on_data, uws_res_on_writable, uws_res_override_write_offset,
    uws_res_pause, uws_res_resume, uws_res_t, uws_res_try_end, uws_res_upgrade, uws_res_write,
    uws_res_write_continue, uws_res_write_header, uws_res_write_header_int, uws_res_write_status,
    uws_try_end_result_t,
};

use crate::http_request::HttpRequest;
use crate::utils::{read_buf_from_ptr, read_bytes_from_with_ssl, read_str_from_with_ssl};
use crate::websocket_behavior::UpgradeContext;
use crate::UwsError;

type OnAbortedHandler = Box<dyn FnOnce()>;
type OnDataHandler = Box<dyn FnMut(&[u8], bool)>;
type OnWritableHandler = Box<dyn FnMut(u64) -> bool>;

pub type HttpResponse = HttpResponseStruct<false>;
pub type HttpResponseSSL = HttpResponseStruct<true>;

#[derive(Default)]
pub(crate) struct ResponseCallbacks {
    on_aborted: Option<OnAbortedHandler>,
    on_data: Option<OnDataHandler>,
    on_writable: Option<OnWritableHandler>,
    aborted_registered: bool,
    terminated: bool,
}

/// Thread-affine, single-ownership handle to an HTTP response.
///
/// `HttpResponseStruct` is `!Send`, `!Sync`, and `!Clone`, and must only be
/// accessed on the owning event-loop thread. Terminal methods (`end`,
/// `end_without_body`, `upgrade`, `try_end`) consume `self` by value so
/// post-termination use is rejected at compile time.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::http_response::HttpResponseStruct<false>>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::http_response::HttpResponseStruct<false>>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_clone<T: Clone>() {}
/// assert_clone::<uwebsockets_rs::http_response::HttpResponseStruct<false>>();
/// ```
///
/// ```compile_fail,E0382
/// use uwebsockets_rs::http_response::HttpResponse;
/// fn use_after_end(res: HttpResponse) {
///     res.end(None, false);
///     let _ = res.has_responded();
/// }
/// ```
///
/// ```compile_fail,E0382
/// use uwebsockets_rs::http_response::HttpResponse;
/// fn use_after_end_without_body(res: HttpResponse) {
///     res.end_without_body(false);
///     let _ = res.has_responded();
/// }
/// ```
///
/// ```compile_fail,E0382
/// use uwebsockets_rs::http_response::HttpResponse;
/// use uwebsockets_rs::websocket_behavior::UpgradeContext;
/// fn use_after_upgrade(res: HttpResponse, ctx: UpgradeContext) {
///     res.upgrade("key", None, None, ctx, None::<()>);
///     let _ = res.has_responded();
/// }
/// ```
pub struct HttpResponseStruct<const SSL: bool> {
    pub(crate) native: *mut uws_res_t,
    pub(crate) callbacks: Rc<RefCell<ResponseCallbacks>>,
}

impl<const SSL: bool> HttpResponseStruct<SSL> {
    pub fn new(native: *mut uws_res_t) -> Self {
        HttpResponseStruct::<SSL> {
            native,
            callbacks: Rc::new(RefCell::new(ResponseCallbacks::default())),
        }
    }

    fn mark_aborted_registered(&mut self) -> Option<*mut c_void> {
        let mut cb = self.callbacks.borrow_mut();
        if cb.terminated || cb.aborted_registered {
            return None;
        }
        cb.aborted_registered = true;
        drop(cb);
        Some(Rc::into_raw(Rc::clone(&self.callbacks)) as *mut c_void)
    }

    fn ensure_aborted_registered(&mut self) {
        if let Some(user_data) = self.mark_aborted_registered() {
            unsafe {
                uws_res_on_aborted(
                    SSL as c_int,
                    self.native,
                    Some(on_abort_trampoline),
                    user_data,
                );
            }
        }
    }

    fn finish_callbacks(&mut self) {
        let (on_aborted, on_data, on_writable, reclaim_abort_rc) = {
            let mut cb = self.callbacks.borrow_mut();
            cb.terminated = true;
            let reclaim = cb.aborted_registered;
            cb.aborted_registered = false;
            (
                cb.on_aborted.take(),
                cb.on_data.take(),
                cb.on_writable.take(),
                reclaim,
            )
        };

        // Drop closures outside any RefCell borrow in case a closure's Drop
        // interacts with state referencing this response.
        drop(on_aborted);
        drop(on_data);
        drop(on_writable);

        if reclaim_abort_rc {
            // SAFETY: `aborted_registered` was true, meaning
            // `ensure_aborted_registered` transferred one strong count to uWS
            // via `Rc::into_raw` and `on_abort_trampoline` has not reclaimed it.
            unsafe {
                let _ = Rc::from_raw(Rc::as_ptr(&self.callbacks));
            }
        }
    }
}

#[cfg(feature = "native-access")]
impl<const SSL: bool> HttpResponseStruct<SSL> {
    pub fn get_native(&self) -> *mut uws_res_t {
        self.native
    }
}

impl<const SSL: bool> HttpResponseStruct<SSL> {
    pub fn default_upgrade(
        res: Self,
        req: HttpRequest,
        context: UpgradeContext,
    ) -> Result<(), UwsError> {
        let ws_key = match req.get_header("sec-websocket-key") {
            Some(Ok(key)) => key,
            Some(Err(err)) => return Err(err),
            None => return Err(UwsError::MissingHeader("sec-websocket-key")),
        };
        let ws_protocol = req.get_header("sec-websocket-protocol").and_then(Result::ok);
        let ws_extensions = req
            .get_header("sec-websocket-extensions")
            .and_then(Result::ok);

        res.upgrade(ws_key, ws_protocol, ws_extensions, context, None::<()>);
        Ok(())
    }
}

impl<const SSL: bool> HttpResponseStruct<SSL> {
    /// Corks writes performed inside `handler` into a single TCP packet when possible.
    ///
    /// `uws_res_cork` invokes `handler` synchronously before returning, so no
    /// heap allocation or `'static` bound is required.
    pub fn cork<F>(&mut self, handler: F)
    where
        F: FnOnce(&mut Self),
    {
        let mut ctx = CorkContext {
            res: self,
            f: Some(handler),
        };
        let native = ctx.res.native;
        unsafe {
            uws_res_cork(
                SSL as c_int,
                native,
                Some(on_cork_trampoline::<SSL, F>),
                (&mut ctx as *mut CorkContext<'_, SSL, F>).cast::<c_void>(),
            );
        }
    }

    pub fn on_data(&mut self, handler: impl FnMut(&[u8], bool) + 'static) {
        let prev = {
            let mut cb = self.callbacks.borrow_mut();
            if cb.terminated {
                return;
            }
            cb.on_data.replace(Box::new(handler))
        };
        drop(prev);

        self.ensure_aborted_registered();

        let user_data = Rc::as_ptr(&self.callbacks) as *mut c_void;
        unsafe {
            uws_res_on_data(
                SSL as c_int,
                self.native,
                Some(on_data_trampoline),
                user_data,
            );
        }
    }

    pub fn on_writable(&mut self, handler: impl FnMut(u64) -> bool + 'static) {
        let prev = {
            let mut cb = self.callbacks.borrow_mut();
            if cb.terminated {
                return;
            }
            cb.on_writable.replace(Box::new(handler))
        };
        drop(prev);

        self.ensure_aborted_registered();

        let user_data = Rc::as_ptr(&self.callbacks) as *mut c_void;
        unsafe {
            uws_res_on_writable(
                SSL as c_int,
                self.native,
                Some(on_writable_trampoline),
                user_data,
            );
        }
    }

    pub fn on_aborted(&mut self, handler: impl FnOnce() + 'static) -> &mut Self {
        let prev = {
            let mut cb = self.callbacks.borrow_mut();
            if cb.terminated {
                drop(cb);
                return self;
            }
            cb.on_aborted.replace(Box::new(handler))
        };
        drop(prev);

        self.ensure_aborted_registered();

        self
    }

    pub fn end(mut self, data: Option<&[u8]>, close_connection: bool) {
        unsafe {
            let (data, length) = match data {
                Some(data) => (data.as_ptr(), data.len()),
                None => (null(), 0),
            };
            uws_res_end(
                SSL as c_int,
                self.native,
                data as *const c_char,
                length,
                close_connection,
            );
        }
        self.finish_callbacks();
    }

    pub fn try_end(
        mut self,
        data: Option<&[u8]>,
        total_size: u64,
        close_connection: bool,
    ) -> TryEndResult<SSL> {
        let result: uws_try_end_result_t = unsafe {
            let (data, length) = match data {
                Some(data) => (data.as_ptr(), data.len()),
                None => (null(), 0),
            };
            uws_res_try_end(
                SSL as c_int,
                self.native,
                data as *const c_char,
                length,
                total_size,
                close_connection,
            )
        };

        if result.has_responded {
            self.finish_callbacks();
            TryEndResult {
                ok: result.ok,
                has_responded: true,
                res: None,
            }
        } else {
            TryEndResult {
                ok: result.ok,
                has_responded: false,
                res: Some(self),
            }
        }
    }

    pub fn pause(&self) {
        unsafe { uws_res_pause(SSL as c_int, self.native) }
    }

    pub fn resume(&self) {
        unsafe { uws_res_resume(SSL as c_int, self.native) }
    }

    pub fn write(&self, data: &[u8]) -> bool {
        let data_len = data.len();
        let data_ptr = data.as_ptr() as *const c_char;
        unsafe { uws_res_write(SSL as c_int, self.native, data_ptr, data_len) }
    }

    pub fn write_continue(&self) {
        unsafe { uws_res_write_continue(SSL as c_int, self.native) }
    }

    pub fn write_status(&self, status: &str) {
        let len = status.len();
        let status_ptr = status.as_ptr() as *const c_char;
        unsafe {
            uws_res_write_status(SSL as c_int, self.native, status_ptr, len);
        }
    }

    pub fn write_header(&self, key: &str, value: &str) {
        let key_len = key.len();
        let key_ptr = key.as_ptr() as *const c_char;
        let value_len = value.len();
        let value_ptr = value.as_ptr() as *const c_char;
        unsafe {
            uws_res_write_header(
                SSL as c_int,
                self.native,
                key_ptr,
                key_len,
                value_ptr,
                value_len,
            );
        }
    }

    pub fn write_header_int(&self, key: &str, value: u64) {
        let key_len = key.len();
        let key_ptr = key.as_ptr() as *const c_char;
        unsafe {
            uws_res_write_header_int(SSL as c_int, self.native, key_ptr, key_len, value);
        }
    }

    pub fn end_without_body(mut self, close_connection: bool) {
        unsafe {
            uws_res_end_without_body(SSL as c_int, self.native, close_connection);
        }
        self.finish_callbacks();
    }

    pub fn get_write_offset(&self) -> u64 {
        unsafe { uws_res_get_write_offset(SSL as c_int, self.native) }
    }

    pub fn override_write_offset(&self, offset: u64) {
        unsafe {
            uws_res_override_write_offset(SSL as c_int, self.native, offset);
        }
    }

    pub fn has_responded(&self) -> bool {
        unsafe { uws_res_has_responded(SSL as c_int, self.native) }
    }

    pub fn get_remote_address(&self) -> &[u8] {
        unsafe {
            read_bytes_from_with_ssl::<SSL, _, uws_res_t>(
                self,
                self.native,
                uws_res_get_remote_address,
            )
        }
    }

    pub fn get_remote_address_as_text(&self) -> Result<&str, UwsError> {
        unsafe {
            read_str_from_with_ssl::<SSL, _, uws_res_t>(
                self,
                self.native,
                uws_res_get_remote_address_as_text,
            )
        }
    }

    /// Upgrades the HTTP connection to a WebSocket connection, optionally
    /// attaching owned per-socket user data `T`.
    ///
    /// When `user_data` is `Some(val)`, it is heap-allocated and stored in
    /// uWebSockets' per-socket `void *` slot; `T` must match the `T` type
    /// parameter of the [`crate::websocket_behavior::WebSocketBehavior`]
    /// registered on this route so that `close_handler` reclaims it with the
    /// matching type. Passing `None::<()>` is compatible with any route type.
    pub fn upgrade<T: 'static>(
        mut self,
        ws_key: &str,
        ws_protocol: Option<&str>,
        ws_extensions: Option<&str>,
        context: UpgradeContext,
        user_data: Option<T>,
    ) {
        let user_data = user_data
            .map(|data| Box::into_raw(Box::new(data)) as *mut c_void)
            .unwrap_or(null_mut());

        let protocol_ptr = ws_protocol.map(|ext| ext.as_ptr()).unwrap_or(null());
        let protocol_len = ws_protocol.map(|ext| ext.len()).unwrap_or(0);

        let extensions_ptr = ws_extensions.map(|ext| ext.as_ptr()).unwrap_or(null());
        let extensions_len = ws_extensions.map(|ext| ext.len()).unwrap_or(0);

        unsafe {
            uws_res_upgrade(
                SSL as c_int,
                self.native,
                user_data,
                ws_key.as_ptr() as *const c_char,
                ws_key.len(),
                protocol_ptr as *const c_char,
                protocol_len,
                extensions_ptr as *const c_char,
                extensions_len,
                context.context,
            );
        }
        self.finish_callbacks();
    }
}

struct CorkContext<'a, const SSL: bool, F> {
    res: &'a mut HttpResponseStruct<SSL>,
    f: Option<F>,
}

unsafe extern "C" fn on_abort_trampoline(_res: *mut uws_res_t, user_data: *mut c_void) {
    if std::panic::catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let callbacks = Rc::from_raw(user_data as *const RefCell<ResponseCallbacks>);
        let (on_aborted, on_data, on_writable) = {
            let mut cb = callbacks.borrow_mut();
            cb.aborted_registered = false;
            cb.terminated = true;
            (
                cb.on_aborted.take(),
                cb.on_data.take(),
                cb.on_writable.take(),
            )
        };

        if let Some(handler) = on_aborted {
            if std::panic::catch_unwind(AssertUnwindSafe(handler)).is_err() {
                log::error!("[uwebsockets_rs] panic caught in HTTP on_aborted callback");
            }
        }
        drop(on_data);
        drop(on_writable);
    }))
    .is_err()
    {
        log::error!("[uwebsockets_rs] panic caught in HTTP on_aborted trampoline");
    }
}

unsafe extern "C" fn on_data_trampoline(
    _res: *mut uws_res_t,
    chunk: *const c_char,
    chunk_length: usize,
    is_end: bool,
    user_data: *mut c_void,
) {
    if std::panic::catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let ptr = user_data as *const RefCell<ResponseCallbacks>;
        Rc::increment_strong_count(ptr);
        let callbacks = Rc::from_raw(ptr);

        let handler = {
            let mut cb = callbacks.borrow_mut();
            if cb.terminated {
                return;
            }
            cb.on_data.take()
        };

        if let Some(mut f) = handler {
            let buf = read_buf_from_ptr(chunk, chunk_length);
            let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| {
                f(buf, is_end);
            }))
            .is_err();

            if panicked {
                log::error!("[uwebsockets_rs] panic caught in HTTP on_data callback");
            }

            if !is_end && !panicked {
                let mut cb = callbacks.borrow_mut();
                if !cb.terminated && cb.on_data.is_none() {
                    cb.on_data = Some(f);
                }
            }
        }
    }))
    .is_err()
    {
        log::error!("[uwebsockets_rs] panic caught in HTTP on_data trampoline");
    }
}

unsafe extern "C" fn on_writable_trampoline(
    _res: *mut uws_res_t,
    offset: u64,
    user_data: *mut c_void,
) -> bool {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return false;
        }
        let ptr = user_data as *const RefCell<ResponseCallbacks>;
        Rc::increment_strong_count(ptr);
        let callbacks = Rc::from_raw(ptr);

        let handler = {
            let mut cb = callbacks.borrow_mut();
            if cb.terminated {
                return false;
            }
            cb.on_writable.take()
        };

        let Some(mut f) = handler else {
            return false;
        };

        match std::panic::catch_unwind(AssertUnwindSafe(|| f(offset))) {
            Ok(keep_going) => {
                let mut cb = callbacks.borrow_mut();
                if !cb.terminated && cb.on_writable.is_none() {
                    cb.on_writable = Some(f);
                }
                keep_going
            }
            Err(_) => {
                log::error!("[uwebsockets_rs] panic caught in HTTP on_writable callback");
                false
            }
        }
    }))
    .unwrap_or_else(|_| {
        log::error!("[uwebsockets_rs] panic caught in HTTP on_writable trampoline");
        false
    })
}

unsafe extern "C" fn on_cork_trampoline<const SSL: bool, F>(
    _res: *mut uws_res_t,
    user_data: *mut c_void,
) where
    F: FnOnce(&mut HttpResponseStruct<SSL>),
{
    if std::panic::catch_unwind(AssertUnwindSafe(|| {
        if user_data.is_null() {
            return;
        }
        let ctx = &mut *(user_data as *mut CorkContext<'_, SSL, F>);
        if let Some(f) = ctx.f.take() {
            f(ctx.res);
        }
    }))
    .is_err()
    {
        log::error!("[uwebsockets_rs] panic caught in HTTP cork callback");
    }
}

pub struct TryEndResult<const SSL: bool> {
    pub ok: bool,
    pub has_responded: bool,
    pub res: Option<HttpResponseStruct<SSL>>,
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

    fn simulate_register_callbacks(
        res: &HttpResponseStruct<false>,
        on_aborted: impl FnOnce() + 'static,
        on_data: impl FnMut(&[u8], bool) + 'static,
        on_writable: impl FnMut(u64) -> bool + 'static,
    ) -> *mut c_void {
        {
            let mut cb = res.callbacks.borrow_mut();
            cb.on_aborted = Some(Box::new(on_aborted));
            cb.on_data = Some(Box::new(on_data));
            cb.on_writable = Some(Box::new(on_writable));
            cb.aborted_registered = true;
        }
        Rc::into_raw(Rc::clone(&res.callbacks)) as *mut c_void
    }

    #[test]
    fn normal_completion_drops_all_callbacks_and_rc_once() {
        let abort_drops = Arc::new(AtomicUsize::new(0));
        let data_drops = Arc::new(AtomicUsize::new(0));
        let writable_drops = Arc::new(AtomicUsize::new(0));

        let mut res = HttpResponseStruct::<false>::new(null_mut());
        let weak = Rc::downgrade(&res.callbacks);

        let a = DropCounter(Arc::clone(&abort_drops));
        let d = DropCounter(Arc::clone(&data_drops));
        let w = DropCounter(Arc::clone(&writable_drops));

        let _abort_ptr = simulate_register_callbacks(
            &res,
            move || {
                let _ = &a;
            },
            move |_, _| {
                let _ = &d;
            },
            move |_| {
                let _ = &w;
                true
            },
        );

        assert_eq!(Rc::strong_count(&res.callbacks), 2);
        assert_eq!(abort_drops.load(Ordering::SeqCst), 0);
        assert_eq!(data_drops.load(Ordering::SeqCst), 0);
        assert_eq!(writable_drops.load(Ordering::SeqCst), 0);

        res.finish_callbacks();

        assert_eq!(Rc::strong_count(&res.callbacks), 1);
        assert_eq!(abort_drops.load(Ordering::SeqCst), 1);
        assert_eq!(data_drops.load(Ordering::SeqCst), 1);
        assert_eq!(writable_drops.load(Ordering::SeqCst), 1);

        drop(res);
        assert_eq!(weak.strong_count(), 0);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn abort_trampoline_runs_once_catches_panic_and_avoids_double_free() {
        let abort_calls = Arc::new(AtomicUsize::new(0));
        let abort_drops = Arc::new(AtomicUsize::new(0));
        let data_drops = Arc::new(AtomicUsize::new(0));
        let writable_drops = Arc::new(AtomicUsize::new(0));

        let mut res = HttpResponseStruct::<false>::new(null_mut());
        let weak = Rc::downgrade(&res.callbacks);

        let calls = Arc::clone(&abort_calls);
        let a = DropCounter(Arc::clone(&abort_drops));
        let d = DropCounter(Arc::clone(&data_drops));
        let w = DropCounter(Arc::clone(&writable_drops));

        let abort_ptr = simulate_register_callbacks(
            &res,
            move || {
                let _ = &a;
                calls.fetch_add(1, Ordering::SeqCst);
                panic!("boom inside on_aborted");
            },
            move |_, _| {
                let _ = &d;
            },
            move |_| {
                let _ = &w;
                true
            },
        );

        assert_eq!(Rc::strong_count(&res.callbacks), 2);

        // Must catch panic cleanly without unwinding across FFI.
        unsafe {
            on_abort_trampoline(null_mut(), abort_ptr);
        }

        assert_eq!(abort_calls.load(Ordering::SeqCst), 1);
        assert_eq!(abort_drops.load(Ordering::SeqCst), 1);
        assert_eq!(data_drops.load(Ordering::SeqCst), 1);
        assert_eq!(writable_drops.load(Ordering::SeqCst), 1);
        assert_eq!(Rc::strong_count(&res.callbacks), 1);

        // Even if finish_callbacks is subsequently called, it must not double-free.
        res.finish_callbacks();
        assert_eq!(Rc::strong_count(&res.callbacks), 1);

        drop(res);
        assert_eq!(weak.strong_count(), 0);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn cork_trampoline_mutates_local_stack_state_and_catches_panics() {
        fn invoke_cork<const SSL: bool, F: FnOnce(&mut HttpResponseStruct<SSL>)>(
            res: &mut HttpResponseStruct<SSL>,
            f: F,
        ) {
            let mut ctx = CorkContext { res, f: Some(f) };
            unsafe {
                on_cork_trampoline::<SSL, F>(
                    null_mut(),
                    (&mut ctx as *mut CorkContext<'_, SSL, F>).cast::<c_void>(),
                );
            }
        }

        let mut res = HttpResponseStruct::<false>::new(null_mut());
        let mut local_counter = 0usize;

        invoke_cork(&mut res, |r| {
            assert!(r.native.is_null());
            local_counter += 42;
        });
        assert_eq!(local_counter, 42);

        // Panicking cork closure must be caught without unwinding.
        invoke_cork(&mut res, |_r| {
            panic!("boom inside cork");
        });
    }

    #[test]
    fn data_trampoline_clears_closure_on_end_and_catches_panics() {
        let received = Rc::new(RefCell::new(Vec::<(Vec<u8>, bool)>::new()));
        let data_drops = Arc::new(AtomicUsize::new(0));

        let res = HttpResponseStruct::<false>::new(null_mut());
        {
            let received = Rc::clone(&received);
            let d = DropCounter(Arc::clone(&data_drops));
            res.callbacks.borrow_mut().on_data = Some(Box::new(move |chunk: &[u8], is_end: bool| {
                let _ = &d;
                received.borrow_mut().push((chunk.to_vec(), is_end));
            }));
        }

        let user_data = Rc::as_ptr(&res.callbacks) as *mut c_void;

        let chunk1 = b"hello ";
        unsafe {
            on_data_trampoline(
                null_mut(),
                chunk1.as_ptr() as *const c_char,
                chunk1.len(),
                false,
                user_data,
            );
        }
        assert_eq!(data_drops.load(Ordering::SeqCst), 0);
        assert!(res.callbacks.borrow().on_data.is_some());

        let chunk2 = b"world";
        unsafe {
            on_data_trampoline(
                null_mut(),
                chunk2.as_ptr() as *const c_char,
                chunk2.len(),
                true,
                user_data,
            );
        }
        assert_eq!(data_drops.load(Ordering::SeqCst), 1);
        assert!(res.callbacks.borrow().on_data.is_none());
        assert_eq!(
            *received.borrow(),
            vec![(b"hello ".to_vec(), false), (b"world".to_vec(), true)]
        );

        // Panicking on_data closure must be caught and dropped cleanly.
        let panic_drops = Arc::new(AtomicUsize::new(0));
        {
            let d = DropCounter(Arc::clone(&panic_drops));
            res.callbacks.borrow_mut().on_data = Some(Box::new(move |_: &[u8], _: bool| {
                let _ = &d;
                panic!("boom inside on_data");
            }));
        }
        unsafe {
            on_data_trampoline(null_mut(), null(), 0, false, user_data);
        }
        assert_eq!(panic_drops.load(Ordering::SeqCst), 1);
        assert!(res.callbacks.borrow().on_data.is_none());
    }

    #[test]
    fn writable_trampoline_runs_and_catches_panics() {
        let res = HttpResponseStruct::<false>::new(null_mut());
        let seen = Arc::new(AtomicUsize::new(0));
        {
            let seen = Arc::clone(&seen);
            res.callbacks.borrow_mut().on_writable = Some(Box::new(move |offset: u64| {
                seen.store(offset as usize, Ordering::SeqCst);
                true
            }));
        }

        let user_data = Rc::as_ptr(&res.callbacks) as *mut c_void;
        let ok = unsafe { on_writable_trampoline(null_mut(), 1024, user_data) };
        assert!(ok);
        assert_eq!(seen.load(Ordering::SeqCst), 1024);
        assert!(res.callbacks.borrow().on_writable.is_some());

        // Panicking on_writable returns false and drops the handler cleanly.
        let panic_drops = Arc::new(AtomicUsize::new(0));
        {
            let d = DropCounter(Arc::clone(&panic_drops));
            res.callbacks.borrow_mut().on_writable = Some(Box::new(move |_| {
                let _ = &d;
                panic!("boom inside on_writable");
            }));
        }
        let ok = unsafe { on_writable_trampoline(null_mut(), 2048, user_data) };
        assert!(!ok);
        assert_eq!(panic_drops.load(Ordering::SeqCst), 1);
        assert!(res.callbacks.borrow().on_writable.is_none());
    }

    #[test]
    fn on_data_without_on_aborted_keeps_callbacks_alive_until_abort_trampoline() {
        let received = Rc::new(RefCell::new(Vec::<(Vec<u8>, bool)>::new()));
        let data_drops = Arc::new(AtomicUsize::new(0));

        let mut res = HttpResponseStruct::<false>::new(null_mut());
        let weak = Rc::downgrade(&res.callbacks);

        {
            let received = Rc::clone(&received);
            let d = DropCounter(Arc::clone(&data_drops));
            res.callbacks.borrow_mut().on_data = Some(Box::new(move |chunk: &[u8], is_end: bool| {
                let _ = &d;
                received.borrow_mut().push((chunk.to_vec(), is_end));
            }));
        }

        // Mirrors `on_data` calling `ensure_aborted_registered` without any
        // user `on_aborted` callback registered.
        let abort_ptr = res
            .mark_aborted_registered()
            .expect("first registration must transfer one Rc count to uWS");
        assert!(
            res.mark_aborted_registered().is_none(),
            "subsequent registrations must not transfer another Rc count"
        );
        assert_eq!(Rc::strong_count(&res.callbacks), 2);
        assert!(res.callbacks.borrow().on_aborted.is_none());

        let data_ptr = Rc::as_ptr(&res.callbacks) as *mut c_void;

        // Caller drops HttpResponseStruct without calling on_aborted or ending.
        drop(res);

        // ResponseCallbacks must stay alive via uWS's abort Rc count.
        assert_eq!(weak.strong_count(), 1);
        assert_eq!(data_drops.load(Ordering::SeqCst), 0);

        // uWS delivers a body chunk after HttpResponseStruct was dropped.
        let chunk = b"after-drop";
        unsafe {
            on_data_trampoline(
                null_mut(),
                chunk.as_ptr() as *const c_char,
                chunk.len(),
                false,
                data_ptr,
            );
        }
        assert_eq!(*received.borrow(), vec![(b"after-drop".to_vec(), false)]);
        assert_eq!(weak.strong_count(), 1);
        assert_eq!(data_drops.load(Ordering::SeqCst), 0);

        // uWS fires on_abort_trampoline, reclaiming the single Rc count and
        // dropping the on_data closure cleanly with zero leaks / double-frees.
        unsafe {
            on_abort_trampoline(null_mut(), abort_ptr);
        }
        assert_eq!(data_drops.load(Ordering::SeqCst), 1);
        assert_eq!(weak.strong_count(), 0);
        assert!(weak.upgrade().is_none());
    }
}
