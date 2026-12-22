# <img src="assets/icon-64.png" width="40" height="40" alt=""> Rapture Foxtrot

[![Latest release](https://img.shields.io/github/v/release/Hemal1k/RaptureFoxtrot?label=release)](https://github.com/Hemal1k/RaptureFoxtrot/releases/latest) [![Downloads](https://img.shields.io/github/downloads/Hemal1k/RaptureFoxtrot/total)](https://github.com/Hemal1k/RaptureFoxtrot/releases) [![License: MIT](https://img.shields.io/github/license/Hemal1k/RaptureFoxtrot)](LICENSE) ![Windows 10 / 11](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D4) ![Linux](https://img.shields.io/badge/Linux-x86--64-1D99F3)

An unofficial, small and fast replacement for the configuration software of the **Rapture FOXTROT Wired** keyboard:
lighting, key remapping, macros and profiles – in a native app for Windows and Linux with a dark mode, and a small
background service.

**[Download](https://github.com/Hemal1k/RaptureFoxtrot/releases/latest)** · [Report a problem](https://github.com/Hemal1k/RaptureFoxtrot/issues)

![Rapture Foxtrot](.github/screenshot.png)

> Not affiliated with Rapture, Alza.cz or the maker of the keyboard. Use at your own risk.
>
> The downloads are not code-signed, so Windows SmartScreen or an antivirus may warn the first time (More info → Run
> anyway). Each release has `SHA256SUMS.txt` to check them.

## Download

| File | For |
|---|---|
| `RaptureFoxtrot-Setup.exe` | The installer – just for you (no administrator) or for all users (Program Files), x64, with a Start menu entry, an optional start at login and an uninstaller. |

Windows 10 / 11, x64. Nothing else needs to be installed. The vendor software should not run at the same time.

### Linux

Download the package for your distribution from the [latest release](https://github.com/Hemal1k/RaptureFoxtrot/releases/latest)
(x86-64, needs GTK 4.12 or newer):

| Distribution | File | Install |
|---|---|---|
| Ubuntu 24.04+, Linux Mint 22+, Debian 13+, Pop!_OS | `rapture-foxtrot_<version>_amd64.deb` | `sudo apt install ./rapture-foxtrot_*_amd64.deb` |
| Fedora 40+, openSUSE Tumbleweed | `rapture-foxtrot-<version>-1.x86_64.rpm` | `sudo dnf install ./rapture-foxtrot-*.rpm` (openSUSE: `sudo zypper install`) |
| Arch Linux, CachyOS, EndeavourOS, Manjaro | `rapture-foxtrot-<version>-1-x86_64.pkg.tar.zst` | `sudo pacman -U rapture-foxtrot-*.pkg.tar.zst` |
| Any other | `rapture-foxtrot-<version>-linux-x86_64.tar.gz` | unpack, then `./install.sh` (for the current user; `./install.sh --uninstall` removes it) |

Each adds a udev rule that lets you open the keyboard's configuration interface (not the one with the typed keys).
Profiles and settings are in `~/.local/share/Rapture Foxtrot`. From source: `cd linux && makepkg -si` on Arch, or
`./install.sh` in a clone with [Rust](https://rustup.rs), a C compiler, `pkg-config` and the GTK 4 development files.

| Desktop | Switch profiles by app | Backlight shortcut | Lights off when idle |
|---|---|---|---|
| KDE Plasma 6 | yes | yes (System Settings) | yes |
| Hyprland, Sway | yes | through the desktop portal | yes |
| Any desktop on X11 (Xfce, Cinnamon, MATE, …) | yes | – | yes |
| GNOME 48+ (Wayland) | – | through the desktop portal | yes |

The tray icon needs a panel with StatusNotifierItem support (on GNOME the AppIndicator extension, which Ubuntu has).

## Compatible keyboards

| Keyboard | USB ID | State |
|---|---|---|
| **Rapture FOXTROT Wired** (96 %, 99 keys, per-key RGB, CZ/SK legends), firmware 106 | `0C45:8005` | Tested – everything below works on it. |
| Other keyboards with the same SONiX controller and vendor software (for example AJAZZ AK820) | other IDs | Not supported: the app opens only `0C45:8005` (and `0C45:8006`, which the vendor software lists for the same model; untested). The protocol is very likely the same, the layout and the light map are not. |

## Features

- **Lighting**: all 19 built-in effects with colour, multicolour, brightness, speed and direction, with a live preview on
  screen; per-key colours with a lasso, zones and a brush; reading the colours back from the keyboard.
- **Keys**: any key of the base layer or the Fn layer can become another key or shortcut, a mouse button, a media key, a
  Windows shortcut or a macro, or be disabled; lock of the Windows key, Alt+Tab and Alt+F4; key response time. The
  keyboard's own Fn shortcuts are listed under the keyboard.
- **Macros**: recorded key presses with their timing, mouse clicks, editable delays. Macros are stored in the keyboard
  and work without the app.
- **Profiles**: any number, import and export, optional switching by the application in the foreground (off by default).
- **Background service** (`foxtrotd`): keeps the lighting, switches profiles, turns the backlight off when the display
  goes off, the PC is locked or after a time without input, and back on with the next key press. Tray icon with a menu,
  global hotkey **Ctrl+Alt+F12** to turn the backlight off and on.
- **On Linux also**: the lighting can follow the accent colour of the system, the keyboard can blink when a notification
  arrives, and `foxtrot flash` blinks it from a script (`make; foxtrot flash`). The backlight shortcut is **Win+F12**
  there (Ctrl+Alt+F12 switches consoles) and can be changed in System Settings.
- Czech and English, dark and light mode following the system, Mica on Windows 11.

Changes to a profile go to the keyboard when you press **Save**; the app's settings (language, tray icon, lights off, …)
apply at once. Profiles and settings are in `%LocalAppData%\Rapture Foxtrot` (`config\`, `profiles\`). The app never
connects to the internet.

## How it works

The keyboard is configured over its vendor HID interface (`MI_02`, usage page `0xFF13`, 64-byte reports). The protocol
was worked out for interoperability by observing the vendor tool (`DeviceDriver.exe`, the FOXTROT software from
Alza.cz) and reading its binary, and checked on the real keyboard. It matches the vendor framework that the MIT project
[wsclx/ak820pro-modder](https://github.com/wsclx/ak820pro-modder) documents for the AJAZZ AK820. Details:
[docs/protocol.md](docs/protocol.md), [docs/hardware-report.md](docs/hardware-report.md). The vendor software is not part
of this repository.

## Building

Needs [Rust](https://rustup.rs) (stable; on Windows the MSVC target, on Linux also GTK 4.12 or newer).

```
cargo build --release
cargo test
```

The programs are `target\release\foxtrot-gui.exe` (the window), `foxtrotd.exe` (the background service) and
`foxtrot.exe` (command line). `.cargo\config.toml` puts the C runtime inside the exe files, so they run without the
Visual C++ Redistributable.

`release.ps1` builds the installer into `releases\` (needs [Inno Setup 6](https://jrsoftware.org/isinfo.php),
`installer\RaptureFoxtrot.iss`). A release published on GitHub runs the same script in `.github\workflows\release.yml`
and gets the files attached.

## Project

| Folder | Contents |
|---|---|
| `crates\core` | The protocol, access to the keyboard, profiles, effects, the key layout. |
| `crates\daemon` | `foxtrotd`: tray icon, profile switching, lights off, the hotkey, IPC for the window. |
| `crates\gui` | `foxtrot-gui`: the window (Win32 + Direct2D, on Linux GTK 4 + Cairo; immediate-mode UI), texts in two languages. |
| `crates\cli` | `foxtrot`: status, profiles, effects and diagnostics from the command line. |
| `tools` | `hid-enum` and `hid-cli` (HID enumeration and raw reports), the icon generator. |
| `installer` | The Inno Setup script. |
| `docs` | The protocol and the hardware report. |
| `assets` | The icons and the notices of the components. |

## Components

[hidapi](https://crates.io/crates/hidapi) (HID access), [windows](https://crates.io/crates/windows) and
[windows-sys](https://crates.io/crates/windows-sys) (Win32, Direct2D, DirectWrite), [interprocess](https://crates.io/crates/interprocess)
(named pipe between the window and the service), [serde](https://crates.io/crates/serde), [toml](https://crates.io/crates/toml)
and [serde_json](https://crates.io/crates/serde_json) (profiles and settings), [clap](https://crates.io/crates/clap)
(command line), [directories](https://crates.io/crates/directories), [anyhow](https://crates.io/crates/anyhow),
[thiserror](https://crates.io/crates/thiserror), [tracing](https://crates.io/crates/tracing), and
[winresource](https://crates.io/crates/winresource) for the build. Their licenses are in
[assets/ThirdPartyNotices.txt](assets/ThirdPartyNotices.txt) (also installed with the app).

## License

[MIT](LICENSE).
