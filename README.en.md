# Rewindeck

[Português](README.md)

A screen recorder for Windows, written in Rust. It keeps the last minutes of your screen, up to 30, and you decide later if you want the video.

![Rewindeck menu open over the demo scene, with Replay on and 4:07 kept](site/assets/menu.webp)

The image comes from demo mode, with a drawn scene in place of a game.

## What it does

- **Replay:** keeps from 15 seconds to 30 minutes on disk and saves when you ask.
- **Recording:** the full screen to MP4, at 30, 60 or 120 frames per second and 10 to 130 Mbps.
- **Gallery and trimming:** plays videos, and the overlay trims them without quality loss. The editor in the window cuts at the exact frame, removes the sound or makes the video vertical (9:16). If the start is not on a keyframe, or if the shape changes, the picture is re-encoded in H.264.
- **Folders per game:** each video goes to the folder of the open game, and the gallery is split by game. Outside a game, it goes to "Área de trabalho" (desktop).
- **Sound:** system and microphone, mixed or on separate tracks, with a noise filter for the microphone.
- **FPS:** a counter in the corner. Windows only allows counting the game's frames for administrators or members of the Performance Log Users group. For other accounts, the number comes from the capture and only shows with Replay or recording on.
- **NVIDIA driver:** tells you when a new one is out. It only downloads and opens the installer if you ask.
- **Updates:** a new Rewindeck version downloads on its own and shows above the version number in the window. One click closes, installs and reopens it as it was.

| Default shortcut | Action |
| --- | --- |
| Alt+Z | Open or close the overlay |
| Alt+F10 | Save the Replay |
| Alt+Shift+F10 | Turn Replay on or off |
| Alt+F9 | Start or stop recording |
| Alt+F12 | Show or hide the FPS counter |

Each one can be changed, even to a single key such as End. On its own, it also works while Shift or Ctrl is held, so it answers in the middle of a game.

Saving the Replay sets the counter back to zero, and the next video starts where that one ended.

## Known limits

- It only records on Windows. There is no Linux version yet: there, the program only opens in demo mode, built from source.
- Updating closes the program for a few seconds, and Replay loses the minutes it kept.
- One monitor is recorded at a time: the main one, or the one you pick in Settings. If it changes during a recording, that recording ends and a new one starts on the new monitor.
- Changing the NVIDIA driver may turn NvFBC off. The Diagnostics page shows this and has a button to turn it on, which restarts the graphics card.
- Protected video, such as DRM streaming, comes out black. The app warns you and keeps recording the rest.
- On NVIDIA cards, Rewindeck's own notices and status badge show up in the video.
- In a video recorded on an NVIDIA card and opened in full screen, the Windows clock looked faded. The cause has not been found yet.
- The interface is available in Portuguese and English. The installer and some errors, such as the ones from the driver check, are only in Portuguese.
- Real hardware tests ran on a single PC: Windows 11, i7-13700K, RTX 5070 Ti and one 1920 × 1080 monitor. Not yet tested there: HDR, changing the monitor resolution while recording, and the overlay on an exclusive fullscreen game.

## Download

- **Windows:** [Rewindeck-setup.exe](https://github.com/edsuuu/rewindeck/releases/latest/download/Rewindeck-setup.exe), from the [latest release](https://github.com/edsuuu/rewindeck/releases/latest). It is not signed, so Windows may say it does not know the program: under "More info", choose "Run anyway".
- **Linux:** not available yet.

[GitHub Actions](.github/workflows/ci.yml) builds and publishes the installer for each new version.

## Requirements

- Windows 11, or Windows 10 version 2004 or newer, 64-bit. Windows N needs the Media Feature Pack.
- An NVIDIA card is optional. With one, video is encoded by NVENC. Without one, by Media Foundation.
- Disk space for Replay: at 50 Mbps, about 1.9 GB for 5 minutes and 11.3 GB for 30. This is computed from the video bitrate, without sound.

## Build and test

Install [Rust](https://rustup.rs) 1.97 or newer, with the Visual Studio C++ tools.

```powershell
git clone https://github.com/edsuuu/rewindeck
cd rewindeck
cargo build --release --locked -p rewindeck
.\target\release\rewindeck.exe
```

Installer, created in `target\`. It is not signed, installs to Program Files and asks for administrator once. After that, Rewindeck opens with Windows as administrator, without asking. You can turn this off in Preferences:

```powershell
winget install NSIS.NSIS
.\installer\build.ps1
```

Tests:

```sh
cargo test --workspace --locked
```

Some of them check the videos with `ffprobe` and `ffmpeg`. Without those tools, set `REWINDECK_NO_FFPROBE=1`.

Outside Windows, `cargo run -p rewindeck` opens the interface in demo mode and does not record the screen.

The website test lives in [`site-tests/`](site-tests/README.md).

## Privacy

Videos, settings and logs stay on your computer. There is no account and no telemetry. The program only uses the internet for two checks, and there is no setting to turn them off today:

- **New Rewindeck version:** 1 minute after opening and every hour, in this repository's releases. Nothing about you or the computer goes in the request. The installed version downloads the new one and only keeps it if the SHA-256 is the one GitHub published.
- **Driver:** only on PCs with an NVIDIA card, 2 minutes after opening and every 6 hours, sending the card model, the Windows version (10 or 11) and the language.

## Layout

| Folder | Contents |
| --- | --- |
| `crates/core` | Types, contracts and math that do not depend on the system |
| `crates/engine` | Recording, Replay, MP4 and trimming |
| `crates/win` | Capture, sound and encoding on Windows |
| `crates/driver` | Finding, downloading and checking the NVIDIA driver |
| `crates/update` | Finding, downloading and checking new Rewindeck versions |
| `crates/ui` | Drawing of the overlay and the window |
| `crates/app` | The `rewindeck` program |
| `crates/cli` | The `rewindeck-cli` program, to record and diagnose from a terminal |
| `installer` | NSIS installer |
| `docs` | Architecture and test results, in Portuguese |
| `site` | Project website |

## License

[Apache 2.0](LICENSE). Third-party material is listed in [NOTICE](NOTICE). To contribute, see [CONTRIBUTING.md](CONTRIBUTING.md). For security issues, see [SECURITY.md](SECURITY.md).

NVIDIA and GeForce are trademarks of NVIDIA Corporation. Rewindeck is an independent project with no connection to it.
