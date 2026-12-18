use std::ffi::NulError;
use std::fmt;
use std::str::Utf8Error;

/// Typed errors returned by `uwebsockets_rs`.
#[derive(Debug)]
#[non_exhaustive]
pub enum UwsError {
    /// A null pointer was returned by or passed to the underlying C API.
    NullPointer,
    /// A string slice from the C API was not valid UTF-8.
    InvalidUtf8(Utf8Error),
    /// A Rust string passed to the C API contained an interior NUL byte.
    InteriorNul(NulError),
    /// A thread-affine uWebSockets operation was called from a non-loop thread.
    WrongThread,
    BorrowConflict,
    InvalidLength,
    InvalidUpgrade,
    LoopClosed,
    Closed,
    /// A Rust callback invoked across an `extern "C"` boundary panicked.
    CallbackPanicked,
    /// A required HTTP header was missing from the request.
    MissingHeader(&'static str),
    /// An unrecognized WebSocket `SendStatus` value was returned by uWebSockets.
    UnknownSendStatus(u32),
    /// An unrecognized WebSocket `Opcode` value was returned by uWebSockets.
    UnknownOpcode(u32),
    /// Creating the underlying uWebSockets application failed.
    AppCreationFailed,
}

impl fmt::Display for UwsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullPointer => write!(f, "unexpected null pointer from uWebSockets"),
            Self::InvalidUtf8(err) => write!(f, "invalid UTF-8 from uWebSockets: {err}"),
            Self::InteriorNul(err) => write!(f, "string contains interior NUL byte: {err}"),
            Self::BorrowConflict => write!(f, "socket data already borrowed"),
            Self::InvalidLength => write!(f, "inconsistent HTTP response length"),
            Self::InvalidUpgrade => write!(f, "invalid WebSocket upgrade context or nonce"),
            Self::LoopClosed => write!(f, "event loop closed"),
            Self::Closed => write!(f, "native handle closed"),
            Self::WrongThread => {
                write!(
                    f,
                    "uWebSockets operation called outside the event loop thread"
                )
            }
            Self::CallbackPanicked => write!(f, "uWebSockets callback panicked"),
            Self::MissingHeader(name) => write!(f, "missing required HTTP header: {name}"),
            Self::UnknownSendStatus(value) => {
                write!(f, "unknown WebSocket send status from uWebSockets: {value}")
            }
            Self::UnknownOpcode(value) => {
                write!(f, "unknown WebSocket opcode from uWebSockets: {value}")
            }
            Self::AppCreationFailed => write!(f, "failed to create uWebSockets application"),
        }
    }
}

impl std::error::Error for UwsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidUtf8(err) => Some(err),
            Self::InteriorNul(err) => Some(err),
            Self::NullPointer
            | Self::BorrowConflict
            | Self::InvalidLength
            | Self::InvalidUpgrade
            | Self::LoopClosed
            | Self::Closed
            | Self::WrongThread
            | Self::CallbackPanicked
            | Self::MissingHeader(_)
            | Self::UnknownSendStatus(_)
            | Self::UnknownOpcode(_)
            | Self::AppCreationFailed => None,
        }
    }
}

impl From<Utf8Error> for UwsError {
    fn from(err: Utf8Error) -> Self {
        Self::InvalidUtf8(err)
    }
}

impl From<NulError> for UwsError {
    fn from(err: NulError) -> Self {
        Self::InteriorNul(err)
    }
}
