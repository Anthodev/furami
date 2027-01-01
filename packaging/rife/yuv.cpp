#include "yuv.h"

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <string_view>

#if defined(__x86_64__) && (defined(__GNUC__) || defined(__clang__))
#include <immintrin.h>
#define FURAMI_AVX2 1
#define FURAMI_SSSE3 1
#endif

// Runtime dispatch requires IFUNC support. Keep the portable CPU baseline.
#if defined(__x86_64__) && defined(__GLIBC__) && defined(__has_attribute)
#if __has_attribute(target_clones)
#define FURAMI_AVX2_CLONES __attribute__((target_clones("default", "avx2")))
#endif
#endif
#ifndef FURAMI_AVX2_CLONES
#define FURAMI_AVX2_CLONES
#endif

namespace furami {
#ifdef FURAMI_YUV_TEST
extern bool force_scalar;
extern std::size_t vector_pixels;
#endif
namespace {

// Compute Q8 taps on the CPU for both paths. FP32 coordinates can change
// which side of a half-integer a sample falls on.
struct ResizeAxis {
    const double step, bias, last;

    ResizeAxis(int from, int to, double offset)
        : step(double(from) / to), bias(offset * (step - 1.0)), last(from - 1) {}

    ResizeTap operator()(int i) const {
        const double coord = std::clamp(i * step + bias, 0.0, last);
        const int lo = int(coord);
        return {lo, int(std::lround((coord - lo) * 256.0))};
    }
};

double chroma_offset_x(Layout from) { return 0.25 + from.chroma_x / 512.0; }
double chroma_offset_y(Layout from) { return (0.5 + from.chroma_y / 256.0) / from.chroma_rows; }

// Choose the inference cap once, before warm-up. Never upscale smaller inputs.
Size inference_size(Size input, InferenceProfile profile) {
    constexpr Size performance{854, 480};
    Size cap{1280, 720};
    if (profile == InferenceProfile::NormalUpscaled) {
        cap = {1152, 648};
    } else if (profile == InferenceProfile::Performance ||
               profile == InferenceProfile::PerformanceUpscaled) {
        cap = performance;
    } else if (profile == InferenceProfile::Legacy) {
        const char* value = std::getenv("FURAMI_RIFE_PERFORMANCE");
        const std::string_view mode = value ? value : "";
        if (mode == "1")
            cap = {640, 360};
        else if (mode == "480")
            cap = performance;
    }
    if (input.width <= cap.width && input.height <= cap.height)
        return input;
    const int64_t by_width = (int64_t(input.height) * cap.width / input.width) & ~INT64_C(1);
    if (by_width <= cap.height)
        return {cap.width, std::max(2, int(by_width))};
    return {std::max(2, int(int64_t(input.width) * cap.height / input.height) & ~1), cap.height};
}

inline uint8_t clamp_u8(int v) {
    return static_cast<uint8_t>(v < 0 ? 0 : (v > 255 ? 255 : v));
}

inline uint8_t clamp_range(int v, int lo, int hi) {
    return static_cast<uint8_t>(v < lo ? lo : (v > hi ? hi : v));
}

constexpr int offset_quarter(double offset) {
    if (offset == 0.25)
        return 1;
    if (offset == 0.5)
        return 2;
    if (offset == 0.75)
        return 3;
    return 0;
}

template <int Ox, int Oy>
struct QuarterPair {
    static constexpr int x = Ox;
    static constexpr int y = Oy;
};

template <typename Fn>
bool dispatch_offsets(double offset_x, double offset_y, Fn&& fn) {
    switch (offset_quarter(offset_x) * 4 + offset_quarter(offset_y)) {
    case 1 * 4 + 1:
        fn(QuarterPair<1, 1>{});
        return true;
    case 1 * 4 + 2:
        fn(QuarterPair<1, 2>{});
        return true;
    case 1 * 4 + 3:
        fn(QuarterPair<1, 3>{});
        return true;
    case 2 * 4 + 1:
        fn(QuarterPair<2, 1>{});
        return true;
    case 2 * 4 + 2:
        fn(QuarterPair<2, 2>{});
        return true;
    case 2 * 4 + 3:
        fn(QuarterPair<2, 3>{});
        return true;
    default:
        return false;
    }
}

constexpr uint32_t weight12(int num) {
    return static_cast<uint32_t>((num * 256 + 6) / 12);
}

inline void copy_scaled_row(const uint16_t* __restrict src, uint8_t* __restrict dst, int bw) {
    for (int c = 0; c < bw; ++c)
        dst[c] = static_cast<uint8_t>((src[c] + 128) >> 8);
}

inline void blend_scaled_rows(const uint16_t* __restrict a, const uint16_t* __restrict b,
                              uint32_t wa, uint32_t wb, uint8_t* __restrict dst, int bw) {
    for (int c = 0; c < bw; ++c)
        dst[c] = static_cast<uint8_t>((a[c] * wa + b[c] * wb + 32768) >> 16);
}

template <int Ox, int Oy>
void downscale2x(const uint8_t* __restrict src, int aw, int bh, uint8_t* __restrict dst, int bw) {
    constexpr int wx0 = 4 - Ox, wx1 = Ox;
    constexpr int wy0 = 4 - Oy, wy1 = Oy;
    for (int row = 0; row < bh; ++row) {
        const uint8_t* s0 = src + std::size_t(2 * row) * aw;
        const uint8_t* s1 = s0 + aw;
        uint8_t* d = dst + std::size_t(row) * bw;
        for (int col = 0; col < bw; ++col) {
            const int x = 2 * col;
            const int a0 = s0[x] * wx0 + s0[x + 1] * wx1;
            const int a1 = s1[x] * wx0 + s1[x + 1] * wx1;
            d[col] = static_cast<uint8_t>((a0 * wy0 + a1 * wy1 + 8) >> 4);
        }
    }
}

template <int Ox, int Oy>
void upscale2x(const uint8_t* __restrict src, int aw, int ah,
               uint8_t* __restrict dst, int bw, int bh,
               std::vector<uint16_t>& r0, std::vector<uint16_t>& r1) {
    auto hrow = [&](int sy, uint16_t* __restrict out) {
        const uint8_t* s = src + std::size_t(sy) * aw;
        out[0] = static_cast<uint16_t>(s[0] * 8);
        if (aw > 1) {
            out[1] = static_cast<uint16_t>(s[0] * (4 + Ox) + s[1] * (4 - Ox));
            for (int j = 1; j < aw - 1; ++j) {
                out[2 * j] = static_cast<uint16_t>(s[j - 1] * Ox + s[j] * (8 - Ox));
                out[2 * j + 1] = static_cast<uint16_t>(s[j] * (4 + Ox) + s[j + 1] * (4 - Ox));
            }
            out[2 * (aw - 1)] = static_cast<uint16_t>(s[aw - 2] * Ox + s[aw - 1] * (8 - Ox));
            out[2 * (aw - 1) + 1] = static_cast<uint16_t>(s[aw - 1] * 8);
        } else {
            out[1] = out[0];
        }
    };
    hrow(0, r0.data());
    for (int c = 0; c < bw; ++c)
        dst[c] = static_cast<uint8_t>((r0[c] + 4) >> 3);
    uint16_t* prev = r0.data();
    uint16_t* curr = r1.data();
    for (int j = 1; j < ah; ++j) {
        hrow(j, curr);
        uint8_t* d_up = dst + std::size_t(2 * j - 1) * bw;
        uint8_t* d_dn = d_up + bw;
        for (int c = 0; c < bw; ++c) {
            const int p = prev[c], q = curr[c];
            d_up[c] = static_cast<uint8_t>((p * (4 + Oy) + q * (4 - Oy) + 32) >> 6);
            d_dn[c] = static_cast<uint8_t>((p * Oy + q * (8 - Oy) + 32) >> 6);
        }
        std::swap(prev, curr);
    }
    uint8_t* last = dst + std::size_t(bh - 1) * bw;
    for (int c = 0; c < bw; ++c)
        last[c] = static_cast<uint8_t>((prev[c] + 4) >> 3);
}

template <int Ox, int Oy>
void downscale3to2(const uint8_t* __restrict src, int aw,
                   uint8_t* __restrict dst, int bw, int bh,
                   std::vector<uint16_t>& r0, std::vector<uint16_t>& r1) {
    const int groups_y = bh / 2;
    const int groups_x = bw / 2;
    uint16_t* b0 = r0.data();
    uint16_t* b1 = r1.data();
    auto h3to2 = [groups_x](const uint16_t* __restrict r, uint8_t* __restrict d) {
        for (int j = 0; j < groups_x; ++j) {
            const int x = 3 * j;
            d[2 * j] = static_cast<uint8_t>((r[x] * (8 - Ox) + r[x + 1] * Ox + 32) >> 6);
            d[2 * j + 1] = static_cast<uint8_t>((r[x + 1] * (4 - Ox) + r[x + 2] * (4 + Ox) + 32) >> 6);
        }
    };
    for (int k = 0; k < groups_y; ++k) {
        const uint8_t* s0 = src + std::size_t(3 * k) * aw;
        const uint8_t* s1 = s0 + aw;
        const uint8_t* s2 = s1 + aw;
        for (int c = 0; c < aw; ++c) {
            b0[c] = static_cast<uint16_t>(s0[c] * (8 - Oy) + s1[c] * Oy);
            b1[c] = static_cast<uint16_t>(s1[c] * (4 - Oy) + s2[c] * (4 + Oy));
        }
        uint8_t* d0 = dst + std::size_t(2 * k) * bw;
        h3to2(b0, d0);
        h3to2(b1, d0 + bw);
    }
}

template <int Ox, int Oy>
void upscale2to3(const uint8_t* __restrict src, int aw, int ah,
                 uint8_t* __restrict dst, int bw, int bh,
                 std::vector<uint16_t>& r0, std::vector<uint16_t>& r1) {
    constexpr uint32_t x_a0 = weight12(Ox), x_a1 = weight12(12 - Ox);
    constexpr uint32_t x_b0 = weight12(4 + Ox), x_b1 = weight12(8 - Ox);
    constexpr uint32_t x_c0 = weight12(8 + Ox), x_c1 = weight12(4 - Ox);
    const int groups_x = aw / 2;
    auto hrow = [&](int sy, uint16_t* __restrict out) {
        const uint8_t* s = src + std::size_t(sy) * aw;
        out[0] = static_cast<uint16_t>(s[0] * 256);
        out[1] = static_cast<uint16_t>(s[0] * x_b0 + s[1] * x_b1);
        for (int k = 1; k < groups_x; ++k) {
            const int x = 2 * k;
            out[3 * k - 1] = static_cast<uint16_t>(s[x - 1] * x_c0 + s[x] * x_c1);
            out[3 * k] = static_cast<uint16_t>(s[x - 1] * x_a0 + s[x] * x_a1);
            out[3 * k + 1] = static_cast<uint16_t>(s[x] * x_b0 + s[x + 1] * x_b1);
        }
        out[bw - 1] = static_cast<uint16_t>(s[aw - 1] * 256);
    };
    constexpr uint32_t y_a0 = weight12(Oy), y_a1 = weight12(12 - Oy);
    constexpr uint32_t y_b0 = weight12(4 + Oy), y_b1 = weight12(8 - Oy);
    constexpr uint32_t y_c0 = weight12(8 + Oy), y_c1 = weight12(4 - Oy);
    uint16_t* curr = r0.data();
    uint16_t* prev = r1.data();
    hrow(0, curr);
    hrow(1, prev);
    copy_scaled_row(curr, dst, bw);
    blend_scaled_rows(curr, prev, y_b0, y_b1, dst + bw, bw);
    const int groups_y = ah / 2;
    for (int k = 1; k < groups_y; ++k) {
        hrow(2 * k, curr);
        uint8_t* d = dst + std::size_t(3 * k - 1) * bw;
        blend_scaled_rows(prev, curr, y_c0, y_c1, d, bw);
        blend_scaled_rows(prev, curr, y_a0, y_a1, d + bw, bw);
        hrow(2 * k + 1, prev);
        blend_scaled_rows(curr, prev, y_b0, y_b1, d + 2 * bw, bw);
    }
    copy_scaled_row(prev, dst + std::size_t(bh - 1) * bw, bw);
}

template <int Ox, int Oy>
void downscale3x(const uint8_t* __restrict src, int aw, int bh, uint8_t* __restrict dst, int bw) {
    constexpr int y_off = Oy == 1 ? 0 : 1;
    for (int row = 0; row < bh; ++row) {
        const uint8_t* s0 = src + std::size_t(3 * row + y_off) * aw;
        uint8_t* d = dst + std::size_t(row) * bw;
        if constexpr (Oy == 2) {
            if constexpr (Ox == 2) {
                for (int col = 0; col < bw; ++col)
                    d[col] = s0[3 * col + 1];
            } else {
                for (int col = 0; col < bw; ++col)
                    d[col] = static_cast<uint8_t>((s0[3 * col] + s0[3 * col + 1] + 1) >> 1);
            }
        } else {
            const uint8_t* s1 = s0 + aw;
            if constexpr (Ox == 2) {
                for (int col = 0; col < bw; ++col)
                    d[col] = static_cast<uint8_t>((s0[3 * col + 1] + s1[3 * col + 1] + 1) >> 1);
            } else {
                for (int col = 0; col < bw; ++col) {
                    const int x = 3 * col;
                    d[col] = static_cast<uint8_t>((s0[x] + s0[x + 1] + s1[x] + s1[x + 1] + 2) >> 2);
                }
            }
        }
    }
}

template <int Ox, int Oy>
void upscale3x(const uint8_t* __restrict src, int aw, int ah,
               uint8_t* __restrict dst, int bw, int bh,
               std::vector<uint16_t>& r0, std::vector<uint16_t>& r1) {
    constexpr uint32_t x_1 = weight12(2), x_2 = weight12(4), x_3 = weight12(6);
    constexpr uint32_t x_4 = weight12(8), x_5 = weight12(10);
    auto hrow = [&](int sy, uint16_t* __restrict out) {
        const uint8_t* s = src + std::size_t(sy) * aw;
        if (aw == 1) {
            const uint16_t v = static_cast<uint16_t>(s[0] * 256);
            out[0] = out[1] = out[2] = v;
            return;
        }
        out[0] = static_cast<uint16_t>(s[0] * 256);
        if constexpr (Ox == 2) {
            out[1] = static_cast<uint16_t>(s[0] * 256);
            out[2] = static_cast<uint16_t>(s[0] * x_4 + s[1] * x_2);
            for (int j = 1; j < aw - 1; ++j) {
                out[3 * j] = static_cast<uint16_t>(s[j - 1] * x_2 + s[j] * x_4);
                out[3 * j + 1] = static_cast<uint16_t>(s[j] * 256);
                out[3 * j + 2] = static_cast<uint16_t>(s[j] * x_4 + s[j + 1] * x_2);
            }
            out[3 * (aw - 1)] = static_cast<uint16_t>(s[aw - 2] * x_2 + s[aw - 1] * x_4);
            out[3 * (aw - 1) + 1] = static_cast<uint16_t>(s[aw - 1] * 256);
            out[3 * (aw - 1) + 2] = static_cast<uint16_t>(s[aw - 1] * 256);
        } else {
            out[1] = static_cast<uint16_t>(s[0] * x_5 + s[1] * x_1);
            out[2] = static_cast<uint16_t>(s[0] * x_3 + s[1] * x_3);
            for (int j = 1; j < aw - 1; ++j) {
                out[3 * j] = static_cast<uint16_t>(s[j - 1] * x_1 + s[j] * x_5);
                out[3 * j + 1] = static_cast<uint16_t>(s[j] * x_5 + s[j + 1] * x_1);
                out[3 * j + 2] = static_cast<uint16_t>(s[j] * x_3 + s[j + 1] * x_3);
            }
            out[3 * (aw - 1)] = static_cast<uint16_t>(s[aw - 2] * x_1 + s[aw - 1] * x_5);
            out[3 * (aw - 1) + 1] = static_cast<uint16_t>(s[aw - 1] * 256);
            out[3 * (aw - 1) + 2] = static_cast<uint16_t>(s[aw - 1] * 256);
        }
    };
    uint16_t* prev = r0.data();
    uint16_t* curr = r1.data();
    hrow(0, prev);
    copy_scaled_row(prev, dst, bw);
    if constexpr (Oy != 1)
        copy_scaled_row(prev, dst + bw, bw);
    for (int j = 1; j < ah; ++j) {
        hrow(j, curr);
        if constexpr (Oy == 1) {
            uint8_t* d = dst + std::size_t(3 * j - 2) * bw;
            blend_scaled_rows(prev, curr, x_5, x_1, d, bw);
            blend_scaled_rows(prev, curr, x_3, x_3, d + bw, bw);
            blend_scaled_rows(prev, curr, x_1, x_5, d + 2 * bw, bw);
        } else if constexpr (Oy == 2) {
            uint8_t* d = dst + std::size_t(3 * j - 1) * bw;
            blend_scaled_rows(prev, curr, x_4, x_2, d, bw);
            blend_scaled_rows(prev, curr, x_2, x_4, d + bw, bw);
            copy_scaled_row(curr, d + 2 * bw, bw);
        } else {
            uint8_t* d = dst + std::size_t(3 * j - 1) * bw;
            blend_scaled_rows(prev, curr, x_5, x_1, d, bw);
            blend_scaled_rows(prev, curr, x_3, x_3, d + bw, bw);
            blend_scaled_rows(prev, curr, x_1, x_5, d + 2 * bw, bw);
        }
        std::swap(prev, curr);
    }
    if constexpr (Oy == 1)
        copy_scaled_row(prev, dst + std::size_t(bh - 2) * bw, bw);
    copy_scaled_row(prev, dst + std::size_t(bh - 1) * bw, bw);
}

#ifdef FURAMI_SSSE3
// Gather eight (lo, hi) byte pairs using one shuffle mask.
struct HorizontalBlock {
    int start[2];
    uint8_t mask[16];
    uint16_t weight[8];
};

template <bool SingleLoad>
__attribute__((target("ssse3")))
void filter_blocks(const uint8_t* src, uint16_t* out, const HorizontalBlock* blocks, int count) {
    for (int i = 0; i < count; ++i) {
        const auto& b = blocks[i];
        const auto mask = _mm_loadu_si128(reinterpret_cast<const __m128i*>(b.mask));
        const auto a = _mm_loadu_si128(reinterpret_cast<const __m128i*>(src + b.start[0]));
        auto pairs = _mm_shuffle_epi8(a, mask);
        if constexpr (!SingleLoad) {
            const auto c = _mm_loadu_si128(reinterpret_cast<const __m128i*>(src + b.start[1]));
            pairs = _mm_unpacklo_epi64(pairs, _mm_srli_si128(_mm_shuffle_epi8(c, mask), 8));
        }
        // lo * 256 + (hi - lo) * w1. The difference fits in signed 16 bits;
        // modular multiply/add is exact since the final result fits in uint16_t.
        const auto diff = _mm_maddubs_epi16(pairs, _mm_set1_epi16(0x01ff));
        const auto w1 = _mm_loadu_si128(reinterpret_cast<const __m128i*>(b.weight));
        const auto sum = _mm_add_epi16(_mm_slli_epi16(pairs, 8), _mm_mullo_epi16(diff, w1));
        _mm_storeu_si128(reinterpret_cast<__m128i*>(out + 8 * i), sum);
    }
}
#endif

// Keep the fixed-ratio callers inlined with their constant coefficients.
FURAMI_AVX2_CLONES
void blend_generic(const uint16_t* __restrict a, const uint16_t* __restrict b,
                   uint32_t wa, uint32_t wb, uint8_t* __restrict dst, int bw) {
    blend_scaled_rows(a, b, wa, wb, dst, bw);
}

template <typename Tap>
void resize_plane(const uint8_t* __restrict src, int aw, int ah,
                  uint8_t* __restrict dst, int bw, int bh,
                  double offset_x, double offset_y,
                  std::vector<Tap>& x_taps,
                  std::vector<uint16_t>& row0, std::vector<uint16_t>& row1) {
    if (aw == bw * 2 && ah == bh * 2 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            downscale2x<p.x, p.y>(src, aw, bh, dst, bw);
        }))
        return;
    if (bw == aw * 2 && bh == ah * 2 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            upscale2x<p.x, p.y>(src, aw, ah, dst, bw, bh, row0, row1);
        }))
        return;
    if (aw * 2 == bw * 3 && ah * 2 == bh * 3 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            downscale3to2<p.x, p.y>(src, aw, dst, bw, bh, row0, row1);
        }))
        return;
    if (aw * 3 == bw * 2 && ah * 3 == bh * 2 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            upscale2to3<p.x, p.y>(src, aw, ah, dst, bw, bh, row0, row1);
        }))
        return;
    if (aw == bw * 3 && ah == bh * 3 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            downscale3x<p.x, p.y>(src, aw, bh, dst, bw);
        }))
        return;
    if (bw == aw * 3 && bh == ah * 3 &&
        dispatch_offsets(offset_x, offset_y, [&](auto p) {
            upscale3x<p.x, p.y>(src, aw, ah, dst, bw, bh, row0, row1);
        }))
        return;

    const ResizeAxis x_axis(aw, bw, offset_x);
    for (int col = 0; col < bw; ++col) {
        const auto [lo, w1] = x_axis(col);
        const int hi = lo + 1 < aw ? lo + 1 : aw - 1;
        x_taps[col] = {lo, hi, static_cast<uint16_t>(256 - w1), static_cast<uint16_t>(w1)};
    }
    int vector_width = 0;
#ifdef FURAMI_SSSE3
    constexpr int max_width = 4096; // Bound the stack scratch; wider planes stay scalar.
    HorizontalBlock blocks[max_width / 8];
    // Eight pairs fit one load at dx <= 2 (7 * 2 + 2 bytes); otherwise
    // four pairs fit each of two loads at dx <= 4 (3 * 4 + 2 bytes).
    // Clamp each load, not its taps, so even the last read stays in the row.
    const double dx = x_axis.step;
    const bool single_load = dx <= 2;
    if (aw >= 16 && bw <= max_width && dx <= 4 && __builtin_cpu_supports("ssse3")) {
        vector_width = bw / 8 * 8;
        for (int col = 0; col < vector_width; col += 8) {
            auto& block = blocks[col / 8];
            block.start[0] = std::min(x_taps[col].lo, aw - 16);
            block.start[1] = single_load ? block.start[0] : std::min(x_taps[col + 4].lo, aw - 16);
            for (int k = 0; k < 8; ++k) {
                const auto& tap = x_taps[col + k];
                block.mask[2 * k] = tap.lo - block.start[k / 4];
                block.mask[2 * k + 1] = tap.hi - block.start[k / 4];
                block.weight[k] = tap.w1;
            }
        }
    }
#endif
    auto filter_row = [&](int sy, uint16_t* __restrict out) {
        const uint8_t* s = src + std::size_t(sy) * aw;
        const Tap* xt = x_taps.data();
#ifdef FURAMI_SSSE3
        if (vector_width) {
            if (single_load)
                filter_blocks<true>(s, out, blocks, vector_width / 8);
            else
                filter_blocks<false>(s, out, blocks, vector_width / 8);
        }
#endif
        for (int col = vector_width; col < bw; ++col)
            out[col] = static_cast<uint16_t>(s[xt[col].lo] * xt[col].w0 + s[xt[col].hi] * xt[col].w1);
    };
    int cached0 = -1, cached1 = -1;
    const ResizeAxis y_axis(ah, bh, offset_y);
    for (int row = 0; row < bh; ++row) {
        const auto [y0, weight] = y_axis(row);
        const int y1 = y0 + 1 < ah ? y0 + 1 : ah - 1;
        const uint32_t wy1 = weight;
        const uint32_t wy0 = 256 - wy1;
        uint16_t* b0;
        if (y0 == cached0) {
            b0 = row0.data();
        } else if (y0 == cached1) {
            b0 = row1.data();
        } else if (cached1 != y1) {
            filter_row(y0, row1.data());
            cached1 = y0;
            b0 = row1.data();
        } else {
            filter_row(y0, row0.data());
            cached0 = y0;
            b0 = row0.data();
        }
        uint8_t* d = dst + std::size_t(row) * bw;
        if (wy1 == 0) {
            copy_scaled_row(b0, d, bw);
            continue;
        }
        uint16_t* b1;
        if (y1 == cached0) {
            b1 = row0.data();
        } else if (y1 == cached1) {
            b1 = row1.data();
        } else if (b0 == row0.data()) {
            filter_row(y1, row1.data());
            cached1 = y1;
            b1 = row1.data();
        } else {
            filter_row(y1, row0.data());
            cached0 = y1;
            b1 = row0.data();
        }
        blend_generic(b0, b1, wy0, wy1, d, bw);
    }
}

template <typename Tap>
void resize_planes(const uint8_t* source, Layout from, uint8_t* dest, Layout to,
                   std::vector<Tap>& x_taps,
                   std::vector<uint16_t>& row0, std::vector<uint16_t>& row1) {
    const auto a = from.size;
    const auto b = to.size;
    resize_plane(source, a.width, a.height, dest, b.width, b.height, 0.5, 0.5, x_taps, row0, row1);
    source += a.pixels();
    dest += b.pixels();
    const int aw = a.width / 2, ah = a.height / from.chroma_rows;
    const int bw = b.width / 2, bh = b.height / to.chroma_rows;
    // A dest chroma cell covers 2 source luma columns/rows and is sited at
    // luma center 0.5 + chroma/256 inside it. Bilinear plane resampling maps
    // a dest cell x to source cell x * ratio + offset(ratio, siting), with
    // offset (1/4 + chroma_x/512) for x and (1/2 + chroma_y/256)/rows for y.
    const double offset_x = chroma_offset_x(from);
    const double offset_y = chroma_offset_y(from);
    const std::size_t a_chroma = std::size_t(aw) * ah;
    const std::size_t b_chroma = std::size_t(bw) * bh;
    resize_plane(source, aw, ah, dest, bw, bh, offset_x, offset_y, x_taps, row0, row1);
    resize_plane(source + a_chroma, aw, ah, dest + b_chroma, bw, bh, offset_x, offset_y, x_taps, row0, row1);
}

} // namespace

std::vector<ResizeTap> resize_taps(Layout wire, Size size) {
    std::vector<ResizeTap> taps;
    const auto append = [&](int from, int to, double offset) {
        const ResizeAxis axis(from, to, offset);
        for (int i = 0; i < to; ++i)
            taps.push_back(axis(i));
    };
    append(wire.size.width, size.width, 0.5);
    append(wire.size.height, size.height, 0.5);
    append(wire.size.width / 2, size.width / 2, chroma_offset_x(wire));
    append(wire.size.height / wire.chroma_rows, size.height / wire.chroma_rows, chroma_offset_y(wire));
    return taps;
}

RgbCoefficients rgb_coefficients(Layout layout) {
    const double kr = layout.bt709 ? 0.2126 : 0.299;
    const double kb = layout.bt709 ? 0.0722 : 0.114;
    const double kg = 1.0 - kr - kb;
    const int y0 = layout.full_range ? 0 : 16;
    const int y1 = layout.full_range ? 255 : 235;
    const int c0 = y0;
    const int c1 = layout.full_range ? 255 : 240;
    const double yl = 255.0 / (y1 - y0), cl = 255.0 / (c1 - c0);
    const double red = 2.0 * (1.0 - kr) * cl, blue = 2.0 * (1.0 - kb) * cl;
    const double gu = -kb * blue / kg, gv = -kr * red / kg;

    const int32_t c_y = static_cast<int32_t>(std::lround(yl * 16384.0));
    const int32_t c_rv = static_cast<int32_t>(std::lround(red * 1024.0));
    const int32_t c_gu = static_cast<int32_t>(std::lround(gu * 1024.0));
    const int32_t c_gv = static_cast<int32_t>(std::lround(gv * 1024.0));
    const int32_t c_bu = static_cast<int32_t>(std::lround(blue * 1024.0));
    return {y0, c_y, c_rv, c_gu, c_gv, c_bu};
}

namespace {

// Let the compiler vectorize the RGB24 stores on AVX2.
FURAMI_AVX2_CLONES
void to_rgb(const uint8_t* __restrict source, Layout layout, uint8_t* __restrict rgb,
            std::vector<int16_t>& u_line, std::vector<int16_t>& v_line) {
    const auto [y0, c_y, c_rv, c_gu, c_gv, c_bu] = rgb_coefficients(layout);

    const int width = layout.size.width;
    const int height = layout.size.height;
    const int cw = width / 2, ch = height / layout.chroma_rows;
    const uint8_t* u_plane = source + layout.size.pixels();
    const uint8_t* v_plane = u_plane + std::size_t(cw) * ch;
    const double shift_y = layout.chroma_y / 256.0;
    const bool center_x = layout.chroma_x == 128;

    for (int row = 0; row < height; ++row) {
        const double cy = std::clamp((row - shift_y) / layout.chroma_rows, 0.0, double(ch - 1));
        const int y_lo = int(cy);
        const int y_hi = y_lo + 1 < ch ? y_lo + 1 : ch - 1;
        const int wy1 = int(std::lround((cy - y_lo) * 4.0));
        const int wy0 = 4 - wy1;
        const uint8_t* u0 = u_plane + std::size_t(y_lo) * cw;
        const uint8_t* u1 = u_plane + std::size_t(y_hi) * cw;
        const uint8_t* v0 = v_plane + std::size_t(y_lo) * cw;
        const uint8_t* v1 = v_plane + std::size_t(y_hi) * cw;
        int16_t* ul = u_line.data() + 1;
        int16_t* vl = v_line.data() + 1;
        if (wy1 == 0) {
            for (int j = 0; j < cw; ++j) {
                ul[j] = static_cast<int16_t>((int(u0[j]) - 128) * 4);
                vl[j] = static_cast<int16_t>((int(v0[j]) - 128) * 4);
            }
        } else {
            for (int j = 0; j < cw; ++j) {
                ul[j] = static_cast<int16_t>(u0[j] * wy0 + u1[j] * wy1 - 512);
                vl[j] = static_cast<int16_t>(v0[j] * wy0 + v1[j] * wy1 - 512);
            }
        }
        // Replicate the two edge samples once per row so the horizontal
        // filter has constant offsets, including for a one-sample plane.
        ul[-1] = ul[0];
        vl[-1] = vl[0];
        ul[cw] = ul[cw - 1];
        vl[cw] = vl[cw - 1];
        const uint8_t* y_row = source + std::size_t(row) * width;
        uint8_t* out = rgb + std::size_t(row) * width * 3;
        if (!center_x) {
            for (int j = 0; j < cw; ++j) {
                const int jn = j + 1;
                const int32_t cb0 = ul[j] * 4, cr0 = vl[j] * 4;
                const int32_t yy0 = (int(y_row[2 * j]) - y0) * c_y + 8192;
                out[6 * j + 0] = clamp_u8((yy0 + c_rv * cr0) >> 14);
                out[6 * j + 1] = clamp_u8((yy0 + c_gu * cb0 + c_gv * cr0) >> 14);
                out[6 * j + 2] = clamp_u8((yy0 + c_bu * cb0) >> 14);

                const int32_t cb1 = (ul[j] + ul[jn]) * 2, cr1 = (vl[j] + vl[jn]) * 2;
                const int32_t yy1 = (int(y_row[2 * j + 1]) - y0) * c_y + 8192;
                out[6 * j + 3] = clamp_u8((yy1 + c_rv * cr1) >> 14);
                out[6 * j + 4] = clamp_u8((yy1 + c_gu * cb1 + c_gv * cr1) >> 14);
                out[6 * j + 5] = clamp_u8((yy1 + c_bu * cb1) >> 14);
            }
        } else {
            for (int j = 0; j < cw; ++j) {
                const int jp = j - 1;
                const int jn = j + 1;
                const int32_t cb0 = ul[jp] + ul[j] * 3, cr0 = vl[jp] + vl[j] * 3;
                const int32_t yy0 = (int(y_row[2 * j]) - y0) * c_y + 8192;
                out[6 * j + 0] = clamp_u8((yy0 + c_rv * cr0) >> 14);
                out[6 * j + 1] = clamp_u8((yy0 + c_gu * cb0 + c_gv * cr0) >> 14);
                out[6 * j + 2] = clamp_u8((yy0 + c_bu * cb0) >> 14);

                const int32_t cb1 = ul[j] * 3 + ul[jn], cr1 = vl[j] * 3 + vl[jn];
                const int32_t yy1 = (int(y_row[2 * j + 1]) - y0) * c_y + 8192;
                out[6 * j + 3] = clamp_u8((yy1 + c_rv * cr1) >> 14);
                out[6 * j + 4] = clamp_u8((yy1 + c_gu * cb1 + c_gv * cr1) >> 14);
                out[6 * j + 5] = clamp_u8((yy1 + c_bu * cb1) >> 14);
            }
        }
    }
}

#ifdef FURAMI_AVX2
struct Rgb8 {
    // One 32-bit lane per pixel: signed 16-bit (R,G) and (B,0) pairs for madd.
    __m256i rg, b;
};

__attribute__((target("avx2")))
inline Rgb8 load_rgb8(const uint8_t* src) {
    // Two overlapping loads cover exactly 24 bytes. Each 128-bit half of
    // pshufb sees four pixels, starting at offset 0 and 4 respectively.
    const auto lo = _mm_loadu_si128(reinterpret_cast<const __m128i*>(src));
    const auto hi = _mm_loadu_si128(reinterpret_cast<const __m128i*>(src + 8));
    const auto bytes = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
    const auto rg = _mm256_setr_epi8(
        0, -1, 1, -1, 3, -1, 4, -1, 6, -1, 7, -1, 9, -1, 10, -1,
        4, -1, 5, -1, 7, -1, 8, -1, 10, -1, 11, -1, 13, -1, 14, -1);
    const auto b = _mm256_setr_epi8(
        2, -1, -1, -1, 5, -1, -1, -1, 8, -1, -1, -1, 11, -1, -1, -1,
        6, -1, -1, -1, 9, -1, -1, -1, 12, -1, -1, -1, 15, -1, -1, -1);
    return {_mm256_shuffle_epi8(bytes, rg), _mm256_shuffle_epi8(bytes, b)};
}

struct Channel {
    int r, g, b, bias, lo, hi;
};

__attribute__((target("avx2")))
inline __m128i convert8(Rgb8 pixels, Channel c) {
    // |coefficient| <= 23436 and each RGB component <= 4 * 255. No intermediate
    // saturation: round only once, with the original Q15 bias and shift.
    const auto rg = _mm256_setr_epi16(c.r, c.g, c.r, c.g, c.r, c.g, c.r, c.g,
                                     c.r, c.g, c.r, c.g, c.r, c.g, c.r, c.g);
    const auto sum = _mm256_add_epi32(_mm256_madd_epi16(pixels.rg, rg),
                                     _mm256_madd_epi16(pixels.b, _mm256_set1_epi32(c.b)));
    const auto rounded = _mm256_srai_epi32(_mm256_add_epi32(sum, _mm256_set1_epi32(c.bias)), 15);
    const auto words = _mm_packs_epi32(_mm256_castsi256_si128(rounded),
                                       _mm256_extracti128_si256(rounded, 1));
    const auto bytes = _mm_packus_epi16(words, words);
    return _mm_min_epu8(_mm_max_epu8(bytes, _mm_set1_epi8(c.lo)), _mm_set1_epi8(c.hi));
}

__attribute__((target("avx2")))
int to_yuv_avx2(const uint8_t* rgb, Layout layout, uint8_t* dest,
                Channel y, Channel u, Channel v) {
    const auto [width, height] = layout.size;
    const int end = width / 8 * 8;
    const auto even = _mm_setr_epi8(0, 2, 4, 6, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
    uint8_t* du = dest + layout.size.pixels();
    uint8_t* dv = du + (layout.bytes() - layout.size.pixels()) / 2;
    for (int row = 0; row < height; row += layout.chroma_rows) {
        for (int col = 0; col < end; col += 8) {
            const auto offset = std::size_t(row) * width + col;
            auto p = load_rgb8(rgb + 3 * offset);
            _mm_storel_epi64(reinterpret_cast<__m128i*>(dest + offset), convert8(p, y));
            if (layout.chroma_rows == 2) {
                const auto q = load_rgb8(rgb + 3 * (offset + width));
                _mm_storel_epi64(reinterpret_cast<__m128i*>(dest + offset + width), convert8(q, y));
                if (layout.chroma_y == 128) {
                    p.rg = _mm256_add_epi16(p.rg, q.rg);
                    p.b = _mm256_add_epi16(p.b, q.b);
                } else if (layout.chroma_y == 256) {
                    p = q;
                }
            }
            // Only even lanes are stored. Centered samples also include the
            // odd neighbor; the coefficient already accounts for the count.
            if (layout.chroma_x == 128) {
                p.rg = _mm256_add_epi16(p.rg, _mm256_srli_epi64(p.rg, 32));
                p.b = _mm256_add_epi16(p.b, _mm256_srli_epi64(p.b, 32));
            }
            _mm_storeu_si32(du + col / 2, _mm_shuffle_epi8(convert8(p, u), even));
            _mm_storeu_si32(dv + col / 2, _mm_shuffle_epi8(convert8(p, v), even));
#ifdef FURAMI_YUV_TEST
            vector_pixels += 8 * layout.chroma_rows;
#endif
        }
        du += width / 2;
        dv += width / 2;
    }
    return end;
}
#endif

void to_yuv(const uint8_t* __restrict rgb, Layout layout, uint8_t* __restrict dest) {
    const double kr = layout.bt709 ? 0.2126 : 0.299;
    const double kb = layout.bt709 ? 0.0722 : 0.114;
    const double kg = 1.0 - kr - kb;
    const int y0 = layout.full_range ? 0 : 16;
    const int y1 = layout.full_range ? 255 : 235;
    const int c0 = y0;
    const int c1 = layout.full_range ? 255 : 240;
    const double yl = (y1 - y0) / 255.0, cl = (c1 - c0) / 255.0;
    const int width = layout.size.width;
    const int height = layout.size.height;
    const int x_count = layout.chroma_x == 128 ? 2 : 1;
    const int y_count = layout.chroma_y == 128 ? 2 : 1;
    const int y_first = layout.chroma_y == 256 ? 1 : 0;
    const double scale_u = cl / (x_count * y_count * 2.0 * (1.0 - kb));
    const double scale_v = cl / (x_count * y_count * 2.0 * (1.0 - kr));

    const int32_t yr = static_cast<int32_t>(std::lround(yl * kr * 32768.0));
    const int32_t yg = static_cast<int32_t>(std::lround(yl * kg * 32768.0));
    const int32_t yb = static_cast<int32_t>(std::lround(yl * kb * 32768.0));
    const int32_t y_bias = (y0 << 15) + 16384;

    const int32_t ur = static_cast<int32_t>(std::lround(-kr * scale_u * 32768.0));
    const int32_t ug = static_cast<int32_t>(std::lround(-kg * scale_u * 32768.0));
    const int32_t ub = static_cast<int32_t>(std::lround((1.0 - kb) * scale_u * 32768.0));
    const int32_t vr = static_cast<int32_t>(std::lround((1.0 - kr) * scale_v * 32768.0));
    const int32_t vg = static_cast<int32_t>(std::lround(-kg * scale_v * 32768.0));
    const int32_t vb = static_cast<int32_t>(std::lround(-kb * scale_v * 32768.0));
    const int32_t c_bias = (128 << 15) + 16384;

    int start = 0;
#ifdef FURAMI_AVX2
    bool use_avx2 = width >= 8 && __builtin_cpu_supports("avx2");
#ifdef FURAMI_YUV_TEST
    use_avx2 = use_avx2 && !force_scalar;
#endif
    if (use_avx2) {
        start = to_yuv_avx2(rgb, layout, dest, {yr, yg, yb, y_bias, y0, y1},
                            {ur, ug, ub, c_bias, c0, c1}, {vr, vg, vb, c_bias, c0, c1});
        if (start == width)
            return;
    }
#endif
    // Scalar reference and remaining complete pixel pairs on each row.
    rgb += start * 3;

    uint8_t* u = dest + layout.size.pixels();
    uint8_t* v = u + (layout.bytes() - layout.size.pixels()) / 2;

    if (layout.chroma_rows == 2) {
        for (int row = 0; row < height; row += 2) {
            const uint8_t* p0 = rgb + std::size_t(row) * width * 3;
            const uint8_t* p1 = p0 + std::size_t(width) * 3;
            uint8_t* d0 = dest + std::size_t(row) * width;
            uint8_t* d1 = d0 + width;
            u += start / 2;
            v += start / 2;
            for (int col = start; col < width; col += 2) {
                const int r00 = p0[0], g00 = p0[1], b00 = p0[2];
                const int r01 = p0[3], g01 = p0[4], b01 = p0[5];
                const int r10 = p1[0], g10 = p1[1], b10 = p1[2];
                const int r11 = p1[3], g11 = p1[4], b11 = p1[5];
                d0[col] = clamp_range((yr * r00 + yg * g00 + yb * b00 + y_bias) >> 15, y0, y1);
                d0[col + 1] = clamp_range((yr * r01 + yg * g01 + yb * b01 + y_bias) >> 15, y0, y1);
                d1[col] = clamp_range((yr * r10 + yg * g10 + yb * b10 + y_bias) >> 15, y0, y1);
                d1[col + 1] = clamp_range((yr * r11 + yg * g11 + yb * b11 + y_bias) >> 15, y0, y1);
                int sr, sg, sb;
                if (y_count == 2) {
                    if (x_count == 2) {
                        sr = r00 + r01 + r10 + r11;
                        sg = g00 + g01 + g10 + g11;
                        sb = b00 + b01 + b10 + b11;
                    } else {
                        sr = r00 + r10;
                        sg = g00 + g10;
                        sb = b00 + b10;
                    }
                } else if (y_first == 1) {
                    if (x_count == 2) {
                        sr = r10 + r11;
                        sg = g10 + g11;
                        sb = b10 + b11;
                    } else {
                        sr = r10;
                        sg = g10;
                        sb = b10;
                    }
                } else if (x_count == 2) {
                    sr = r00 + r01;
                    sg = g00 + g01;
                    sb = b00 + b01;
                } else {
                    sr = r00;
                    sg = g00;
                    sb = b00;
                }
                *u++ = clamp_range((ur * sr + ug * sg + ub * sb + c_bias) >> 15, c0, c1);
                *v++ = clamp_range((vr * sr + vg * sg + vb * sb + c_bias) >> 15, c0, c1);
                p0 += 6;
                p1 += 6;
            }
        }
    } else {
        for (int row = 0; row < height; ++row) {
            const uint8_t* p0 = rgb + std::size_t(row) * width * 3;
            uint8_t* d0 = dest + std::size_t(row) * width;
            u += start / 2;
            v += start / 2;
            for (int col = start; col < width; col += 2) {
                const int r00 = p0[0], g00 = p0[1], b00 = p0[2];
                const int r01 = p0[3], g01 = p0[4], b01 = p0[5];
                d0[col] = clamp_range((yr * r00 + yg * g00 + yb * b00 + y_bias) >> 15, y0, y1);
                d0[col + 1] = clamp_range((yr * r01 + yg * g01 + yb * b01 + y_bias) >> 15, y0, y1);
                const int sr = x_count == 2 ? r00 + r01 : r00;
                const int sg = x_count == 2 ? g00 + g01 : g00;
                const int sb = x_count == 2 ? b00 + b01 : b00;
                *u++ = clamp_range((ur * sr + ug * sg + ub * sb + c_bias) >> 15, c0, c1);
                *v++ = clamp_range((vr * sr + vg * sg + vb * sb + c_bias) >> 15, c0, c1);
                p0 += 6;
            }
        }
    }
}

} // namespace

YuvRgb::YuvRgb(Layout wire) : wire_(wire), small_(wire) {
    small_.size = furami::inference_size(wire.size, wire.inference_profile);
    // One extra sample on each side for to_rgb's replicated edges.
    u_line_.resize(small_.size.width / 2 + 2);
    v_line_.resize(small_.size.width / 2 + 2);
    if (!(wire_.size == small_.size)) {
        scratch_.resize(small_.bytes());
        const int max_width = std::max(wire_.size.width, small_.size.width);
        x_taps_.resize(max_width);
        row0_.resize(max_width);
        row1_.resize(max_width);
    }
}

void YuvRgb::input(const uint8_t* source, uint8_t* rgb) {
    if (!scratch_.empty()) {
        resize_planes(source, wire_, scratch_.data(), small_, x_taps_, row0_, row1_);
        source = scratch_.data();
    }
    to_rgb(source, small_, rgb, u_line_, v_line_);
}

void YuvRgb::output(const uint8_t* rgb, uint8_t* dest) {
    if (scratch_.empty()) {
        to_yuv(rgb, small_, dest);
    } else {
        to_yuv(rgb, small_, scratch_.data());
        resize_planes(scratch_.data(), small_, dest, wire_, x_taps_, row0_, row1_);
    }
}

} // namespace furami
