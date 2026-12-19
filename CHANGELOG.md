[0.3.0] - Unreleased
- Added the `alloc` feature and `HeapConnection`, whose receive buffer is a `Vec<u8>`
  that grows as messages need it. `Connection<N, Vec<u8>>` caps it at `N` bytes (never more than
  65535)
- Added the `fmt` feature: `Display` and `core::error::Error` for `WireError`, `SysError`,
  `ProtocolError` and `MessageError`
- `Connection<N>` is unchanged. It is now `Connection<N, R = [u8; N]>`

**BREAKING**
- `Rx<const N>` is now `Rx<B>`.
- `dispatch_pending`, `dispatch_once`, `roundtrip` and `crawl` take another generic parameter
  `R: Buffer`. Calls with explicit generics, like `roundtrip::<1024, _>`, need a `_` more

[0.2.0] - 2026-12-18
- First release on crates.io
- Typed object Ids via Id<I: Interface> and the Interface trait
- Added generator for protocol bindings in [wllib-gen](./wllib-gen)
- Generator is accessible via the `protocol!` macro
- Migrate everything over

[0.1.0]
- No releases made but the version is tagged regardless

[0.3.0]: https://github.com/spaceavenue/wllib/compare/v0.2.0..v0.3.0
[0.2.0]: https://github.com/spaceavenue/wllib/compare/v0.1.0..v0.2.0
