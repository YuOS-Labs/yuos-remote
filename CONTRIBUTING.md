# Contributing to Yu Remote

## Layout

| Path | Role |
| --- | --- |
| `launcher/` | `yuos-remote`: the app window. Tauri 2 with a React frontend; saved computers, the system keychain, updates, and one session process per open desktop |
| `session/` | `yuos-remote-session`: one remote desktop window, bundled with the launcher as a sidecar |
| `vendor/ironrdp-client/` | IronRDP's client 0.2.0 with `TCP_NODELAY` on direct connections; upstream leaves Nagle's algorithm on, which holds back input and frame acknowledgements on the loopback hop to the SSH tunnel. Also drops an import that the `sound` feature leaves unused |
| `assets/icon.svg` | App icon source |

The launcher starts the session with the connection on the command line and the
password on standard input. What the computer may not use, asked on the first
connection and kept with the computer, comes as `--no-clipboard`, `--no-sound`,
`--no-microphone`, `--no-camera`, `--no-location` and `--no-windows-key`. The
session prints `ssh-host-key <fingerprint>` and
`connected` on standard output and errors on standard error; the launcher pins
the first SSH host key it sees.

## Session window

- **Transport:** a built-in SSH client (russh) forwards each RDP connection
  through a `direct-tcpip` channel to the Yu OS remote desktop service, which
  listens on the computer's loopback address.
- **Protocol:** the IronRDP client library. Yu OS sends small changes as
  lossless Planar bitmaps and larger ones as H.264 over the graphics pipeline;
  OpenH264 decodes them, converting whole pictures to RGB with SIMD in BT.709
  full range.
- **Display:** changed regions are written into a wgpu texture as they arrive
  and presented without waiting for vertical sync. The desktop has the window's
  pixels and the screen's scale, so text is as sharp as in local apps.
- **Input:** keys are sent as PC scancodes derived from the physical key
  position, so layouts work the same on macOS and Windows. The remote pointer
  image becomes the native cursor.
- **Resizing:** a new window size or screen scale reconnects at that size; Yu
  OS keeps the session. On Windows the window keeps its pixels when dragged to
  a screen of another scale.

## Build

Requirements: Rust (stable), Node.js 22, and on Linux the Tauri system
libraries (`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `librsvg2-dev`). Windows
builds need NASM for OpenH264 and aws-lc.

```bash
cargo build --release -p yuos-remote-session
mkdir -p launcher/src-tauri/binaries
cp target/release/yuos-remote-session \
  "launcher/src-tauri/binaries/yuos-remote-session-$(rustc -vV | sed -n 's/host: //p')"
cd launcher && npm ci && npx tauri build --no-bundle
```

The session window also runs on its own:

```bash
echo "$PASSWORD" | target/release/yuos-remote-session --host HOST --user USER --ssh
```

`YUOS_REMOTE_LOG=debug` turns on logging.

## Releases

On pushes to `main` and pull requests, `.github/workflows/build.yml` builds
unsigned macOS (Apple silicon) and Windows installers without update packages.
Pushing a `v*` tag publishes the installers, signed updates and `latest.json`
as a GitHub release. Bump the version in `Cargo.toml`, `launcher/package.json`
and `launcher/src-tauri/tauri.conf.json` first. Installed apps check
`latest.json` and only accept updates signed with the key whose public half
is in `tauri.conf.json`.

The repository owner must complete these steps in GitHub settings before
publishing a release. The workflow cannot configure these settings.

1. Create a `release` environment, add required reviewers and restrict
   deployments to tags matching `v*`.
2. Store the signing key and its password as environment secrets named
   `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
3. Delete any repository secrets with the same names.
