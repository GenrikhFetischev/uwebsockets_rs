use std::ffi::{c_char, c_void};
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null;

use libuwebsockets_sys::{
    uws_req_for_each_header, uws_req_get_case_sensitive_method, uws_req_get_full_url,
    uws_req_get_header, uws_req_get_method, uws_req_get_parameter, uws_req_get_query,
    uws_req_get_url, uws_req_get_yield, uws_req_is_ancient, uws_req_set_yield, uws_req_t,
};

use crate::utils::{read_buf_from_ptr, read_bytes_from, read_str_from};
use crate::UwsError;

pub type HeaderEntry<'a> = (Result<&'a str, UwsError>, Result<&'a str, UwsError>);

/// Thread-affine handle to an incoming HTTP request.
///
/// `HttpRequest` is `!Send` and `!Sync` and is only valid on the event-loop
/// thread during the synchronous request callback.
///
/// ```compile_fail,E0277
/// fn assert_send<T: Send>() {}
/// assert_send::<uwebsockets_rs::http_request::HttpRequest>();
/// ```
///
/// ```compile_fail,E0277
/// fn assert_sync<T: Sync>() {}
/// assert_sync::<uwebsockets_rs::http_request::HttpRequest>();
/// ```
/// ```compile_fail
/// use uwebsockets_rs::{app::App, http_request::HttpRequest};
/// fn escape(app: &mut App) {
///     app.get("/", |_, req| { let _: HttpRequest<'static> = req; });
/// }
/// ```
pub struct HttpRequest<'req> {
    scope: PhantomData<&'req uws_req_t>,
    pub(crate) native: *mut uws_req_t,
}

impl HttpRequest<'_> {
    pub(crate) fn new(native: *mut uws_req_t) -> Self {
        HttpRequest {
            native,
            scope: PhantomData,
        }
    }
}

#[cfg(feature = "native-access")]
impl HttpRequest<'_> {
    pub fn get_native(&self) -> *mut uws_req_t {
        self.native
    }
}

impl HttpRequest<'_> {
    pub fn get_full_url(&self) -> Result<&str, UwsError> {
        unsafe { read_str_from(self, self.native, uws_req_get_full_url) }
    }

    pub fn get_full_url_bytes(&self) -> &[u8] {
        unsafe { read_bytes_from(self, self.native, uws_req_get_full_url) }
    }

    pub fn get_url(&self) -> Result<&str, UwsError> {
        unsafe { read_str_from(self, self.native, uws_req_get_url) }
    }

    pub fn get_url_bytes(&self) -> &[u8] {
        unsafe { read_bytes_from(self, self.native, uws_req_get_url) }
    }

    pub fn get_method(&self) -> Result<&str, UwsError> {
        unsafe { read_str_from(self, self.native, uws_req_get_method) }
    }

    pub fn get_method_bytes(&self) -> &[u8] {
        unsafe { read_bytes_from(self, self.native, uws_req_get_method) }
    }

    pub fn get_case_sensitive_method(&self) -> Result<&str, UwsError> {
        unsafe { read_str_from(self, self.native, uws_req_get_case_sensitive_method) }
    }

    pub fn get_case_sensitive_method_bytes(&self) -> &[u8] {
        unsafe { read_bytes_from(self, self.native, uws_req_get_case_sensitive_method) }
    }

    pub fn get_query_bytes(&self, key: &str) -> Option<&[u8]> {
        let key_ptr = key.as_ptr() as *const c_char;
        let key_len = key.len();
        let mut buf: *const c_char = null();

        let len = unsafe { uws_req_get_query(self.native, key_ptr, key_len, &mut buf) };

        if buf.is_null() {
            return None;
        }
        Some(unsafe { read_buf_from_ptr(buf, len) })
    }

    pub fn get_query(&self, key: &str) -> Option<Result<&str, UwsError>> {
        self.get_query_bytes(key)
            .map(|bytes| std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8))
    }

    pub fn is_ancient(&self) -> bool {
        unsafe { uws_req_is_ancient(self.native) }
    }

    pub fn get_yield(&self) -> bool {
        unsafe { uws_req_get_yield(self.native) }
    }

    pub fn set_yield(&self, yield_opt: bool) {
        unsafe { uws_req_set_yield(self.native, yield_opt) }
    }

    pub fn get_header_bytes(&self, header_key: &str) -> Option<&[u8]> {
        let header_key_ptr = header_key.as_ptr() as *const c_char;
        let header_len = header_key.len();
        let mut buf: *const c_char = null();
        let len = unsafe { uws_req_get_header(self.native, header_key_ptr, header_len, &mut buf) };

        if buf.is_null() {
            return None;
        }
        Some(unsafe { read_buf_from_ptr(buf, len) })
    }

    pub fn get_header(&self, header_key: &str) -> Option<Result<&str, UwsError>> {
        self.get_header_bytes(header_key)
            .map(|bytes| std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8))
    }

    pub fn get_parameter_bytes(&self, index: u16) -> Option<&[u8]> {
        let mut buf: *const c_char = null();
        let len = unsafe { uws_req_get_parameter(self.native, index, &mut buf) };
        if buf.is_null() {
            return None;
        }

        Some(unsafe { read_buf_from_ptr(buf, len) })
    }

    pub fn get_parameter(&self, index: u16) -> Option<Result<&str, UwsError>> {
        self.get_parameter_bytes(index)
            .map(|bytes| std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8))
    }

    pub fn for_each_header_bytes<'a, F>(&'a self, f: F)
    where
        F: FnMut(&'a [u8], &'a [u8]),
    {
        struct Context<'a, F> {
            callback: F,
            panicked: bool,
            _marker: PhantomData<&'a HttpRequest<'a>>,
        }

        unsafe extern "C" fn header_iterator<'a, F>(
            header_name: *const c_char,
            header_name_size: usize,
            header_value: *const c_char,
            header_value_size: usize,
            user_data: *mut c_void,
        ) where
            F: FnMut(&'a [u8], &'a [u8]),
        {
            if user_data.is_null() {
                return;
            }
            let ctx = &mut *(user_data as *mut Context<'a, F>);
            if ctx.panicked {
                return;
            }
            let name = read_buf_from_ptr::<'a>(header_name, header_name_size);
            let value = read_buf_from_ptr::<'a>(header_value, header_value_size);
            if catch_unwind(AssertUnwindSafe(|| {
                (ctx.callback)(name, value);
            }))
            .is_err()
            {
                ctx.panicked = true;
                tracing::error!("[uwebsockets_rs] panic inside HTTP header_iterator callback");
            }
        }

        let mut ctx = Context {
            callback: f,
            panicked: false,
            _marker: PhantomData,
        };
        unsafe {
            uws_req_for_each_header(
                self.native,
                Some(header_iterator::<'a, F>),
                (&mut ctx as *mut Context<'a, F>).cast::<c_void>(),
            );
        }
    }

    pub fn headers_bytes(&self) -> Vec<(&[u8], &[u8])> {
        let mut headers = Vec::new();
        self.for_each_header_bytes(|name, value| {
            headers.push((name, value));
        });
        headers
    }

    pub fn get_headers(&self) -> Vec<HeaderEntry<'_>> {
        let mut headers = Vec::new();
        self.for_each_header_bytes(|name, value| {
            let name = std::str::from_utf8(name).map_err(UwsError::InvalidUtf8);
            let value = std::str::from_utf8(value).map_err(UwsError::InvalidUtf8);
            headers.push((name, value));
        });
        headers
    }
}
