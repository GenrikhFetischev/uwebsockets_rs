# Rust wrapper for [uWebSockets](https://github.com/uNetworking/uWebSockets)

[uWS Rust guide](https://genrikhfetischev.github.io/async_uws/) · [Callback tutorial](https://genrikhfetischev.github.io/async_uws/sync.html) · [Build options](https://genrikhfetischev.github.io/async_uws/native.html) · [API reference](https://docs.rs/uwebsockets_rs/0.2.0/)

## Migration to 0.2.0

Upgrade both wrappers and any direct `libuwebsockets-sys` dependency to
0.2.0 together. High-level handlers keep their signatures. Rebuild native
consumers and reinstall system libraries with matching ABI 2 headers and TLS mode.

## Migration to 0.1.0

Borrow HttpRequest only inside its callback. Copy any values needed later.
Socket callbacks receive a mutable borrow. Use ws.handle() to retain a
loop-local handle beyond the callback. Use with_user_data and with_user_data_mut for scoped socket access, and pass
the typed UpgradeContext from the same route. Clone the EventLoopHandle and
handle errors returned by defer. See [HTTP](examples/http.rs) and [WebSocket](examples/ws.rs).
Use matching 0.1.0 bindings. To build without TLS disable defaults and enable
`vendored`. Raw native access requires `native-access`.

## Local checks

Run `cargo test --locked` to test the dependency revisions in Cargo.lock.

## Usage

Add `uwebsockets_rs` to your `Cargo.toml`:

```toml
[dependencies]
uwebsockets_rs = "0.2.0"
```

## Building without system libuv, zlib or OpenSSL

```toml
[dependencies]
uwebsockets_rs = { version = "0.2.1", features = ["bundled"] }
```

`bundled` builds all three libraries from source and enables TLS. You still
need C11 and C++17 compilers, libclang, Perl and Make. To bundle individual
libraries, select `bundled-libuv`, `bundled-zlib` or `bundled-openssl`.
Each enables `vendored`, and `bundled-openssl` also enables `tls`. For a
plain HTTP build, disable default features and select `bundled-libuv` and
`bundled-zlib`. The default build uses system libraries.

## Default build

Native library compilation and linking (`libuv`, `openssl`, `zlib`, and the C++ standard library) are handled automatically by [`libuwebsockets-sys`](https://github.com/GenrikhFetischev/libuwebsockets-sys) — no custom `build.rs` is required in downstream crates.

See the [`libuwebsockets-sys` README](https://github.com/GenrikhFetischev/libuwebsockets-sys#readme) for system prerequisites and build configuration options.

This package is available here - https://crates.io/crates/uwebsockets_rs/versions

