# wllib

A no_std, no alloc, pure Rust client-side Wayland library.

This library was written specifically for my other projects: a bunch of static no_std binaries.
Initially, it used `libc`, but that was cut out in favour of `rustix` and raw syscalls.

Messages are built and parsed in fixed-size buffers. Protocol bindings are generated from the XML
at compile time. The `alloc` feature optionally enables heap allocations.

## Usage

```toml
[dependencies]
wllib = "0.2"
```

The core protocol (`wayland.xml`) is always active. Everything else is feature-gated:

| Feature    | What it unlocks              |
|------------| -----------------------------|
| `stable`   | `wayland-protocols` stable   |
| `staging`  | `wayland-protocols` staging  |
| `unstable` | `wayland-protocols` unstable |
| `wlr`      | the wlroots extensions       |

The last three turn on `stable` too, since they rely on its interfaces.

Two more features (added in 0.3) are off by default:

| Feature | What it does                                                                |
|---------| ----------------------------------------------------------------------------|
| `alloc` | `HeapConnection` with heap allocated send and receive buffers               |
| `fmt`   | `Display` and `core::error::Error` for `WireError` and the errors inside it |

All interfaces live side by side in `wllib::protocols`, no matter which protocol they came from.
So it's `wllib::protocols::xdg_wm_base` and `wllib::protocols::zwlr_layer_shell_v1`.
When a stable and an unstable protocol define the same names, you get the stable one.

### Example

Connect, ask for the registry, and bind what you need. This binds `wl_compositor` and then waits
for events:

```rust
#![no_std]

use wllib::dispatch::{EventHandler, dispatch_once};
use wllib::error::WireError;
use wllib::object::{Id, Interface};
use wllib::protocols::wl_compositor::WlCompositor;
use wllib::protocols::wl_display::Requests as _;
use wllib::protocols::wl_registry::WlRegistry;
use wllib::registry::{GlobalHandler, bind_typed, crawl};
use wllib::transport::{Buffer, Connection, Ctx, Io};
use wllib::wire::Message;

#[derive(Default)]
struct State {
  registry: Option<Id<WlRegistry>>,
  compositor: Option<Id<WlCompositor>>,
}

impl GlobalHandler for State {
  fn on_global<T: Buffer>(
    &mut self,
    cx: &mut Ctx<'_, T>,
    name: u32,
    interface: &str,
    version: u32,
  ) -> Result<(), WireError> {
    if interface == WlCompositor::NAME
      && let Some(registry) = self.registry
    {
      self.compositor = Some(bind_typed(cx, registry, name, version, WlCompositor::VERSION)?.0);
    }
    Ok(())
  }
}

impl EventHandler for State {
  fn handle_event<T: Buffer>(
    &mut self,
    _cx: &mut Ctx<'_, T>,
    _msg: Message<'_>,
  ) -> Result<(), WireError> {
    // match on `msg.header.object_id`, then parse with that interface's `Event::parse`.
    Ok(())
  }
}

pub fn run(socket_path: &str) -> Result<(), WireError> {
  let mut conn: Connection = Connection::from_io(Io::connect(socket_path)?);
  let registry = {
    let mut cx = conn.split().1;
    cx.display().get_registry(&mut cx)?
  };

  let mut state = State {
    registry: Some(registry),
    ..State::default()
  };
  crawl(&mut conn, registry, &mut state)?;

  loop {
    dispatch_once(&mut conn, &mut state)?;
  }
}
```

Requests are implemented as methods on a typed `Id`, through each interface's `Requests` trait.
Import the ones you call, for e.g.: `use wllib::protocols::wl_surface::Requests as _;`.

Events aren't routed for you. Check which object the message is for and use that interface's
`Event`. Opcodes are per interface, so parsing with the wrong one gives you an error or garbage.

Requests don't go out the moment you make them. They're queued in the connection's send buffer and
written together when you call `flush`, or when `dispatch_once`, `roundtrip` or `Connection::fill`
is about to wait for the compositor. If you wait on the socket some other way, for e.g. in your own
`poll` loop, call `conn.flush()` first or your requests will just sit there.

If you want to know that the compositor has processed everything you've sent, use
`dispatch::roundtrip`.

## Bring Your Own Protocols

`protocol!` works on any protocol XML. The path is relative to your crate's `Cargo.toml`:

```rust
mod my_protocols {
  // only needed for interfaces your XML depends on
  use wllib::protocols::wl_surface;

  wllib::protocol!("protocols/my-protocol.xml");
}
```

If the protocol passes file descriptors, add `rustix` to your own dependencies, because the
generated code names its fd types.

## Additional Notes

- Linux only. Pretty self-explanatory.
- A connection has two buffers: `Connection<T, R = T>` queues requests in a `T` and receives into
  an `R`. Both are `[u8; 4096]` by default. `StaticConnection<N, M>` is one way to describe other
  sizes.
- A string or array in a request can be as long as the send buffer. A message that doesn't fit the
  send buffer when you make the request, or the receive buffer when it arrives, returns
  `WireError::MessageTooLarge`. With `alloc`, `HeapConnection` grows its buffers instead, up to
  65535 bytes, which is the largest a Wayland message can be.
- File descriptors you pass to a request are duplicated. You can close your copy afterwards. Up to
  28 can be waiting at once. If one more would not fit, the queue is flushed first.
- For handwritten requests, use `Ctx::send_with` and `wire::Writer` to build it in the send buffer,
  or `Ctx::send` if you already have the bytes.

## Contributing

The XML comes from git submodules, so clone with `--recurse-submodules` (or run
`git submodule update --init`). The generator lives in `wllib-gen/`. See `protocols/README.md` for
how to update the protocol files.

## License

This project is dual-licensed under [MIT](./LICENSE-MIT) or [Apache-2.0](./LICENSE-APACHE).

The XML files under `protocols/` belong to their authors and carry their own notices.
