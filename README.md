# Yu Remote

Low-latency remote desktop client for Yu OS computers, for Windows and macOS.

Yu OS serves its desktop over RDP (`yuos-remote-desktop`, listening on the
computer's loopback address). Yu Remote signs in over SSH, tunnels the RDP
connection through it and shows the desktop in a native window.

## Layout

| Path | Role |
| --- | --- |
| `session/` | `yuos-remote-session`: one remote desktop window. IronRDP client, OpenH264 decoding, wgpu presentation, keyboard and mouse |
| `launcher/` | `yuos-remote`: Tauri + React app with the saved computers. Passwords stay in the system keychain; the first SSH host key of a computer is pinned |

## Latency

- Small changes arrive as lossless Planar bitmaps and larger ones as H.264
  (Yu OS chooses per frame). Pictures are decoded and converted to RGB with SIMD.
- Every change is written into a GPU texture as it arrives and presented
  without waiting for vertical sync.
- The remote pointer image becomes the native cursor, so pointer motion is
  local.
- Keys are sent as PC scancodes from the physical key position on every
  platform.

## Session window

```bash
cargo build --release -p yuos-remote-session
echo "$PASSWORD" | target/release/yuos-remote-session --host HOST --user USER --ssh
```

`--ssh-host-key SHA256:…` pins the SSH host key printed by an earlier session.
Ctrl+Alt+Enter toggles full screen.

## Launcher

```bash
cd launcher && npm ci
cargo build --release -p yuos-remote-session
mkdir -p src-tauri/binaries
cp ../target/release/yuos-remote-session src-tauri/binaries/yuos-remote-session-$(rustc -vV | sed -n 's/host: //p')
npx tauri build
```

`.github/workflows/build.yml` builds the macOS (Apple silicon) and Windows
installers.
