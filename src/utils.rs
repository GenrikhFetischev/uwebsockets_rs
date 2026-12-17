use std::ffi::{c_char, c_int};
use std::ptr::null;
use std::slice::from_raw_parts;

use crate::UwsError;

/// Calls a C reader function returning a pointer/length pair and borrows the
/// resulting byte slice with a lifetime tied to `_owner`.
///
/// Returns `&[]` when the C function sets the output pointer to null or
/// returns length `0`.
///
/// # Safety
/// - `native` must be valid for the call to `reader`.
/// - If `reader` returns a non-null pointer with non-zero length, the returned
///   buffer must remain valid and immutable for at least lifetime `'a`.
pub(crate) unsafe fn read_bytes_from<O, T>(
    _owner: &O,
    native: *mut T,
    reader: unsafe extern "C" fn(*mut T, *mut *const c_char) -> usize,
) -> &[u8] {
    let mut buf: *const c_char = null();
    let size = reader(native, &mut buf);
    read_buf_from_ptr(buf, size)
}

/// Calls a C reader function returning a pointer/length pair and decodes the
/// bytes as UTF-8 with a lifetime tied to `owner`.
///
/// # Safety
/// Same safety preconditions as [`read_bytes_from`].
pub(crate) unsafe fn read_str_from<O, T>(
    owner: &O,
    native: *mut T,
    reader: unsafe extern "C" fn(*mut T, *mut *const c_char) -> usize,
) -> Result<&str, UwsError> {
    let bytes = read_bytes_from(owner, native, reader);
    std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8)
}

/// Calls an SSL-parameterized C reader function returning a pointer/length pair
/// and borrows the resulting byte slice with a lifetime tied to `_owner`.
///
/// Returns `&[]` when the C function sets the output pointer to null or
/// returns length `0`.
///
/// # Safety
/// - `native` must be valid for the call to `reader` with the given `SSL` flag.
/// - If `reader` returns a non-null pointer with non-zero length, the returned
///   buffer must remain valid and immutable for at least the lifetime of `_owner`.
pub(crate) unsafe fn read_bytes_from_with_ssl<const SSL: bool, O, T>(
    _owner: &O,
    native: *mut T,
    reader: unsafe extern "C" fn(ssl: c_int, *mut T, *mut *const c_char) -> usize,
) -> &[u8] {
    let mut buf: *const c_char = null();
    let size = reader(SSL as c_int, native, &mut buf);
    read_buf_from_ptr(buf, size)
}

/// Calls an SSL-parameterized C reader function returning a pointer/length pair
/// and decodes the bytes as UTF-8 with a lifetime tied to `owner`.
///
/// # Safety
/// Same safety preconditions as [`read_bytes_from_with_ssl`].
pub(crate) unsafe fn read_str_from_with_ssl<const SSL: bool, O, T>(
    owner: &O,
    native: *mut T,
    reader: unsafe extern "C" fn(ssl: c_int, *mut T, *mut *const c_char) -> usize,
) -> Result<&str, UwsError> {
    let bytes = read_bytes_from_with_ssl::<SSL, O, T>(owner, native, reader);
    std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8)
}

/// Reads a byte slice from a raw C pointer and length.
///
/// Returns `&[]` when `ptr.is_null() || len == 0`, preventing
/// `std::slice::from_raw_parts` undefined behavior on null pointers.
///
/// # Safety
/// When `!ptr.is_null() && len > 0`, `ptr` must point to `len` readable,
/// initialized bytes that remain valid and immutable for lifetime `'a`.
pub(crate) unsafe fn read_buf_from_ptr<'a>(ptr: *const c_char, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        return &[];
    }
    from_raw_parts(ptr as *const u8, len)
}

/// Reads a UTF-8 string slice from a raw C pointer and length.
///
/// Returns `Ok("")` when `ptr.is_null() || len == 0`, and
/// `Err(UwsError::InvalidUtf8(_))` if the bytes are not valid UTF-8.
///
/// # Safety
/// When `!ptr.is_null() && len > 0`, `ptr` must point to `len` readable,
/// initialized bytes that remain valid and immutable for lifetime `'a`.
pub(crate) unsafe fn read_str_from_ptr<'a>(
    ptr: *const c_char,
    len: usize,
) -> Result<&'a str, UwsError> {
    let bytes = read_buf_from_ptr(ptr, len);
    std::str::from_utf8(bytes).map_err(UwsError::InvalidUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null;

    #[test]
    fn null_pointer_with_zero_len_returns_empty() {
        let bytes = unsafe { read_buf_from_ptr(null(), 0) };
        assert_eq!(bytes, b"");

        let s = unsafe { read_str_from_ptr(null(), 0) };
        assert_eq!(s.unwrap(), "");
    }

    #[test]
    fn null_pointer_with_nonzero_len_returns_empty_without_ub() {
        let bytes = unsafe { read_buf_from_ptr(null(), 42) };
        assert_eq!(bytes, b"");

        let s = unsafe { read_str_from_ptr(null(), 42) };
        assert_eq!(s.unwrap(), "");
    }

    #[test]
    fn non_null_empty_slice_returns_empty() {
        let data = b"non-empty backing";
        let ptr = data.as_ptr() as *const c_char;

        let bytes = unsafe { read_buf_from_ptr(ptr, 0) };
        assert_eq!(bytes, b"");

        let s = unsafe { read_str_from_ptr(ptr, 0) };
        assert_eq!(s.unwrap(), "");
    }

    #[test]
    fn valid_ascii_and_multibyte_utf8() {
        let ascii = b"hello world 123";
        let bytes = unsafe { read_buf_from_ptr(ascii.as_ptr() as *const c_char, ascii.len()) };
        assert_eq!(bytes, ascii);
        let s = unsafe { read_str_from_ptr(ascii.as_ptr() as *const c_char, ascii.len()) };
        assert_eq!(s.unwrap(), "hello world 123");

        let utf8 = "привет 🌍 日本語".as_bytes();
        let bytes = unsafe { read_buf_from_ptr(utf8.as_ptr() as *const c_char, utf8.len()) };
        assert_eq!(bytes, utf8);
        let s = unsafe { read_str_from_ptr(utf8.as_ptr() as *const c_char, utf8.len()) };
        assert_eq!(s.unwrap(), "привет 🌍 日本語");
    }

    #[test]
    fn invalid_utf8_at_start_returns_err_without_underflow() {
        // Previously `valid_len = 0, invalid_len = 4` caused `valid_len - invalid_len` underflow.
        let bad: &[u8] = &[0xFF, b'a', b'b', b'c'];
        let res = unsafe { read_str_from_ptr(bad.as_ptr() as *const c_char, bad.len()) };
        match res {
            Err(UwsError::InvalidUtf8(err)) => assert_eq!(err.valid_up_to(), 0),
            other => panic!("expected InvalidUtf8 at index 0, got {other:?}"),
        }
    }

    #[test]
    fn invalid_utf8_in_middle_returns_err_without_underflow() {
        let bad: &[u8] = &[b'a', 0xFF, b'b', b'c', b'd'];
        let res = unsafe { read_str_from_ptr(bad.as_ptr() as *const c_char, bad.len()) };
        match res {
            Err(UwsError::InvalidUtf8(err)) => assert_eq!(err.valid_up_to(), 1),
            other => panic!("expected InvalidUtf8 at index 1, got {other:?}"),
        }
    }

    #[test]
    fn invalid_utf8_at_end_returns_err_without_underflow() {
        // Truncated 3-byte UTF-8 sequence at the end.
        let bad: &[u8] = &[b'h', b'i', 0xE2, 0x82];
        let res = unsafe { read_str_from_ptr(bad.as_ptr() as *const c_char, bad.len()) };
        match res {
            Err(UwsError::InvalidUtf8(err)) => assert_eq!(err.valid_up_to(), 2),
            other => panic!("expected InvalidUtf8 at index 2, got {other:?}"),
        }
    }

    #[test]
    fn lifetime_bound_readers_handle_valid_null_and_invalid_utf8() {
        struct DummyNative {
            data: &'static [u8],
            return_null: bool,
        }

        unsafe extern "C" fn read_dummy(
            native: *mut DummyNative,
            out: *mut *const c_char,
        ) -> usize {
            let dummy = &*native;
            if dummy.return_null {
                *out = null();
                dummy.data.len()
            } else {
                *out = dummy.data.as_ptr() as *const c_char;
                dummy.data.len()
            }
        }

        unsafe extern "C" fn read_dummy_ssl(
            _ssl: c_int,
            native: *mut DummyNative,
            out: *mut *const c_char,
        ) -> usize {
            read_dummy(native, out)
        }

        let owner = ();
        let mut valid = DummyNative {
            data: b"127.0.0.1",
            return_null: false,
        };
        assert_eq!(
            unsafe { read_bytes_from(&owner, &mut valid, read_dummy) },
            b"127.0.0.1"
        );
        assert_eq!(
            unsafe { read_str_from(&owner, &mut valid, read_dummy) }.unwrap(),
            "127.0.0.1"
        );
        assert_eq!(
            unsafe { read_bytes_from_with_ssl::<false, _, _>(&owner, &mut valid, read_dummy_ssl) },
            b"127.0.0.1"
        );
        assert_eq!(
            unsafe { read_str_from_with_ssl::<true, _, _>(&owner, &mut valid, read_dummy_ssl) }
                .unwrap(),
            "127.0.0.1"
        );

        let mut null_native = DummyNative {
            data: b"ignored",
            return_null: true,
        };
        assert_eq!(
            unsafe { read_bytes_from(&owner, &mut null_native, read_dummy) },
            b""
        );
        assert_eq!(
            unsafe { read_str_from(&owner, &mut null_native, read_dummy) }.unwrap(),
            ""
        );

        let mut invalid = DummyNative {
            data: &[0xC0, 0xAF],
            return_null: false,
        };
        assert!(matches!(
            unsafe { read_str_from_with_ssl::<false, _, _>(&owner, &mut invalid, read_dummy_ssl) },
            Err(UwsError::InvalidUtf8(_))
        ));
    }
}
