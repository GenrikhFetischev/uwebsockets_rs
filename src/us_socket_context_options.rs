use std::ffi::CString;

use libuwebsockets_sys::us_socket_context_options_t;

use crate::error::UwsError;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct UsSocketContextOptions {
    pub key_file_name: Option<String>,
    pub cert_file_name: Option<String>,
    pub passphrase: Option<String>,
    pub dh_params_file_name: Option<String>,
    pub ca_file_name: Option<String>,
    pub ssl_ciphers: Option<String>,
    pub ssl_prefer_low_memory_usage: Option<bool>,
}

pub struct UsSocketContextOptionsCRepr {
    pub key_file_name: Option<CString>,
    pub cert_file_name: Option<CString>,
    pub passphrase: Option<CString>,
    pub dh_params_file_name: Option<CString>,
    pub ca_file_name: Option<CString>,
    pub ssl_ciphers: Option<CString>,
    pub ssl_prefer_low_memory_usage: Option<bool>,
}

impl TryFrom<UsSocketContextOptions> for UsSocketContextOptionsCRepr {
    type Error = UwsError;

    fn try_from(ctx_options: UsSocketContextOptions) -> Result<Self, Self::Error> {
        let key_file_name = ctx_options.key_file_name.map(CString::new).transpose()?;
        let cert_file_name = ctx_options.cert_file_name.map(CString::new).transpose()?;
        let passphrase = ctx_options.passphrase.map(CString::new).transpose()?;
        let dh_params_file_name = ctx_options
            .dh_params_file_name
            .map(CString::new)
            .transpose()?;
        let ca_file_name = ctx_options.ca_file_name.map(CString::new).transpose()?;
        let ssl_ciphers = ctx_options.ssl_ciphers.map(CString::new).transpose()?;

        Ok(UsSocketContextOptionsCRepr {
            key_file_name,
            cert_file_name,
            passphrase,
            dh_params_file_name,
            ca_file_name,
            ssl_ciphers,
            ssl_prefer_low_memory_usage: ctx_options.ssl_prefer_low_memory_usage,
        })
    }
}

impl UsSocketContextOptionsCRepr {
    pub fn to_ffi(&self) -> us_socket_context_options_t {
        us_socket_context_options_t {
            key_file_name: self
                .key_file_name
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            cert_file_name: self
                .cert_file_name
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            passphrase: self
                .passphrase
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            dh_params_file_name: self
                .dh_params_file_name
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            ca_file_name: self
                .ca_file_name
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            ssl_ciphers: self
                .ssl_ciphers
                .as_ref()
                .map(|val| val.as_ptr())
                .unwrap_or(std::ptr::null()),
            ssl_prefer_low_memory_usage: self
                .ssl_prefer_low_memory_usage
                .map(|val| if val { 1 } else { 0 })
                .unwrap_or(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_convert_to_null_ffi_pointers() {
        let options = UsSocketContextOptions::default();
        assert_eq!(options.key_file_name, None);
        assert_eq!(options.cert_file_name, None);
        assert_eq!(options.passphrase, None);
        assert_eq!(options.dh_params_file_name, None);
        assert_eq!(options.ca_file_name, None);
        assert_eq!(options.ssl_ciphers, None);
        assert_eq!(options.ssl_prefer_low_memory_usage, None);

        let c_repr =
            UsSocketContextOptionsCRepr::try_from(options).expect("default should convert");
        let ffi = c_repr.to_ffi();
        assert!(ffi.key_file_name.is_null());
        assert!(ffi.cert_file_name.is_null());
        assert!(ffi.passphrase.is_null());
        assert!(ffi.dh_params_file_name.is_null());
        assert!(ffi.ca_file_name.is_null());
        assert!(ffi.ssl_ciphers.is_null());
        assert_eq!(ffi.ssl_prefer_low_memory_usage, 0);
    }

    #[test]
    fn dynamic_runtime_strings_convert_without_static_lifetime() {
        let dir = String::from("/etc/certs");
        let options = UsSocketContextOptions {
            key_file_name: Some(format!("{dir}/server.key")),
            cert_file_name: Some(format!("{dir}/server.crt")),
            passphrase: Some(String::from("secret")),
            dh_params_file_name: Some(format!("{dir}/dh.pem")),
            ca_file_name: Some(format!("{dir}/ca.crt")),
            ssl_ciphers: Some(String::from("TLS_AES_256_GCM_SHA384")),
            ssl_prefer_low_memory_usage: Some(true),
        };

        let c_repr = UsSocketContextOptionsCRepr::try_from(options)
            .expect("dynamic strings without interior NUL should convert");
        let ffi = c_repr.to_ffi();
        assert!(!ffi.key_file_name.is_null());
        assert!(!ffi.cert_file_name.is_null());
        assert!(!ffi.passphrase.is_null());
        assert!(!ffi.dh_params_file_name.is_null());
        assert!(!ffi.ca_file_name.is_null());
        assert!(!ffi.ssl_ciphers.is_null());
        assert_eq!(ffi.ssl_prefer_low_memory_usage, 1);
    }

    #[test]
    fn interior_nul_returns_typed_error() {
        let options = UsSocketContextOptions {
            key_file_name: Some(String::from("bad\0key.pem")),
            ..Default::default()
        };

        let err = UsSocketContextOptionsCRepr::try_from(options)
            .err()
            .expect("interior NUL should return Err");
        assert!(matches!(err, UwsError::InteriorNul(_)));
    }
}
