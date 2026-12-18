# Protocol XML

This directory contains the Wayland protocol XML definitions that `wllib`,
through the generator and `protocol!` macro in `wllib-gen`, generates its
bindings from.

## Protocol Sources

### Core

- What: Core protocol copied verbatim from `protocol/wayland.xml`
- From: https://gitlab.freedesktop.org/wayland/wayland
- Path: `./wayland.xml`
- Version: tag `1.26.0`

### Other

- What: Official protocols, as a git submodule.
- From: https://gitlab.freedesktop.org/wayland/wayland-protocols
- Path: `wayland-protocols/`
- Version: tag `1.50`

### Wlr Extensions

- What: wlr (wlroots) extensions, as a git submodule. Many of these are  
  deprecated and have updated versions in the official protocols.
- From: as a git submodule: https://gitlab.freedesktop.org/wlroots/wlr-protocols
- Path: `wlr-protocols/`
- Version: `1106a4a` (master)

`wayland.xml` is committed because `wllib` itself is built from it and so has
to build without the submodules. Use `git submodule --init` to checkout the
other protocols.

Not provided(for now): Third-party protocols and `wayland-protocols-experimental`.

## Updating

### Core

Copy `protocol/wayland.xml` from the new wayland release over it.

### Submodules

```
git -C protocols/wayland-protocols fetch --tags
git -C protocols/wayland-protocols checkout <tag>
  
git add protocols/wayland-protocols
git add protocols/wlr-protocols
```

Update the version above to match. The commit becomes the updated version.

