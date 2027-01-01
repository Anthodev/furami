# Furami RIFE helper provider

A production RIFE 4.6 helper built from pinned sources without any bundled
model weights. The result is a single `furami-rife-helper` executable: a
resident inference backend speaking the Furami RIFE wire v1 over inherited
file descriptors. The exact packet layout is defined by `helper.cpp` in this
directory and consumed by the FFmpeg filter in
`packaging/media/patches/ffmpeg-furami-framegen.patch`
(`libavfilter/furami_framegen_rife.c`).

## Build

```sh
bash packaging/rife/build.sh /abs/new-output /abs/source-cache [jobs]
```

The output directory must not exist yet; nothing user-visible is overwritten.
The source cache is shared and never modified except to add exactly one
immutable SHA256-named file per unique `sources.lock` entry, so a seeded cache
builds fully offline. Each build compiles pinned individual RIFE source files
(RIFE 4.6, no TTA paths), the `ncnn` b4ba207c18d3103d6df890c0e3a97b469b196b26
and `glslang` 86ff4bca1ddc7e2262f119c16e7228d0efb67610 archives, and emits a
single ELF with ncnn and glslang compiled in (the GNU runtime stays
dynamically linked). Beyond the pinned Furami media/AppImage build closure
(host curl on a cache miss) the build uses only GNU `patch`.

The helper needs the host `libvulkan.so.1` loader, glibc, `libstdc++.so.6`
and `libgcc_s.so.1` at runtime. Furami supplies sealed descriptors for the
exact `flownet.param` and `flownet.bin` files and selects the Vulkan device
by its exact `VkPhysicalDeviceIDProperties.deviceUUID`.

Keep the x86-64 baseline when compiling the helper. Where supported, the
compiler [selects an AVX2 or default version at runtime](https://gcc.gnu.org/onlinedocs/gcc/Function-Multiversioning.html)
for RGB conversion and vertical blending. Horizontal resizing checks SSSE3
separately and has a scalar fallback. Do not set `-mavx2` or `-march=native`
globally: that would also change the baseline code.

## Inference profiles

The FFmpeg filter sends `inference_profile` in word 14 (zero-based) of
the existing 64-byte `HELLO` packet. Word 15 is reserved and must be zero.

| Value | Profile | Inference cap | Multiplier |
| --- | --- | --- | --- |
| 0 | `Legacy` | Environment (see below) | ×2 or ×4 |
| 1 | `Normal` | 1280×720 | ×2 or ×4 |
| 2 | `Performance` | 854×480 | ×2 or ×4 |
| 3 | `NormalUpscaled` | 1152×648 | ×2 only |
| 4 | `PerformanceUpscaled` | 854×480 | ×2 only |

Only an omitted option or zero honors `FURAMI_RIFE_PERFORMANCE`: `1` selects
640×360, `480` selects 854×480 and anything else selects 1280×720.
With **Upscaling** off (the default), Furami sends 1 or 2. Turning it on
selects 3 or 4 according to **Performance mode**. The helper rejects
profiles 3 and 4 with ×4.

Before warm-up, the helper fits the input within the cap, preserving aspect
ratio and even dimensions. It never enlarges smaller inputs for inference.
For 1920×1080 capture, the padded tensors for profiles 3 and 4 measure
1152×672 and 864×480 respectively. Padding does not change the useful area.

The standard path scales RIFE's `out0` to capture size if needed. Upscaling
uses RIFE 4.6's accumulated motion vectors (`327`) and mask (`332`) to
reconstruct the intermediate frame from the original full-resolution YUV
planes on the GPU. This requires both FP16 and INT8 storage in Vulkan.
With native reconstruction the helper also tries to build the padded
RGB tensor directly from each original YUV buffer. A small table of
integer resize coordinates is uploaded once during warm-up. If this
pipeline cannot be set up, CPU conversion and RGB upload remain available
without giving up native reconstruction.
If native reconstruction is unavailable, the helper uses the standard path
on the same GPU at the selected cap. Neither path changes the original
frames or output dimensions.

At ×2, profiles 1–4 (including classic Performance) cache the second
input's prepared GPU tensor for captures of up to 3,686,400 pixels
(2560×1440). The helper reuses it only if the next first input matches a
private copy of all three YUV planes byte for byte. The copy takes at most
7,372,800 bytes for 4:2:2. Warm-up, Legacy, ×4 and larger inputs bypass
the cache.

These profiles need a build with the matching helper. Do not replace the helper
in an existing installation. The transport admits even dimensions within
a 256 MiB budget for five worst-case 4:2:2 frame slots.
This is a memory bound, not a promise of real-time performance for every size.

## Checks

Before signalling `Ready`, the helper runs one synthetic inference at the
negotiated geometry and multiplier. This uses the startup deadline, not
the live synthesis budget, and no warm-up frames reach the preview.

From the checkout, test this handshake on a Vulkan device using installed
RIFE 4.6 weights:

```sh
python3 packaging/rife/test-warmup.py /abs/furami-rife-helper /abs/model VULKAN_UUID
```

On a GPU with native reconstruction support, add `--require-native` to
check both upscaled profiles in 4:2:0 and 4:2:2. The test uses a YUV colour
that cannot survive a round trip through RGB to distinguish reconstruction
from the standard fallback.

To check inference geometry and RGB conversion without a GPU, run from
`packaging/rife/`:

```sh
out=$(mktemp -d)
for test in test-inference-size test-yuv; do
    c++ -std=c++17 -O3 yuv.cpp "$test.cpp" -o "$out/$test" && "$out/$test" || exit 1
done
c++ -std=c++17 -O3 -DFURAMI_YUV_TEST yuv.cpp test-output.cpp -o "$out/test-output" &&
    "$out/test-output"
```

The output test compares every byte with forced scalar conversion. On AVX2
it also checks the number of pixels processed in SIMD blocks. Run
`"$out/test-output" --bench` on such a CPU for CSV timings of conversion
alone and with resizing to 1440p (four warm-up pairs, then ten AB/BA cycles;
A = scalar, B = automatic dispatch). This measures CPU output, not inference.

To exercise the Vulkan capability checks and compile and inspect the shader
without a GPU, use the same unpacked ncnn (including glslang) and RIFE
sources as `build.sh`. From this checkout's `packaging/rife/` directory:

```sh
out=$(mktemp -d)
cmake -S . -B "$out" -DFURAMI_RIFE_BUILD_TESTS=ON \
    -DFURAMI_NCNN_SOURCE=/abs/ncnn -DFURAMI_RIFE_SOURCE=/abs/rife
cmake --build "$out" --target test-native && "$out/test-native"
```

On a GPU with the required storage support, also compare all three FP16
planes (including padding) against CPU conversion plus upstream preprocessing.
This test accepts the device UUID as 32 hex digits and needs no model:

```sh
cmake --build "$out" --target test-native-pre && "$out/test-native-pre" "${VULKAN_UUID//-/}"
```

## Local profiling

Run synthetic ×2 jobs back to back for profiles 1–4, without capture or
display. This measures helper work, not playback FPS or end-to-end latency.
Do not deploy or redistribute the diagnostic helper.

From the checkout, use the verified `sources.lock` inputs as in `build.sh`:
RIFE files in `/abs/rife`, ncnn unpacked in `/abs/ncnn` and glslang in
`/abs/ncnn/glslang`. On Linux 5.3+, pass the installed RIFE 4.6 model
directory and the Vulkan `deviceUUID` explicitly:

```sh
out=$(mktemp -d)
cmake -S packaging/rife -B "$out" -DCMAKE_BUILD_TYPE=Release \
    -DFURAMI_RIFE_DIAGNOSTICS=ON -DFURAMI_NCNN_SOURCE=/abs/ncnn \
    -DFURAMI_RIFE_SOURCE=/abs/rife
cmake --build "$out" --target furami-rife-helper-diagnostic --parallel 2
python3 packaging/rife/test-warmup.py "$out/furami-rife-helper-diagnostic" \
    /abs/model VULKAN_UUID --profile --samples 100 --size 2560x1440
```

The launcher sets `FURAMI_RIFE_PROFILE=1` for the helper. Add `--yuv422`
for 4:2:2 instead of 4:2:0. `--size` sets the input size, not the inference
cap. `--samples` counts jobs per profile after warm-up. The JSON report
includes cache hits, the actual reconstruction path and whether the
input conversion ran on the CPU or GPU.

On a device with native support, check classic Performance and both
Upscaling profiles against the cache and upload counters in both formats:

```sh
python3 packaging/rife/test-profile.py --check-cache \
    "$out/furami-rife-helper-diagnostic" /abs/model VULKAN_UUID
```

Only exact repeats at ×2 within the pixel limit should hit. The check
covers the limit, a wider frame below it, a frame just over it, ×4,
a first input identical to warm-up and one-byte changes in each plane.
To force only the preparation fallback, configure the diagnostic build
with `-DFURAMI_RIFE_BUILD_TESTS=ON`, build the `test-cpu-pre` target and
repeat the command with `--cpu-preparation` and that helper instead.

- **Timings:** p50, p95 and p99 use nearest rank in microseconds (p95 is
  the 95th smallest of 100 values). Each metric excludes missing values
  from its `count` and reports `null` percentiles if none remain. Check
  `gpu_status` for missing Vulkan timestamps.
- **Overlap:** `total_us` is wall time. `prepare_us` includes input conversion
  and `submit_wait_us` overlaps `gpu_us`. Do not add these timings.
- **Transfers:** `logical_bytes` estimates total upload and download payloads,
  not PCIe traffic or one-time setup. GPU preparation uploads just YUV;
  CPU preparation with native reconstruction uploads both YUV and RGB.
  Vulkan timestamps bracket command groups; neither
  `gpu_prepare_us` nor `gpu_download_us` isolates transfer time.

Check the counters and reporting without a GPU or model:

```sh
out=$(mktemp -d)
c++ -std=c++17 packaging/rife/profile-unit.cpp -o "$out/profile-unit" &&
    "$out/profile-unit"
python3 packaging/rife/test-profile.py
```

## Model installation and licensing

`sources.lock` is the integrity receipt for the compiled toolchain. Model
files are never part of this recipe and are always user-installed after
explicit opt-in. Each executable install carries license notices from
`sources.lock` (`licenses/`), covering the upstream RIFE, ncnn, glslang, and
Furami components compiled into the helper. Model redistribution rights are a
separate upstream question.
