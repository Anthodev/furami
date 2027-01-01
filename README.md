<h1 align="center">Furami</h1>

<p align="center"><strong>Your game console, on your Linux desktop.</strong><br>
Connect a USB capture card to watch your console and hear its audio in one desktop app.</p>

<p align="center">
  <a href="#about">About</a>
  ·
  <a href="#highlights">Highlights</a>
  ·
  <a href="#get-started">Get started</a>
  ·
  <a href="#experimental-frame-generation">Frame generation</a>
  ·
  <a href="#controls">Controls</a>
  ·
  <a href="#limitations">Limitations</a>
</p>

<p align="center">
  <a href="https://github.com/Anthodev/furami/releases"><img src="https://img.shields.io/github/v/release/Anthodev/furami?include_prereleases" alt="Latest release"></a>
  <a href="https://github.com/Anthodev/furami/actions/workflows/ci.yml"><img src="https://github.com/Anthodev/furami/actions/workflows/ci.yml/badge.svg?branch=develop" alt="Linux CI"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20x86__64-informational" alt="Linux x86-64">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/Anthodev/furami?label=source%20license" alt="Furami-authored source license"></a>
  <img src="https://img.shields.io/badge/frontend-GPUI%2FX11-informational" alt="GPUI on X11">
</p>

> [!NOTE]
> The GPUI AppImage was tested on Fedora with KDE Plasma and a ShadowCast 3. This does not qualify other distributions or desktops for Furami 2.

![Furami displaying a Nintendo Switch capture with its on-screen controls](assets/furami_screenshot.png)

<a id="about"></a>

## 📺 About

Furami is a Linux app for streaming your console through a USB capture card, with a focus on **image quality** and **very low latency**. Connect your console to the card over HDMI and the card to your PC over USB, then watch and listen directly in Furami.

Furami 2 uses GPUI as its only frontend. It runs on X11, including through XWayland in a Wayland session.

```mermaid
flowchart LR
  Console -->|HDMI| Capture["USB capture card"]
  Capture -->|USB| Furami
  Furami -->|Video stream| Video["Video output: Furami window"]
  Furami -->|Audio stream| Audio["Audio output: speakers or headphones"]
```

<a id="highlights"></a>

## ✨ Highlights

- **Automatic stream setup.** Select a source and Furami configures the stream for your capture device, restoring its saved settings when available.
- **Settings remembered per device.** Your resolution, frame rate, input format and renderer choices come back with that capture source.
- **Choose resolution, framerate and format.** Pick them in the window — YUYV, NV12 and MJPG are supported — and each change applies immediately.
- **Windowed or fullscreen.** `F11` toggles fullscreen for the Furami window.
- **Listen on the output you choose.** Audio plays on the output you pick, and your desktop mixer and output selection are left untouched.
- **Pause, volume and mute.** `Space` pauses and resumes, and the volume slider, mouse wheel, arrow keys and mute button act on Furami's playback only.
- **Experimental frame generation.** Use optional [RIFE 4.6](#experimental-frame-generation) to smooth motion in compatible console captures.

<a id="get-started"></a>

## 🚀 Get started

| Requirement | Notes |
| --- | --- |
| Console and capture card | A game console on HDMI and a USB capture card that exposes a UVC (V4L2) capture node. |
| Operating system | Linux x86_64. See the [portability notes](packaging/appimage/PORTABILITY.md). |
| Graphics | A host Vulkan loader and a working driver for your GPU. Software rendering is not supported. |
| Display | A reachable X11 display with the SHAPE 1.1 extension. Wayland sessions need XWayland. |
| Audio (optional) | PipeWire 1.x with its PulseAudio compatibility service. Legacy audio also needs `pw-loopback` and `pw-metadata`. Video-only viewing works without audio. See the [media recipe](packaging/media/README.md#host-audio-helpers-runtime-requirement-audio-enabled-only). |

### Install with Homebrew

With Homebrew 7.0.12 or newer on Linux x86_64, install Furami as a Cask:

```sh
brew tap anthodev/furami https://github.com/Anthodev/furami.git
brew trust --cask anthodev/furami/furami
brew install --cask anthodev/furami/furami
```

`brew trust --cask anthodev/furami/furami` trusts only this Cask from the tap, not other packages in it.

The Cask installs the AppImage as `~/Applications/Furami.AppImage` by default and registers its Furami desktop entry in your user menu, so you can launch Furami from the menu. It does not add a `furami` command to your `PATH`. Like launching the AppImage directly, starting it from the menu mounts the AppImage, so host FUSE setup is required for that launch; host `libfuse2` is not required. See the [portability notes](packaging/appimage/PORTABILITY.md). If the AppImage does not mount, use the extraction fallback below.

If Homebrew reports an existing Furami desktop entry and refuses to overwrite it, inspect that entry and remove or move it yourself, then retry the install.

To upgrade, run `brew upgrade --cask anthodev/furami/furami`. To remove Furami and its menu entry, run `brew uninstall --cask anthodev/furami/furami`.

Alternatively, download the AppImage from the [Releases page](https://github.com/Anthodev/furami/releases) and check it against the `SHA256SUMS` file published alongside it. Then make the file executable — for example, right-click it in your file manager, open **Properties → Permissions** and enable **Allow executing file as a program** — and launch it by double-clicking.

Then everything happens in the window:

1. Connect the console to the capture card with HDMI, and the card to the PC over USB.
2. Select **Source**.
3. Adjust **Resolution** and **Framerate** if the automatic choice is not what you want.
4. Select the **Audio** output you want to listen on.

#### If the AppImage does not mount

Extract the AppImage without FUSE from a directory you can write to. If you installed it with Homebrew in the default location, run:

```sh
~/Applications/Furami.AppImage --appimage-extract
./squashfs-root/AppRun
```

If you downloaded it manually, rename it to `Furami.AppImage`, then run from the directory containing it:

```sh
./Furami.AppImage --appimage-extract
./squashfs-root/AppRun
```

<a id="experimental-frame-generation"></a>

## Experimental frame generation

Frame generation is **off by default**. RIFE 4.6 interpolates frames in compatible captures, such as a 30 fps game carried by a 60 Hz signal with repeated frames. It does not change the console's output. The AppImage does not include the RIFE helper or model weights.

### Install RIFE 4.6

1. Open a capture, then go to **Options → Settings → Frame generation**.
2. Select **Install RIFE 4.6**. With an internet connection, Furami downloads and verifies the helper and model weights in your user cache. No system-wide installation is needed. If the button is unavailable, the build may not provide the RIFE download.
3. If Furami detects multiple GPUs, choose one in **Vulkan GPU**. Select **2×** to enable frame generation. Select **Off** to return to the native preview or to change GPUs.

### Performance mode and Upscaling

In **Frame generation**, **Performance mode** lowers the resolution RIFE uses to estimate motion. This can reduce GPU work but make generated frames look softer. **Upscaling** changes how Furami builds those frames. Both switches are off by default.

These **2×** limits apply to RIFE inference, not to capture or output:

| Upscaling | Normal (Performance mode off) | Performance mode on |
| --- | --- | --- |
| Off | 1280×720 | 854×480 |
| On | 1152×648 | 854×480 |

With **Upscaling** off, Furami scales each generated frame to the capture size if needed. With it on, the GPU uses RIFE's motion estimates to reconstruct the frame directly from the full-size originals. This requires both FP16 and INT8 storage in Vulkan. If either is missing, Furami uses conventional scaling on the same GPU. Neither switch changes the original frames, capture settings or output resolution.

Furami saves the switches independently per capture card, even when **2×** is off. Restoring them does not enable **2×**. Changing either switch while **2×** is on briefly reopens the last verified capture.

For 30 fps games on a modest PC, or if playback stutters, lower the capture directly in Furami: use the **Resolution** and **Framerate** selectors to pick a lighter mode offered by your capture card, for example **1280×720 at 30 fps**. With **2×**, a compatible stream targets up to **60 fps**; this is not guaranteed. If it still stutters, try **Performance mode** to reduce GPU load — generated frames may look softer. As a last resort, select **Off** to return to the native preview, the most responsive option. Higher resolutions or rates can cause stutter or make **2×** turn off. This is a recommendation, not an output cap.

In one laptop test on a Framework 13 Pro (Intel Core Ultra X7 358H), **2×** with Performance mode was stable only at 720p30 with the laptop power profile set to Performance. This is an observed result, not a benchmark or guarantee.

### Video latency by mode

Choose **Off** for the most responsive preview or **2×** for smoother motion. On this setup, **2×** added 31.42–32.62 ms to median video latency, roughly one frame at 30 fps.

**Test setup:** An instrumented 2.8.1 candidate (not the release AppImage) ran RIFE 4.6 on a Ryzen 7 7800X3D and Radeon RX 7900 XTX under Fedora Linux 45. A Genki ShadowCast 3 captured 1440p60 NV12 with Furami’s audio muted. The game targeted 30 fps; we did not independently verify its frame rate.

| Frame generation | Upscaling | Median (ms) | p95 (ms) | Median increase vs. Off (ms) |
| --- | --- | ---: | ---: | ---: |
| Off | Off | 16.83 | 16.89 | 0.00 |
| 2× Normal | Off | 49.44 | 49.57 | +32.62 |
| 2× Performance | Off | 48.25 | 48.37 | +31.42 |
| 2× Normal | On | 49.24 | 49.36 | +32.41 |
| 2× Performance | On | 48.60 | 48.72 | +31.77 |

We timed original frames only, from V4L2 capture to just before mpv submitted them for display. This is not controller-to-screen latency. For each mode, we averaged the medians and the 95th percentiles (p95) separately across two retained 60-second windows after startup. Over the retained windows, the mpv frame-drop and decoder-drop counters recorded no additional drops.

### Frame generation limitations

- **Capture compatibility.** Frame generation accepts progressive SDR capture in NV12, YUYV or MJPG at 29.97, 30, 59.94 or 60 fps. Capture dimensions must be even and fit the frame buffer budget. There is no 1080p capture limit.
- **GPU compatibility.** Furami uses one eligible Vulkan GPU for both rendering and RIFE while frame generation is on. Furami saves your GPU choice per capture card. It does not affect the native preview in **Off**. If a mode is unavailable, the menu shows the reason.
- **Cadence.** At 59.94 or 60 fps, Furami needs to detect a regular pattern of repeated frames before it interpolates. A stream that already delivers distinct frames at that rate stays native. Frame generation targets up to 60 fps but does not guarantee a higher displayed frame rate.
- **Video catch-up.** Furami may speed up video playback by 1% for one second to reduce latency. This can happen at most once each time you open a live capture, and only after **2×** frame generation stabilizes. Pausing cancels the speedup. Audio stays at normal speed.
- **Latency and fallback.** Frame generation can add video latency. Furami skips some interpolations if processing falls behind, keeping the original frames in order. If a generated frame is late, Furami discards it and tries again on a fresh pair. After two consecutive misses, interpolation pauses briefly while native playback continues. Five consecutive misses, a stalled helper or a processing error can return the preview to **Off**. You can try **2×** again or leave it off for the lowest latency. The selected mode is not saved and resets when you relaunch Furami or change capture source.

<a id="controls"></a>

## 🎮 Controls

Move the pointer over the window to reveal the ribbon. **Source**, **Resolution** and **Framerate** select the capture immediately; **Audio** chooses the playback output independently of capture. Open **Options** for capture actions, compatible input formats and renderer controls.

| Input | Action |
| --- | --- |
| `Space` | **Pause** / **Resume** at video focus, outside text entry and popups |
| `F11` | Toggle **Windowed** / **Full screen** for the Furami window only |
| `Esc` | Open **Settings** when no popup is open; otherwise dismiss the ordinary popup, without leaving fullscreen |
| `Tab` / `Shift+Tab` | Move focus between controls |
| **Volume slider** | Furami's playback volume, 0–100, immediate; arrow keys change it by 1 point |
| **Wheel over the video or the volume rail** | Change playback volume by 5 points per notch, bounded to 0–100 |
| **Mute / Unmute** | Furami's playback output only |
| **Reconnect capture** in **Options** | Retry the last selection, or wait for an ongoing reconnection |

Text entry takes priority: shortcuts use unmodified presses, ignore auto-repeat and never act globally — `Esc` never leaves fullscreen and never dismisses a mandatory decision. The wheel adjusts volume only over the video or the volume rail, while Furami is active and no popup is open. Volume and mute stay independent, and neither touches your desktop mixer or output selection.

Pausing freezes the picture and silences the output, and resuming jumps to the console's current scene. **Audio** prefers an available EasyEffects output when Auto routing is active, otherwise the current default output; choosing a concrete output switches to manual routing. If a manually chosen output disappears, the sound stops with no automatic fallback and you select one again. This playback output is not the capture card's audio input.

**Reconnect capture** reconnects the last applied selection when the same card returns; an ambiguous match waits for your choice.

## 🔧 Preferences

Furami keeps one settings file: a saved profile per capture card, plus global preferences that source changes never replace.

**Audio backend.** Native PipeWire is the default. If audio fails, turn on **Settings → Audio → Legacy audio (pw-loopback)**, then quit and relaunch Furami. Turn it off and relaunch to return to native audio. Furami never switches automatically.

When upgrading from 1.x, keep your existing settings file; capture profiles need no conversion. If a launch script passes `--gpui`, remove that argument: GPUI is always used.

| Scope | Contents |
| --- | --- |
| Per-card profile | Resolution, framerate, input format, renderer settings, capture audio, **Performance mode** and **Upscaling**, restored when that source is selected again. |
| Global preferences | Audio backend, output routing, playback volume, mute, fullscreen, statistics visibility and diagnostic-logging opt-in. |

<details>
<summary>Settings file</summary>

The file lives at `$XDG_CONFIG_HOME/furami/settings.json`, or `$HOME/.config/furami/settings.json` when that variable is unset or empty; an invalid location is reported rather than replaced with a guessed path. A corrupt, invalid or newer-version file is preserved, and all automatic saves stay blocked until you confirm **Reset saved file** in the app, which clears the saved profiles while keeping current global preferences. Older builds cannot read the current format — before downgrading, keep a copy and use a separate configuration.

</details>

## 🔎 Troubleshooting and privacy

**Interface size.** Set `GPUI_X11_SCALE_FACTOR=1.2` before launch to force 120%, or leave it unset for automatic scaling:

- **Hyprland:** If `xwayland:force_zero_scaling` is enabled, Furami uses the focused monitor’s scale at launch. Otherwise Furami renders at 1× and Hyprland scales the window. If detection fails, Furami falls back to GPUI’s X11 defaults.
- **KDE Plasma:** GPUI uses the X11 resolution that Plasma publishes as `Xft.dpi` (120 DPI means 125%). If it’s missing, GPUI estimates the scale from the display’s physical dimensions.

The scale is fixed for the session. Restart Furami to pick up a change.

Furami can write diagnostic logs and a sanitized session report that help describe a problem without a debugger. Logging is **off by default**, and you can enable **Diagnostic logging** in **Options → Settings → Preferences**; the change takes effect immediately, and existing logs are kept when you turn it off. Review a report before sharing it, because it keeps technical audio endpoint names, device IDs and capture modes while omitting raw device paths and USB identity.

<details>
<summary>Where logs live</summary>

`$XDG_STATE_HOME/furami/logs`, or `$HOME/.local/state/furami/logs` when that variable is unset or empty. Furami keeps one active log file and up to four older files, each at most 1 MiB.

</details>

<a id="limitations"></a>

## 🚧 Limitations

- **No native Wayland support.** Furami uses X11 and needs XWayland in Wayland sessions.
- **Capture recovery is not fully qualified.** Normal close and saved-profile reload were tested on KDE. Forced loss of the video child or X server is not covered by that result.
- **Latency varies by setup.** The [video latency measurements](#video-latency-by-mode) cover one configuration. We have not quantified audio/video synchronisation or long-session stability.

## 🔨 Building from source

Furami uses Rust and GPUI. The [media recipe](packaging/media/README.md) covers the pinned toolchain, native dependencies and media provider; the [AppImage documentation](packaging/appimage/README.md) covers packaging and validation.

For UI development, add `--features gpui-devtools` to your Cargo run command. With a Furami window focused, press **Ctrl+Alt+I** to toggle the GPUI inspector for that window. Default builds and the AppImage do not enable the inspector.

## Acknowledgements

Furami's overlay icons come from [Tabler Icons](https://tabler.io/icons) (see [assets/icons/LICENSE-tabler.txt](assets/icons/LICENSE-tabler.txt)), and its default palette is inspired by [Catppuccin](https://catppuccin.com/) Macchiato.

## Contributing

Contributions are welcome through issues and pull requests against the `develop` branch.

## 📄 License

Furami-authored source is [MIT](LICENSE) — the badge above reports that source license only. The pinned media build includes GPL mpv/FFmpeg and LGPL libplacebo, so a combined executable is not MIT-only. The [core license audit](packaging/media/LICENSE-AUDIT.md) records build flags and distribution obligations. The [RELINKING](packaging/appimage/RELINKING.md) notes and [public material scope](packaging/appimage/README.md#public-material-scope) describe what a distributed image and its downloads carry.
