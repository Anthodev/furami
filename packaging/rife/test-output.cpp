// CPU only: c++ -std=c++17 -O3 -DFURAMI_YUV_TEST yuv.cpp test-output.cpp -o test-output
#include "yuv.h"

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <random>
#include <string_view>

namespace furami {
// Test build only. Count pixels inside the kernel, not just CPU support.
bool force_scalar = false;
std::size_t vector_pixels = 0;
} // namespace furami

using namespace furami;

static bool has_avx2() {
#if defined(__x86_64__) && (defined(__GNUC__) || defined(__clang__))
    return __builtin_cpu_supports("avx2");
#else
    return false;
#endif
}

static void check(Layout layout, std::mt19937& random, bool bench = false) {
    YuvRgb reference(layout), candidate(layout);
    const auto [width, height] = candidate.inference_size();
    // Offset by one without trailing padding so ASan can catch overreads/stores.
    std::vector<uint8_t> rgb(1 + 3 * width * height);
    std::vector<uint8_t> a(1 + layout.bytes()), b(a.size());
    const std::size_t expected = has_avx2() ? (width / 8 * 8) * height : 0;
    for (int i = 0; i < (bench ? 24 : 3); ++i) {
        if (bench || i == 0) {
            for (auto& sample : rgb)
                sample = static_cast<uint8_t>(random());
        } else {
            // Uniform 2x2 primary/secondary, black and white blocks, then mixed corners.
            for (int y = 0; y < height; ++y)
                for (int x = 0; x < width; ++x) {
                    const int color = i == 1 ? (x / 2 + y / 2) : (x + 3 * y);
                    for (int c = 0; c < 3; ++c)
                        rgb[1 + 3 * (y * width + x) + c] = (color & (1 << c)) ? 255 : 0;
                }
        }
        std::fill(a.begin(), a.end(), 0xaa);
        std::fill(b.begin(), b.end(), 0x55);
        double us[2];
        for (int j = 0; j < 2; ++j) {
            const int which = (i + j) % 2;
            force_scalar = which == 0;
            vector_pixels = 0;
            auto& converter = force_scalar ? reference : candidate;
            auto& dest = force_scalar ? a : b;
            const auto start = std::chrono::steady_clock::now();
            converter.output(rgb.data() + 1, dest.data() + 1);
            us[which] = std::chrono::duration<double, std::micro>(
                std::chrono::steady_clock::now() - start).count();
            if (vector_pixels != (force_scalar ? 0 : expected)) {
                std::fprintf(stderr, "%dx%d: scalar=%d vector pixels=%zu expected=%zu\n",
                             width, height, force_scalar, vector_pixels, force_scalar ? 0 : expected);
                std::exit(1);
            }
        }
        const auto diff = std::mismatch(a.begin() + 1, a.end(), b.begin() + 1);
        if (a[0] != 0xaa || b[0] != 0x55 || diff.first != a.end()) {
            std::fprintf(stderr, "%dx%d rows=%d x=%d y=%d full=%d 709=%d case=%d byte=%td\n",
                         width, height, layout.chroma_rows, layout.chroma_x, layout.chroma_y,
                         layout.full_range, layout.bt709, i, diff.first - a.begin() - 1);
            std::exit(1);
        }
        if (bench && i >= 4)
            std::printf("%d,%d,%d,%d,%d,%d,%s,%.3f,%.3f\n", layout.chroma_rows == 1 ? 422 : 420,
                        layout.chroma_x, layout.chroma_y, width, height, layout.size.height,
                        i % 2 ? "BA" : "AB", us[0], us[1]);
    }
}

int main(int argc, char** argv) {
    std::mt19937 random(137);
    const bool bench = argc == 2 && std::string_view(argv[1]) == "--bench";
    if (bench && !has_avx2()) {
        std::fprintf(stderr, "Benchmark requires AVX2\n");
        return 1;
    }
    if (bench)
        std::puts("format,x,y,width,height,output_height,order,scalar_us,dispatch_us");
    for (int rows : {1, 2})
        for (auto profile : {InferenceProfile::Normal, InferenceProfile::Performance})
            for (int cx : {0, 128}) {
                Layout wire{{2560, 1440}, rows, true, false, cx, rows == 2 ? cx : 0, profile};
                Layout native = wire;
                native.size = YuvRgb(wire).inference_size();
                check(native, random, bench);
                check(wire, random, bench);
            }
    if (bench)
        return 0;

    for (int rows : {1, 2})
        for (int cy : {0, 128, 256}) {
            if (rows == 1 && cy != 0)
                continue;
            for (int cx : {0, 128})
                for (bool full : {false, true})
                    for (bool bt709 : {false, true})
                        for (int width : {2, 4, 6, 8, 10, 12, 14, 16, 18, 30, 32, 34, 854, 1280})
                            for (int height : {2, 10})
                                check({{width, height}, rows, bt709, full, cx, cy,
                                       InferenceProfile::Normal}, random);
        }
    std::puts(has_avx2() ? "AVX2 and scalar outputs match" : "Scalar only: AVX2 unavailable");
}
