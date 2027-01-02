# Changelog

## [Unreleased]

- chore(release): bump version to 2.8.2 and update changelog

## [2.8.2] - 2027-01-02

### Fixes

- fix(website): use the Intervalle logo for the favicon, header and footer ([28f94311](https://github.com/Anthodev/furami/commit/28f94311b90ecdf1cea8dc33264083c8de54ebe5)). The website's favicon, header and footer now use the Intervalle logo instead of the previous mark.
- fix(packaging): use the Intervalle logo for the AppImage and desktop shortcut ([87d18122](https://github.com/Anthodev/furami/commit/87d181220845eea9e3d4b608a12b1faac71c611b)). The AppImage and desktop shortcut now use the Intervalle logo as well.

### Changes

- docs(readme): update video latency measurements for 2.8.1 ([31d2d969](https://github.com/Anthodev/furami/commit/31d2d9692382210a3f5ae9bc1875ee1e551dab28)). The README's video latency table now reports the instrumented 2.8.1 measurements, with 2× adding 31.42–32.62 ms of median latency over Off.

Full changelog: [v2.8.1...v2.8.2](https://github.com/Anthodev/furami/compare/v2.8.1...v2.8.2)

## [2.8.1] - 2027-01-01

### Performance

- perf(rife): prepare upscaled inputs directly from YUV on the GPU ([0245f4d2](https://github.com/Anthodev/furami/commit/0245f4d2454c8e96f7fd72f6cef1019616551dc2)). With **Upscaling** on, when the GPU can run the new Vulkan preparation pipeline, Furami builds the padded RGB inputs directly from the original YUV frames on the GPU instead of converting and uploading RGB on the CPU. If that pipeline cannot be set up, CPU conversion and RGB upload remain available, without giving up native Upscaling reconstruction where it is supported.
- perf(rife): accelerate bit-exact RGB to YUV conversion with AVX2 ([b3715dc5](https://github.com/Anthodev/furami/commit/b3715dc5bb0cbce8903efbd27142693ce65decc8)). On AVX2-capable CPUs, the RGB to YUV conversion used for frame generation now processes pixels in wider SIMD blocks while producing exactly the same bytes as before. CPUs without AVX2 keep using the existing conversion path.

Full changelog: [v2.8.0...v2.8.1](https://github.com/Anthodev/furami/compare/v2.8.0...v2.8.1)

## [2.8.0] - 2026-12-26

### Features

- feat(ui): add the adaptive Intervalle toolbar and docked settings inspector ([f2540867](https://github.com/Anthodev/furami/commit/f254086772f706facd3b936eb62a424b80a0c1c8)). Change the capture source, resolution, frame rate, frame generation and audio output from a single toolbar that adapts to the window width. The Capture, Audio and Preferences tabs sit beside the video so settings never cover the picture.

Full changelog: [v2.7.5...v2.8.0](https://github.com/Anthodev/furami/compare/v2.7.5...v2.8.0)

## [2.7.5] - 2026-12-23

### Features

- feat(framegen): add opt-in CPU and Vulkan profiling for RIFE ([9aa438ef](https://github.com/Anthodev/furami/commit/9aa438eff87ba2e679c3aeb68496c89ae1291c7a)). Profiling is opt-in (`FURAMI_RIFE_PROFILE=1`, diagnostic helper only): CPU timers and Vulkan timestamps are reported in JSON with p50/p95/p99, cache hits and transfer estimates. It measures helper work, not playback FPS or end-to-end latency.

### Changes

- perf(framegen): reuse Performance inputs and speed up YUV resizing ([c346d54f](https://github.com/Anthodev/furami/commit/c346d54fbf2e06a068bf2ef65a19334a46936bdd)). Classic Performance at ×2 now also caches the second input's prepared GPU tensor (up to 2560×1440, reused only on a byte-identical next first input), and the CPU YUV resize takes a single-load path for small horizontal scales. This cuts repeated input preparation and resize work; it does not change RIFE inference itself.

### Fixes

- fix(framegen): keep RIFE RGB uploads alive until GPU work completes ([2b4f61e5](https://github.com/Anthodev/furami/commit/2b4f61e58bc68966af44f482a94092c1992c154b)). RGB upload buffers now stay alive until the first render waits for preprocessing to finish, instead of being released while GPU work may still read them. Checked subjectively with a controller on ShadowCast; no new end-to-end latency figure is claimed for this fix.

- Preserve the synthetic capture format choices in the GPUI navigation test when opening the dropdown refreshes the device catalog. This stabilizes the test without changing application behavior.

Full changelog: [v2.7.4...v2.7.5](https://github.com/Anthodev/furami/compare/v2.7.4...v2.7.5)

## [2.7.4] - 2026-12-20

### Features

- feat(distribution): add a Linux Homebrew cask and generalize update guidance ([95c0e5f3](https://github.com/Anthodev/furami/commit/95c0e5f3c2106c08749505ecc8bde0b3d025c509)).
- feat(website): download the latest versioned AppImage ([d2b9f022](https://github.com/Anthodev/furami/commit/d2b9f02229f933c748d2ca37047154697f56b054)). The landing page's **Get the AppImage** button now downloads the latest release's versioned AppImage directly, falling back to the Releases page if it cannot be resolved.

### Changes

- docs(readme): clarify performance settings for lower-end PCs ([76fe68ca](https://github.com/Anthodev/furami/commit/76fe68caf24276f9a6b62a94f9f011b6a30ec6d9)). The README now recommends lighter capture modes, then Performance mode, then Off when playback stutters on a modest PC.
- docs(website): add the Furami landing page and automate deployment ([f863f9ff](https://github.com/Anthodev/furami/commit/f863f9ffbbbaac205d60cb31ecb5900ce31182af)).
- docs: refresh the README screenshot and ignore local prototypes ([56f70f76](https://github.com/Anthodev/furami/commit/56f70f7666cdee8cd5beef7b7576bd8fa14ea3c5)).

Full changelog: [v2.7.3...v2.7.4](https://github.com/Anthodev/furami/compare/v2.7.3...v2.7.4)

## [2.7.3] - 2026-12-20

### Fixes

- fix(ui): refine the update banner ([8e407497](https://github.com/Anthodev/furami/commit/8e4074970067d8443eaa81bf93d64dfa4718ac61)).
- fix(ui): regroup playback and update actions ([2669337d](https://github.com/Anthodev/furami/commit/2669337dc5584ac52af71e7a859b502d1593389c)).

Full changelog: [v2.7.2...v2.7.3](https://github.com/Anthodev/furami/compare/v2.7.2...v2.7.3)

## [2.7.2] - 2026-12-20

Once **2×** frame generation stabilizes, Furami can speed up video by 1% for one second to catch up with live gameplay. This happens at most once per capture opening. Pausing cancels the speedup. Audio stays at normal speed.

In our instrumented ShadowCast 3 tests (1440p60 NV12 capture, 30 fps game), median video latency fell from **139.79 ms** with 2.6.0’s original **2×** mode (no options) to **48.58 ms** in 2.7.2 Normal without Upscaling. That’s a cumulative drop of **91 ms (65%)**. Across all four 2.7.2 profiles, **2×** latency was **48.43–50.08 ms** versus **16.83 ms** with frame generation **Off**.

For each profile, median latency was **90–92 ms** lower than in 2.7.0. Reduced buffering in 2.7.1 accounted for most of the gain. With catch-up in 2.7.2, medians fell by another **9–11 ms**.

**2× frame generation latency** (median / p95 in ms). The last column shows the median increase over the native preview.

| Frame generation | Upscaling | 2.6.0 | 2.7.0 | 2.7.1 | 2.7.2 | 2.7.2 vs. frame generation Off |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 2× Normal | Off | 139.79 / 139.94 | 138.91 / 139.06 | 59.48 / 59.63 | 48.58 / 49.67 | +31.75 ms |
| 2× Performance | Off | — | 140.37 / 140.52 | 58.85 / 59.01 | 48.59 / 48.74 | +31.76 ms |
| 2× Normal | On | — | 141.24 / 141.39 | 58.83 / 58.98 | 50.08 / 50.73 | +33.25 ms |
| 2× Performance | On | — | 139.29 / 139.44 | 57.89 / 58.05 | 48.43 / 48.58 | +31.60 ms |

In 2.6.0, the only **2×** mode corresponds to Normal without Upscaling. Dashes mark unavailable options.

In 2.7.2 without Upscaling, switching from Normal to Performance cut median inference time from **18.01 to 11.94 ms** in periodic samples. Median video latency barely changed (48.58 vs. 48.59 ms).

We measured original frames from V4L2 capture to just before mpv submitted them for display, not controller-to-screen latency. The 2.7.x labels identify test configurations, not release binaries.

We repeated three runs: two with incomplete traces and one where the speedup ended early. For each of 14 cases, we averaged the two retained runs’ medians and p95s separately over the 60-second window `[41, 101)` after the first original frame. We calculated differences before rounding.

### Features

- feat(stats): show capture mode and estimated live FPS. The stats overlay shows the capture resolution and the Frame Generation, Upscaling, and Performance mode states. Upscaling reads On only while frame generation is active. With frame generation off, the visible overlay adds an estimated live FPS alongside the configured capture rate.

### Performance

- perf(framegen): catch up on mpv's buffered video during live 2x playback ([ac8b4332](https://github.com/Anthodev/furami/commit/ac8b4332f94baa0cdce8e1e2216d4e7a4b3c8be8)).

Full changelog: [v2.7.1...v2.7.2](https://github.com/Anthodev/furami/compare/v2.7.1...v2.7.2)

## [2.7.1] - 2026-12-20

### Performance

- perf(framegen): reduce mpv lookahead during 2x playback ([20d0d881](https://github.com/Anthodev/furami/commit/20d0d881441b319f1f9480c916aa16ff9c8e4e7c)). **2×** playback now reacts more promptly by keeping less video buffered ahead in mpv.

Full changelog: [v2.7.0...v2.7.1](https://github.com/Anthodev/furami/compare/v2.7.0...v2.7.1)

## [2.7.0] - 2026-12-19

### Features

- feat(framegen): add per-card Upscaling for RIFE 2x ([fe9c80e8](https://github.com/Anthodev/furami/commit/fe9c80e840cabd6c9d774bf76a0dfed03df8134f)). **Upscaling** is off by default. Turn it on to reconstruct generated frames from the full-size originals using RIFE’s motion estimates. This lowers the Normal inference limit from 1280×720 to 1152×648 and keeps Performance at 854×480. If the GPU lacks either FP16 or INT8 storage in Vulkan, Furami falls back to conventional scaling. Capture and output resolutions stay the same.
- feat(framegen): add per-card Performance mode and improve pacing ([e075f67b](https://github.com/Anthodev/furami/commit/e075f67bb5ef70746f1029a45b940040d0542d0f)). **Performance mode** reduces GPU work by limiting RIFE inference to 854×480, which can soften generated frames. Furami remembers Performance mode and Upscaling independently for each capture card, even when **2×** is off. Improved pacing prioritizes original frames when a generated frame runs late.
- feat(audio): make the native PipeWire bridge the default audio backend ([7855f802](https://github.com/Anthodev/furami/commit/7855f8027bcd635b297e17aebad36069b139865b)). Audio now uses the bundled native PipeWire helper by default, avoiding a backend switch when capture opens. The persistent Legacy audio (pw-loopback) option in Settings → Audio keeps the previous transport available; restart Furami to apply it.

### Performance

- perf(framegen): reuse prepared RIFE inputs in Normal 2x mode ([c62aeb1d](https://github.com/Anthodev/furami/commit/c62aeb1db56820db29b20d83f30c9f5fdd27c9f2)). Normal **2×** now reuses the prepared GPU input from the previous frame pair instead of preparing it again, reducing GPU work for captures up to 2560×1440; larger captures keep working without this reuse.

### Fixes

- fix(ui): respect Hyprland scaling on XWayland at startup ([a7a4b9e6](https://github.com/Anthodev/furami/commit/a7a4b9e6e1f8c32226c54daf4f03aa77b8c8b9ea)). Furami now starts at the right interface scale under Hyprland/XWayland: it uses the focused monitor's scale when `xwayland:force_zero_scaling` is enabled, and otherwise renders at 1× and lets Hyprland scale the window. KDE Plasma X11 defaults and explicit `GPUI_X11_SCALE_FACTOR` overrides are preserved; restart Furami to apply a scale change.

Full changelog: [v2.6.0...v2.7.0](https://github.com/Anthodev/furami/compare/v2.6.0...v2.7.0)

## [2.6.0] - 2026-12-18

### Features

- feat(ui): refresh Furami menus with a compact layout ([b74de4b3](https://github.com/Anthodev/furami/commit/b74de4b395268d5ae8a3a77ff2941cc82ce573d1)). Share one compact palette across the ribbon and menus, refine the settings pages, and keep choice lists in overlays without moving controls. Keyboard navigation is preserved and the focused setting stays visible in shorter windows.
- feat(ui): refresh capture controls and notify about updates ([8af92e58](https://github.com/Anthodev/furami/commit/8af92e58575c8463f55cbfe8857d6391a6df4497)). Group the capture menu and settings in a compact layout while preserving the floating ribbon. Furami checks stable GitHub releases at launch or on demand and notifies you about updates, with installation through GitHub Releases or Gear Lever.

Full changelog: [v2.5.0...v2.6.0](https://github.com/Anthodev/furami/compare/v2.5.0...v2.6.0)

## [2.5.0] - 2026-12-18

### Features

- feat(framegen): add a ribbon toggle and remember the GPU per source ([dd1ee129](https://github.com/Anthodev/furami/commit/dd1ee12968834b20ea33e9734733b923f255a92b)). Toggle 2× frame generation from the ribbon and see when it is unavailable. Furami remembers the GPU per capture source without automatically turning frame generation back on. The fullscreen button now shows an icon for the action it will take.

Full changelog: [v2.4.1...v2.5.0](https://github.com/Anthodev/furami/compare/v2.4.1...v2.5.0)

## [2.4.1] - 2026-12-17

### Interface

- feat(ui): replace the frame generation selector with a switch ([d9803f2e](https://github.com/Anthodev/furami/commit/d9803f2e0f199454efd45a6f3c3ee3e86859091e)). Toggle 2× frame generation directly. The switch shows why a change is unavailable and keeps keyboard focus while capture restarts.

Full changelog: [v2.4.0...v2.4.1](https://github.com/Anthodev/furami/compare/v2.4.0...v2.4.1)

## [2.4.0] - 2026-12-17

### Fixes

- fix(media): stabilize RIFE frame generation and remove 4x mode ([d660c4a3](https://github.com/Anthodev/furami/commit/d660c4a3d1699dcc31049a308e62f7f487e57249)). Keep Off and 2x frame generation; use the Vulkan mailbox swap mode to avoid hidden XWayland presentation stalls, add bit-exact fast-path plane scaling, and use luma-only comparison for 30-in-60 duplicate detection.

### Build

- chore(devtools): add an opt-in GPUI inspector ([99b68655](https://github.com/Anthodev/furami/commit/99b6865527acf7ba3e00e8b2b90b91ccabce588c)). Add the `gpui-devtools` Cargo feature and toggle the GPUI inspector with **Ctrl+Alt+I** on a focused Furami window for UI development; default builds and the AppImage do not enable it.

Full changelog: [v2.3.2...v2.4.0](https://github.com/Anthodev/furami/compare/v2.3.2...v2.4.0)

## [2.3.2] - 2026-12-15

### Fixes

- fix(audio): prefer the capture device's PCM rate for PipeWire loopback ([87fff08c](https://github.com/Anthodev/furami/commit/87fff08c79a0f331676987a1d9615c9169f5e2dc)). Reduce crackling and pitch shifts when audio is already playing at startup, without forcing a system-wide sample rate.
- fix(media): warm up RIFE before signaling readiness ([c073059a](https://github.com/Anthodev/furami/commit/c073059a5a991b93372df2e95c460b02d7b91b81)). Run the first inference during initialization so live frame generation does not have to wait for it.

### Build

- ci(packaging): add a second APT mirror and log fallback reasons ([5b6b0c8d](https://github.com/Anthodev/furami/commit/5b6b0c8dd90c7d342ff79d39721d1a880fd8352c)). Add a fallback mirror for AppImage builds and report why each mirror was skipped.

Full changelog: [v2.3.1...v2.3.2](https://github.com/Anthodev/furami/compare/v2.3.1...v2.3.2)

## [2.3.1] - 2026-12-15

### Fixes

- fix(media): allow GPU selection for RIFE frame generation ([a472b949](https://github.com/Anthodev/furami/commit/a472b94966f3cbd4a918aff12c39d5d3207676ea)). Choose a Vulkan GPU instead of being blocked from enabling frame generation when multiple adapters are detected.

### Build

- ci(release): gate tags on develop CI and unify AppImage dry-run ([9c26e232](https://github.com/Anthodev/furami/commit/9c26e23209b4bd4a6ee59af4cbdd6c8f6b15a7fc)). Require a green `develop` CI run for the exact tagged commit before publishing and merge manual dry-runs into the AppImage workflow.
- Optimize CI and AppImage workflows on 4-vCPU Avrea runners with native Avrea caching (`sccache` in CI; `avrea-com/cache` for verified inputs and frozen media, runtime and RIFE helper providers), strict SHA-256 RIFE provider reuse (`--rife-build`), and curl timeouts on RIFE source fetches.

Full changelog: [v2.3.0...v2.3.1](https://github.com/Anthodev/furami/compare/v2.3.0...v2.3.1)

## [2.3.0] - 2026-12-15

### Features

- feat(media): add experimental RIFE 4.6 frame generation ([ff16dd33](https://github.com/Anthodev/furami/commit/ff16dd33bf79b0bb9fe2e58bd0966e35ca9e9fa3)).

### Build

- chore(media): upgrade bundled FFmpeg to 9.1 ([66725e02](https://github.com/Anthodev/furami/commit/66725e0287f11908010ecde619ab16593c51d784)).

Full changelog: [v2.2.1...v2.3.0](https://github.com/Anthodev/furami/compare/v2.2.1...v2.3.0)

## [2.2.1] - 2026-12-12

### Fixes

- Restore stream statistics to the bottom-left corner while the capture ribbon is visible ([#59](https://github.com/Anthodev/furami/pull/59)).

### Build

- Update bundled FFmpeg to 8.1.4 and preserve latest-frame capture for MJPEG inputs ([#59](https://github.com/Anthodev/furami/pull/59)).

Full changelog: [v2.2.0...v2.2.1](https://github.com/Anthodev/furami/compare/v2.2.0...v2.2.1)

## [2.2.0] - 2026-12-12

### Interface

- feat(ui): add a compact single-line capture ribbon ([eafbab91](https://github.com/Anthodev/furami/commit/eafbab9188de689f05fb726656e0a218455a4405)). The controls stay on one line even at the minimum window size. Icons and values replace visible labels; hover or use the keyboard to see what each control does. Recovery appears below the ribbon and hides stale stream statistics while the signal is unavailable. The ribbon and Options remain visible under Hyprland when the compositor's blur IPC is unavailable.

### Build

- chore(build): upgrade to Rust 1.100.1 and official GPUI 0.3.0 ([9eadec8e](https://github.com/Anthodev/furami/commit/9eadec8e1e8619678f2b5bea31bbfd6d0705ce90)).
- fix(ci): restore AppImage builds on Avrea Ubuntu 26.04 ([935336ed](https://github.com/Anthodev/furami/commit/935336ed5ccaa7b2ae267b7ab78e7e2373a3606e)). Pin CI runners to Ubuntu 26.04 and replace Alpine 3.21 packages that upstream no longer serves. Package signatures and source checks remain enforced.
- fix(packaging): mark the final Furami link explicitly ([33971a4b](https://github.com/Anthodev/furami/commit/33971a4bc9b311f99a7b892eb35b21eeee5d9670)). Fix an AppImage build failure with Cargo 1.100.1 while preserving the bundled library search path and linker evidence.

Full changelog: [v2.1.0...v2.2.0](https://github.com/Anthodev/furami/compare/v2.1.0...v2.2.0)

## [2.1.0] - 2026-11-23

### Interface

- refactor(ui): remove the advanced rendering menu ([d2d91b49](https://github.com/Anthodev/furami/commit/d2d91b49)). Settings now groups Capture, Audio and Preferences. The capture profile format is unchanged.

Full changelog: [v2.0.1...v2.1.0](https://github.com/Anthodev/furami/compare/v2.0.1...v2.1.0)

## [2.0.1] - 2026-11-22

### Fixes

- fix(ui): preserve sharp video and window dragging under Hyprland ([a0d297ae](https://github.com/Anthodev/furami/commit/a0d297ae)). The video stays sharp while the controls are visible, without changing Hyprland's blur settings. The configured window-move shortcut still works, and `Super+Q` closes Furami whether the video window or the controls have focus.
- fix(packaging): verify pinned Alpine APKs without live indexes ([e9aa10d8](https://github.com/Anthodev/furami/commit/e9aa10d8)). The AppImage runtime build no longer requires live Alpine indexes to match historical snapshots. It still checks each locked package's signature, metadata and checksum, and verifies the exact package set after offline installation.
- fix(ci): import compression modules directly in release tests. The offline publication tests no longer rely on transitive imports from their fixtures ([failed CI job](https://github.com/Anthodev/furami/actions/runs/45058561512/job/137319220941)).

Full changelog: [v2.0.0...v2.0.1](https://github.com/Anthodev/furami/compare/v2.0.0...v2.0.1)

## [2.0.0] - 2026-11-22

### Features

- Make GPUI on X11/XWayland the only Linux frontend and remove Qt/QML from the application and the AppImage ([#57](https://github.com/Anthodev/furami/pull/57)). The earlier GPUI previews ([#55](https://github.com/Anthodev/furami/pull/55), [#56](https://github.com/Anthodev/furami/pull/56)) are now superseded.
- **Breaking:** Remove `--gpui` from launch scripts and shortcuts; Furami always starts with GPUI and no longer accepts the flag. Existing capture profiles need no conversion.

### Fixes

- Restore AppImage runtime builds after the Alpine 3.21 package indexes moved. Refresh the signed indexes, affected APK pins and matching musl and zlib sources without weakening signature or checksum verification.

Full changelog: [v1.1.0...v2.0.0](https://github.com/Anthodev/furami/compare/v1.1.0...v2.0.0)

## [1.1.0] - 2026-10-19

### 🐛 Fixes

**Interface**

`fix(ui): inhibit screen idle during visible live playback` ([7cdbb9e8](https://github.com/Anthodev/furami/commit/7cdbb9e8)).

- Keep the screen awake while a video plays Live in a visible, non-minimized window, without requiring focus or fullscreen. Pause, stop, close or minimize releases the request. As with other video players, this also postpones automatic screen locking and sleep while it is held; manual locking and sleep stay available.
- Use the desktop's standard `org.freedesktop.ScreenSaver` inhibition interface with a stable `dev.antho.furami` / `Playing video` identity. KDE exposes it directly and hypridle on Hyprland exposes the same contract; if the desktop service is absent or refuses, playback continues unchanged.

Full changelog: [v1.0.0...v1.1.0](https://github.com/Anthodev/furami/compare/v1.0.0...v1.1.0)

## [1.0.0] - 2026-10-19

### 🔄 Changes

**Release**

- chore(release): bump version to 1.0.0

**Interface**

- Show only the input format on the **Resolved input** statistics line, adding `(auto)` when that format was chosen automatically. Formats you select explicitly appear alone.
- Show the full application version at the top-right of the Options menu and its settings pages, without narrowing the playback summary below the title.
- Group the Preferences page around the settings you actually change: stream statistics and diagnostic logging first, then the saved-file reset, with the saved settings, startup restoration, settings file and current session tucked behind a collapsed **Technical details** section. Persistence errors and legacy-migration notices stay visible above it.
- Give every settings page the same compact header: one **Back** button before the single page title and the version, with the playback summary shown only on the Options menu. Capture and Audio keep their **Refresh catalogs** action, and selectors and mandatory confirmations keep their own layout.

### 🐛 Fixes

**AppImage**

- Restore runtime builds that stopped with an `APKINDEX.tar.gz` checksum mismatch after the Alpine repository changed. Refresh the signed index and the pinned `libcurl` / `libexpat` build packages, while preserving signature, checksum and package-identity verification.

**Interface**

- Show input formats only once in Capture settings, using the existing dropdown instead of repeating its choices as radio buttons. Selection still applies immediately.

Full changelog: [v1.0.0-rc.2...v1.0.0](https://github.com/Anthodev/furami/compare/v1.0.0-rc.2...v1.0.0)

## [1.0.0-rc.2] - 2026-10-18

### 🔄 Changes

**AppImage**

- Apply the bundled FFmpeg patch automatically during a rebuild and verify it against a retained checksum; a mismatch rejects the build. This concerns only the privately bundled FFmpeg, never the FFmpeg installed on the host.
- Include the patch in the AppImage notices and corresponding source materials, and retain its application record in build provenance so future builds can verify and reconstruct the bundled changes.

### 🐛 Fixes

**Capture**

- Prioritize a recent video image instead of replaying older queued frames, addressing capture startup lag caused by accumulated frames. Each V4L2 read discards older completed frames within a bounded drain, without adding frame copies.
- Keep the packet buffer valid when the decoder still holds frames while capture shuts down, fixing a crash in the new freshness path.

Full changelog: [v1.0.0-rc.1...v1.0.0-rc.2](https://github.com/Anthodev/furami/compare/v1.0.0-rc.1...v1.0.0-rc.2)

## [1.0.0-rc.1] - 2026-10-18

First release candidate for `1.0.0`.

### 🔄 Changes

**Interface**

- Use English throughout the interface, including controls, settings, status and error messages, and accessibility descriptions. Keep the label **Framerate** and display fractional FPS with a decimal point.

### 🐛 Fixes

**Interface**

- Prevent compositor borders and shadows around the three transparent control windows under XWayland, and explicitly activate clicked or touched controls so subsequent keyboard input reaches them ([#25](https://github.com/Anthodev/furami/issues/25)).

Full changelog: [v0.1.0-rc.4...v1.0.0-rc.1](https://github.com/Anthodev/furami/compare/v0.1.0-rc.4...v1.0.0-rc.1)

## [0.1.0-rc.4] - 2026-10-17

### 🐛 Fixes

- Fix an intermittent `SendError` in the captured-renderer CI regression test by keeping its driver channel alive through cleanup. Product behavior is unchanged ([#25](https://github.com/Anthodev/furami/issues/25)).

## [0.1.0-rc.3] - 2026-10-17

### 🐛 Fixes

- Build the AppImage application from a private writable copy of the verified source snapshot instead of the read-only checkout, so CXX-Qt can generate its QML language-server configuration on clean CI checkouts without importing ignored developer files or touching the checkout. A successful fresh CI build was not established for this candidate ([#25](https://github.com/Anthodev/furami/issues/25)).

## [0.1.0-rc.2] - 2026-10-17

The primary AppImage build failure behind this candidate was still unresolved.

### 🐛 Fixes

- A failed AppImage CI build now preserves its diagnostic logs instead of aborting evidence collection ([#25](https://github.com/Anthodev/furami/issues/25)).

## [0.1.0-rc.1] - 2026-10-17

Entries combine the feature work merged into `develop` with the release-candidate chain tracked in [#25](https://github.com/Anthodev/furami/issues/25).

### ✨ New Features

**Capture and playback**

- Detect capture cards read-only over UVC, with their physical USB identities, and validate the exact capture mode you pick. The selected mode is checked against the observations that are actually available and contradictions are reported as typed errors, so nothing is silently retried or replaced by another mode; the captured FourCC and the measured cadence are not verified ([#34](https://github.com/Anthodev/furami/pull/34), [#35](https://github.com/Anthodev/furami/pull/35)).
- Pick source, resolution, exact frame rate, input format and optional capture audio in the window, with changes applied immediately and no Apply step. **Auto** ranks `YUYV`, then `NV12`, then `MJPG`; manual overrides are kept ([#38](https://github.com/Anthodev/furami/pull/38), [#47](https://github.com/Anthodev/furami/pull/47), [#48](https://github.com/Anthodev/furami/pull/48)).
- Pause with a confirmed freeze and silence, resume on the console's live scene, adjust volume and mute on Furami's own output, and go fullscreen with the previous geometry and focus restored ([#39](https://github.com/Anthodev/furami/pull/39)).
- Recover the stream from the last applied selection after a device loss, keep video running silently when only audio is lost, and ask when a device match is ambiguous ([#40](https://github.com/Anthodev/furami/pull/40)).

**Audio**

- Capture console audio through one Furami-owned PipeWire loopback: the input source is explicit with no fallback, capture is separate from playback volume and mute, and output routing is either **Auto**, which picks one eligible EasyEffects sink and otherwise the default output and re-resolves as that list changes, or a pinned **Manual** sink that is never replaced — if it disappears, the audio stays silent until you select another output ([#37](https://github.com/Anthodev/furami/pull/37), [#42](https://github.com/Anthodev/furami/pull/42)).

**Video**

- Apply SDR renderer settings as a single all-or-nothing change, verified by read-back and restored once if it fails ([#45](https://github.com/Anthodev/furami/pull/45)).

**Settings and profiles**

- Remember a profile per capture source — resolution, exact frame rate, input format, renderer settings and capture input audio — while output routing, volume, mute, fullscreen, statistics and diagnostic logging stay global ([#41](https://github.com/Anthodev/furami/pull/41), [#48](https://github.com/Anthodev/furami/pull/48)).

**Controls**

- Keep `Space`, `F11` and `Esc` safe in text entry and popups, and step the volume by five points with the wheel over the video or the volume rail ([#51](https://github.com/Anthodev/furami/pull/51)).

**Diagnostics**

- Record bounded diagnostic logs and a sanitized environment and session report, off by default and enabled only by explicit opt-in ([#50](https://github.com/Anthodev/furami/pull/50)).

**Application icon**

- Show the Furami mark as the application icon, embedded in the binary for every window and shipped as the packaged scalable desktop icon with its `.DirIcon` ([#25](https://github.com/Anthodev/furami/issues/25)).

### 🔄 Changes

**Interface**

- Replace the adjacent control panel with the soft Brume ribbon: hover volume and mute, contextual Options, a Catppuccin Macchiato-inspired palette, stream statistics at the bottom left, and controls that hide when idle or another application has focus ([#48](https://github.com/Anthodev/furami/pull/48)).

**Video filters**

- Remove the product video-filter system: catalog discovery, the chain editor and its parameters, filter commands, VF application and proofs, and active/requested filter diagnostics. Renderer settings and their verified changes remain ([#50](https://github.com/Anthodev/furami/pull/50)).
- Migrate saved settings lazily from format 1 and 2 to strict format 3: other profiles and preferences load unchanged, only the retired filter chains are dropped, and the file is rewritten only at the next verified apply or safe close. Older builds refuse format 3 — there is no automatic downgrade, and switching binaries cannot recover the removed chains ([#50](https://github.com/Anthodev/furami/pull/50)).

**Packaging and release**

- feat(packaging): build and audit portable AppImage artifacts ([326ad30](https://github.com/Anthodev/furami/commit/326ad30)) — the image bundles Qt/QML and media libraries, checked build inputs, an actual-image linkage manifest and a source/relink inventory.
- build(packaging): version frozen AppImage runtime recipes ([44605aa](https://github.com/Anthodev/furami/commit/44605aa)).
- ci(packaging): add manual and tag-driven AppImage workflows ([75905ec](https://github.com/Anthodev/furami/commit/75905ec)) — a manual dispatch uploads an unpublished artifact only.
- Prepare the stable and pre-release publication chain for [#25](https://github.com/Anthodev/furami/issues/25): the application version is `0.1.0-rc.1`; the tag workflow accepts `vX.Y.Z` stable and `vX.Y.Z-rc.N` pre-release tags and requires an exact tag/version match; the published asset is named `Furami-v<version>-Linux-x64.AppImage`; and stable tags are marked GitHub **Latest** while pre-releases are not.
- Gate publication on source and license clearance: the pinned Ubuntu terms lock and the Qt module-terms rule feed the source and license guard. The pinned Alpine runtime inputs move to an authenticated refresh — public candidate materials carry the runtime, Furami and Qt sources plus the linked Alpine source closure, while the Alpine binary bootstrap packages and base image stay in a private authenticated cache. Those public assets are therefore **not** a complete offline bootstrap, and the excluded tooling is neither distributed nor declared license-cleared.
- Decide reproducibility with the two-build comparator and its accepted-criteria predicate.
- Let the packaged smoke run without a capture card through a dedicated `--qualification-video` route.
- The asset rename adds no embedded AppImage update information and no `.zsync`.

### 🐛 Fixes

**Startup and capture**

- fix(startup): report unavailable X11 displays before Qt initialization ([d0754ed](https://github.com/Anthodev/furami/commit/d0754ed)).
- Keep `--capture-audio-off` and `--capture-audio-source` session-only when startup has to adapt an incompatible video mode, keep the admitted physical node and USB binding across Restart, Resume, Recovery and Reconnect, and reject malformed Auto settings whose concrete FourCC falls outside the ranked formats ([#47](https://github.com/Anthodev/furami/pull/47), [#48](https://github.com/Anthodev/furami/pull/48)).
- Bind the native root before showing its chrome windows, keep choice rows clear of their radio indicators and long ribbon captions elided, and show frame rates as rounded labels while the exact value stays selected ([#48](https://github.com/Anthodev/furami/pull/48)).

**Renderer and diagnostics**

- Require decoded video to become ready within 10 seconds instead of treating ordinary pre-proof log errors as lost renderer evidence ([#50](https://github.com/Anthodev/furami/pull/50)).
- Open the diagnostics log folder through an isolated `xdg-open` child and report launcher failures after startup without blocking the window ([#50](https://github.com/Anthodev/furami/pull/50)).

**Packaging**

- Ship the verified provider `mpv` inside the existing recursive ELF closure and relocation audit ([#50](https://github.com/Anthodev/furami/pull/50)).
- Stage an executable AppRun, reject non-executable launch entries in the final-image audit, parse empty Deb822 checksum headers, and attribute built-in QML generated metadata through verified vendor backing modules ([326ad30](https://github.com/Anthodev/furami/commit/326ad30), [75905ec](https://github.com/Anthodev/furami/commit/75905ec)).

**CI**

- Keep CI honest: select the GNU BFD linker for the pinned toolchain, wait for real worker retirement in the owner-disconnection regression tests ([#42](https://github.com/Anthodev/furami/pull/42)), and run `cargo fmt --all -- --check` as the first Cargo step ([#43](https://github.com/Anthodev/furami/pull/43)).
- fix(ci): isolate Rust toolchain state per job ([24fb784](https://github.com/Anthodev/furami/commit/24fb784)).
