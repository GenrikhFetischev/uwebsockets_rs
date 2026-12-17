# Rust wrapper for [uWebSockets](https://github.com/uNetworking/uWebSockets)

## Usage

Add `uwebsockets_rs` to your `Cargo.toml`:

```toml
[dependencies]
uwebsockets_rs = "0.0.11"
```

Native library compilation and linking (`libuv`, `openssl`, `zlib`, and the C++ standard library) are handled automatically by [`libuwebsockets-sys`](https://github.com/GenrikhFetischev/libuwebsockets-sys) — no custom `build.rs` is required in downstream crates.

See the [`libuwebsockets-sys` README](https://github.com/GenrikhFetischev/libuwebsockets-sys#readme) for system prerequisites and build configuration options.

This package is available here - https://crates.io/crates/uwebsockets_rs/versions

