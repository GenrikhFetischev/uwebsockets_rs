# Rust wrapper for [uWebSockets](https://github.com/uNetworking/uWebSockets)

## Migration to 0.1.0 (local candidate)

Borrow HttpRequest only inside its callback. Copy any values needed later.
Socket callbacks receive a mutable borrow. Use ws.handle() to retain a
loop-local handle beyond the callback. Use with_user_data and with_user_data_mut for scoped socket access, and pass
the typed UpgradeContext from the same route. Clone the EventLoopHandle and
handle errors returned by defer. See [HTTP](examples/http.rs) and [WebSocket](examples/ws.rs).
Use matching 0.1.0 bindings. To build without TLS disable defaults and enable
`vendored`. Raw native access requires `native-access`.

## Local checks

Check out uwebsockets_rs and libuwebsockets-sys in sibling directories.
Initialize the native submodules in libuwebsockets-sys. Cargo uses relative
paths to the sibling crates, so local edits are visible immediately.
Run `cargo test` from this directory or `cargo test --workspace --locked`
from the parent workspace. Cargo removes the sibling paths when packaging.

## Usage

Add `uwebsockets_rs` to your `Cargo.toml`:

```toml
[dependencies]
uwebsockets_rs = "0.1.0"
```

Native library compilation and linking (`libuv`, `openssl`, `zlib`, and the C++ standard library) are handled automatically by [`libuwebsockets-sys`](https://github.com/GenrikhFetischev/libuwebsockets-sys) — no custom `build.rs` is required in downstream crates.

See the [`libuwebsockets-sys` README](https://github.com/GenrikhFetischev/libuwebsockets-sys#readme) for system prerequisites and build configuration options.

This package is available here - https://crates.io/crates/uwebsockets_rs/versions

