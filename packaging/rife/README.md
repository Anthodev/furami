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
If native reconstruction is unavailable, the helper uses the standard path
on the same GPU at the selected cap. Neither path changes the original
frames or output dimensions.

In ×2 profiles 1, 3 and 4, the helper caches the second input's prepared
GPU tensor for captures of up to 3,686,400 pixels
(2560×1440). It reuses the tensor only if the next first input matches a
private copy of all three YUV planes byte for byte. The copy takes at most
7,372,800 bytes for 4:2:2. Larger inputs still work without this cache.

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
```

To exercise the Vulkan capability checks and compile and inspect the shader
without a GPU, use the same unpacked ncnn (including glslang) and RIFE
sources as `build.sh`. From this checkout's `packaging/rife/` directory:

```sh
out=$(mktemp -d)
cmake -S . -B "$out" -DFURAMI_RIFE_BUILD_TESTS=ON \
    -DFURAMI_NCNN_SOURCE=/abs/ncnn -DFURAMI_RIFE_SOURCE=/abs/rife
cmake --build "$out" --target test-native && "$out/test-native"
```

## Model installation and licensing

`sources.lock` is the integrity receipt for the compiled toolchain. Model
files are never part of this recipe and are always user-installed after
explicit opt-in. Each executable install carries license notices from
`sources.lock` (`licenses/`), covering the upstream RIFE, ncnn, glslang, and
Furami components compiled into the helper. Model redistribution rights are a
separate upstream question.
