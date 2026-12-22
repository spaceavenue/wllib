[0.4.0] - 2026-12-22
**BREAKING**
- `Ctx<'a, B>` is now back to being `Ctx<'a>`. Everything changed with it in the previous release
  is now back to how it was pre-0.3.0

[0.3.0] - 2026-12-21
- Requests are queued in a send buffer and written together, on `flush` or when `fill` (and
  therefore,`dispatch_once` and `roundtrip`) is about to wait for the compositor. Added
  `Connection::flush` and `Ctx::flush`.
- Strings and arrays in requests are no longer capped at 260 bytes. They can be as long as the send
  buffer. Generated requests reserve exactly the size of their message. Added `Ctx::send_with` and
  `Connection::send_with` to build a message in place.
- File descriptors passed to a request are duplicated. A caller can close theirs right away.
- Added the `alloc` feature and `HeapConnection`. Its buffers are `Vec<u8>`s that grow as messages
  need them, up to 65535 bytes.
- Added the `fmt` feature. It enables nicer formatting for `WireError`, `SysError`, `ProtocolError`
  and `MessageError`.
- `Connection` is now `Connection<T, R = T>`: `T` is the send buffer and `R` the receive buffer,
  both `[u8; 4096]` by default. Added `StaticConnection<N, M>` for sized arrays.
- Added `wire::padding`.

**BREAKING**
- `Connection<const N>` is gone. `StaticConnection<N, N>` best represents it now. `Rx<const N>`
  is `Rx<B>`.
- Requests are queued. A program that waits on the socket itself, in its own `poll` loopfor
  example, must call `flush` first.
- `Ctx<'a>` becomes `Ctx<'a, B>`. Everything that takes one is generic over the buffer. This
  includes: the generated request methods, `Event::parse`, `registry::bind` and `bind_typed`, and
  the `handle_event` and `on_global` methods.
- `Ctx::send` and `Connection::send` take `&mut self`, and so does `registry::bind`.
- `dispatch_pending`, `dispatch_once`, `roundtrip` and `crawl` take two buffer parameters
  `T, R: Buffer`. Calls with explicit generics, like `roundtrip::<1024, _>`, need to change.
- `Writer<const N>` is `Writer<'a>`, built over a slice you give it: `Writer::new(buf, object_id,
  opcode)`. `finish` returns how many bytes it wrote instead of the slice.
- `WireError::MessageTooLarge` is also returned for a request that doesn't fit the send buffer.

[0.2.0] - 2026-12-18
- First release on crates.io
- Typed object Ids via Id<I: Interface> and the Interface trait
- Added generator for protocol bindings in [wllib-gen](./wllib-gen)
- Generator is accessible via the `protocol!` macro
- Migrate everything over

[0.1.0]
- No releases made but the version is tagged regardless

[0.4.0]: https://github.com/spaceavenue/wllib/compare/v0.3.0..v0.4.0
[0.3.0]: https://github.com/spaceavenue/wllib/compare/v0.2.0..v0.3.0
[0.2.0]: https://github.com/spaceavenue/wllib/compare/v0.1.0..v0.2.0
