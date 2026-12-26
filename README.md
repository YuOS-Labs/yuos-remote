# Yu Remote

<p align="center">
  <img src="assets/icon.svg" alt="" width="128">
</p>

<p align="center"><strong>Your Yu OS desktop, from anywhere.</strong></p>

<p align="center">
  <a href="https://github.com/YuOS-Labs/yuos-remote/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/YuOS-Labs/yuos-remote?style=flat-square"></a>
  <a href="https://github.com/YuOS-Labs/yuos-remote/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/YuOS-Labs/yuos-remote/build.yml?branch=main&style=flat-square"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-Apache--2.0-D22128?style=flat-square"></a>
</p>

<p align="center">
  <img src="docs/screenshot.png" alt="Yu Remote with three saved Yu OS computers" width="760">
</p>

Yu Remote opens the desktop of your [Yu OS](https://github.com/YuOS-Labs/Yu-OS)
computers — a cloud machine, a workstation at home, a computer in the lab — in
a window on your Mac or PC, and makes it feel like it is right in front of you.

## Download

| Platform | |
| --- | --- |
| macOS 11 or later, Apple silicon | [Download for Mac](https://github.com/YuOS-Labs/yuos-remote/releases/latest) (`.dmg`) |
| Windows 10 or 11, 64-bit | [Download for Windows](https://github.com/YuOS-Labs/yuos-remote/releases/latest) (`-setup.exe`) |

Yu Remote keeps itself up to date. When a new version is out, an **Update**
button appears in the top-right corner of the app.

## Get started

1. **On your Yu OS computer**, make sure your account has a password. Remote
   desktop is part of the Yu OS desktop and is on by default. Cloud machines
   that were set up with an SSH key only can add a password with
   `sudo passwd <account>`.
2. **In Yu Remote**, choose **Add computer** and enter:
   - **Address** — the computer's IP address or host name, the one you would
     use in `ssh account@address`
   - **Account** and **Password** — your account on that computer
3. **Click the computer** to open its desktop.

The first time you connect to a computer over SSH, Yu Remote shows its host
key fingerprint. Run this command in a trusted terminal on the Yu OS computer.

```sh
for key in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -lf "$key"; done
```

Choose **Trust and connect** only if the complete `SHA256:…` fingerprint
matches one of the lines exactly. Otherwise, choose **Cancel**. Yu Remote
saves the verified fingerprint and checks it on later connections.

If you turn off **SSH**, Yu Remote shows the remote desktop certificate
fingerprint on your first direct connection. Run `yuos-remote-desktop status`
in a trusted terminal on the Yu OS computer. Choose **Trust and connect**
only if the entire fingerprint matches the **Certificate SHA-256** line.
Otherwise, choose **Cancel**.

The first time you open Yu Remote, your system may ask you to confirm it:

- **macOS:** open **System Settings → Privacy & Security** and choose
  **Open Anyway**.
- **Windows:** in the SmartScreen message, choose **More info → Run anyway**.

## Features

- **Fast.** Typing and other small changes arrive pixel-perfect, large changes
  arrive as compact video, and every frame appears the moment it arrives. The
  pointer moves on your own computer, with no round trip.
- **Secure by default.** Yu Remote connects through SSH, so the computer needs
  no open remote desktop port. Passwords stay in the macOS Keychain or the
  Windows Credential Manager, and Yu Remote remembers each computer's identity
  so another machine can't pose as it.
- **Shared clipboard.** Copy text or a picture on one side and paste it on
  the other.
- **Sound.** The remote desktop's sound plays on your computer.
- **Microphone and camera.** The remote desktop's apps can use your
  microphone and, on Windows, your camera, which turn on only while an app
  uses them.
- **Location.** On Windows, the remote desktop's time zone and weather follow
  where you are.
- **You choose what it uses.** The first time you open a computer, Yu Remote
  asks which of these it may use; change your choice any time with **Edit**.
- **Fits your window.** The remote desktop takes the size of your window and
  follows it when you resize it or go full screen.
- **Picks up where you left off.** Closing the window keeps your desktop
  running; connect again to return to it. Signing out on the remote desktop
  ends the session.
- **Updates itself.**

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>Enter</kbd> | Enter or leave full screen |

Every other key goes to the remote desktop. On Windows that includes the
<kbd>Win</kbd> key and its shortcuts, <kbd>Alt</kbd> + <kbd>Tab</kbd>,
<kbd>Alt</kbd> + <kbd>Esc</kbd> and <kbd>Ctrl</kbd> + <kbd>Esc</kbd> while the
remote window is in front, unless **Windows key** is turned off for the
computer. One of these keys that was already held down when you switched to
the remote window stays with your PC until you let go of it.
<kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>Del</kbd> stays with your PC.

## Troubleshooting

**SSH sign-in was refused.** Check the account and password, and that the
computer accepts password sign-in over SSH.

**The computer's SSH host key changed.** The computer was reinstalled, or the
address now leads to a different machine. If you expected the change, remove
the computer and add it again.

**The remote desktop certificate changed.** The computer was reinstalled, or
the address now leads to a different machine. If you expected the change,
remove the computer and add it again.

**The desktop doesn't open.** On the computer, `yuos-remote-desktop status`
shows whether remote desktop is running.

**Connecting without SSH.** Turn off **SSH** for the computer in Yu Remote. The
computer then has to accept remote desktop connections from the network:
`sudo yuos-remote-desktop enable --public`.

## Contributing

Building, the architecture and the release process are described in
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

Yu Remote is licensed under the [Apache License 2.0](LICENSE).
