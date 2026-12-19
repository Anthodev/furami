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

The app sets the filter's `inference_profile` option for each capture.
In the 64-byte Hello packet, word 14 (zero-based) carries the profile:
1 for Normal (up to 1280×720), 2 for Performance (up to 854×480). Word 15
must be zero. An explicit profile takes precedence over the environment.

For qualification and legacy senders only, an omitted option or zero
selects the old behavior: `FURAMI_RIFE_PERFORMANCE=1` uses 640×360,
`480` uses 854×480 and anything else uses 1280×720.

The helper chooses the cap before warm-up and preserves the aspect ratio
with even dimensions. It never enlarges smaller inputs for inference.
With 1920×1080 capture, Performance runs the model on a padded 864×480
tensor. Only generated frames are scaled back up. Originals and output
dimensions do not change.

In explicit Normal ×2, the helper keeps the second input's prepared GPU
tensor between jobs for captures of up to 3,686,400 pixels (2560×1440).
It reuses the tensor only if the next first input matches a private copy
of all three YUV planes byte for byte. The copy takes at most 7,372,800
bytes for 4:2:2. Larger inputs still work without this cache.

The switch needs a build with the matching helper. Do not replace the helper
in an existing installation. The transport admits even dimensions within
a 256 MiB budget for five worst-case 4:2:2 frame slots.
This is a memory bound, not a promise of real-time performance for every size.

Before signalling `Ready`, the helper runs one synthetic inference at the
negotiated geometry and multiplier. This uses the startup deadline, not
the live synthesis budget, and no warm-up frames reach the preview.

From the checkout, test this handshake on a Vulkan device using installed
RIFE 4.6 weights:

```sh
python3 packaging/rife/test-warmup.py /abs/furami-rife-helper /abs/model VULKAN_UUID
```

To check inference geometry and RGB conversion without a GPU, run from
`packaging/rife/`:

```sh
out=$(mktemp -d)
for test in test-inference-size test-yuv; do
    c++ -std=c++17 -O3 yuv.cpp "$test.cpp" -o "$out/$test" && "$out/$test" || exit 1
done
```

## Model installation and licensing

`sources.lock` is the integrity receipt for the compiled toolchain. Model
files are never part of this recipe and are always user-installed after
explicit opt-in. Each executable install carries license notices from
`sources.lock` (`licenses/`), covering the upstream RIFE, ncnn, glslang, and
Furami components compiled into the helper. Model redistribution rights are a
separate upstream question.
