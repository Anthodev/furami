// CPU-only: c++ -std=c++17 -O3 -DNDEBUG yuv.cpp test-yuv.cpp -o test-yuv && ./test-yuv
#include "yuv.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <random>
#include <stdlib.h>

using namespace furami;

// Compare each RGB pair with the middle pair of a six-pixel strip. Its
// neighbors are explicit, even at the edges of the original chroma plane.
static bool check(Layout layout) {
    const auto [width, height] = layout.size;
    const int cw = width / 2;
    Layout strip = layout;
    strip.size.width = 6;
    YuvRgb frame(layout), pair(strip);
    std::vector<uint8_t> source(layout.bytes()), rgb(layout.size.pixels() * 3);
    std::vector<uint8_t> tile(strip.bytes()), expected(strip.size.pixels() * 3);
    std::mt19937 random(17);
    for (auto& sample : source)
        sample = static_cast<uint8_t>(random());
    frame.input(source.data(), rgb.data());

    for (int x = 0; x < cw; ++x) {
        for (int y = 0; y < height; ++y)
            std::copy_n(&source[y * width + 2 * x], 2, &tile[y * 6 + 2]);
        for (int y = 0; y < 2 * height / layout.chroma_rows; ++y) {
            for (int dx = -1; dx <= 1; ++dx) {
                const int col = std::clamp(x + dx, 0, cw - 1);
                tile[strip.size.pixels() + y * 3 + (1 + dx)] =
                    source[layout.size.pixels() + y * cw + col];
            }
        }
        pair.input(tile.data(), expected.data());
        for (int y = 0; y < height; ++y) {
            const auto first = expected.begin() + (y * 6 + 2) * 3;
            if (!std::equal(first, first + 6, rgb.begin() + (y * width + 2 * x) * 3))
                return false;
        }
    }
    return true;
}

// Independent bilinear reference for centered 4:2:0 and 4:2:2. Exercise the horizontal
// SIMD tail as well as clamping on both ends of each row (854 and 427 pixels).
static std::vector<uint8_t> resize_centered(const std::vector<uint8_t>& input, Layout from, Layout to) {
    std::vector<uint8_t> result;
    result.reserve(to.bytes());
    const auto* src = input.data();
    for (int divisor : {1, 2, 2}) {
        const int rows = divisor == 1 ? 1 : from.chroma_rows;
        const int sw = from.size.width / divisor, sh = from.size.height / rows;
        const int dw = to.size.width / divisor, dh = to.size.height / rows;
        for (int y = 0; y < dh; ++y) {
            const double v = std::clamp((y + 0.5) * sh / dh - 0.5, 0.0, double(sh - 1));
            const int y0 = int(v), y1 = std::min(y0 + 1, sh - 1);
            const int fy = std::lround((v - y0) * 256);
            for (int x = 0; x < dw; ++x) {
                const double u = std::clamp((x + 0.5) * sw / dw - 0.5, 0.0, double(sw - 1));
                const int x0 = int(u), x1 = std::min(x0 + 1, sw - 1);
                const int fx = std::lround((u - x0) * 256);
                auto row = [&](int r) {
                    return src[r * sw + x0] * (256 - fx) + src[r * sw + x1] * fx;
                };
                result.push_back((row(y0) * (256 - fy) + row(y1) * fy + 32768) >> 16);
            }
        }
        src += sw * sh;
    }
    return result;
}

static bool check_resize(const char* mode, Size size,
                         InferenceProfile profile = InferenceProfile::Legacy,
                         Size capture = {1920, 1080}, int rows = 2) {
    setenv("FURAMI_RIFE_PERFORMANCE", mode, 1);
    Layout wire{capture, rows, true, false, 128, rows == 2 ? 128 : 0, profile};
    Layout small = wire;
    small.size = size;
    YuvRgb converter(wire), native(small);
    if (!(converter.inference_size() == small.size))
        return false;
    std::mt19937 random(23);
    std::vector<uint8_t> input(wire.bytes()), output(wire.bytes()), native_output(small.bytes());
    std::vector<uint8_t> rgb(small.size.pixels() * 3), expected(rgb.size());
    for (auto& sample : input)
        sample = static_cast<uint8_t>(random());
    converter.input(input.data(), rgb.data());
    native.input(resize_centered(input, wire, small).data(), expected.data());
    if (rgb != expected)
        return false;
    converter.output(rgb.data(), output.data());
    native.output(rgb.data(), native_output.data());
    return output == resize_centered(native_output, small, wire);
}

int main() {
    if (!check_resize("480", {854, 480}) || !check_resize("1", {640, 360}) ||
        !check_resize("0", {1280, 720}) ||
        !check_resize("480", {1152, 648}, InferenceProfile::NormalUpscaled) ||
        !check_resize("0", {854, 480}, InferenceProfile::PerformanceUpscaled) ||
        !check_resize("480", {1280, 720}, InferenceProfile::Normal) ||
        !check_resize("0", {854, 480}, InferenceProfile::Performance) ||
        // Generic path: integer vertical taps, then the exact one-load limit (dx = 2).
        !check_resize("0", {854, 480}, InferenceProfile::Performance, {2560, 1440}) ||
        !check_resize("0", {854, 478}, InferenceProfile::Performance, {1708, 958}, 1)) {
        std::fprintf(stderr, "Resize differs from the centered reference\n");
        return 1;
    }
    for (int rows : {1, 2})
        for (int cy : {0, 128, 256}) {
            if (rows == 1 && cy != 0)
                continue;
            for (int cx : {0, 128})
                for (bool full : {false, true})
                    for (bool bt709 : {false, true})
                        for (int width : {2, 4, 62, 64, 66, 128, 130, 640}) {
                            if (!check({{width, 8}, rows, bt709, full, cx, cy})) {
                                std::fprintf(stderr, "Mismatch: width=%d rows=%d x=%d y=%d full=%d 709=%d\n",
                                             width, rows, cx, cy, full, bt709);
                                return 1;
                            }
                        }
        }
}
