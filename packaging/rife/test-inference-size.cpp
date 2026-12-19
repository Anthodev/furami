// Standalone CPU test. See README.md for the build command.
#include "yuv.h"

#include <cstdio>
#include <cstdlib>

using furami::InferenceProfile;
using furami::Size;

static void check(Size capture, Size expected, InferenceProfile profile = InferenceProfile::Legacy) {
    furami::YuvRgb converter({capture, 2, true, false, 128, 128, profile});
    const Size actual = converter.inference_size();
    if (!(actual == expected)) {
        std::fprintf(stderr, "%dx%d profile=%u: expected %dx%d, got %dx%d\n",
                     capture.width, capture.height, unsigned(profile),
                     expected.width, expected.height, actual.width, actual.height);
        std::exit(1);
    }
}

int main() {
    unsetenv("FURAMI_RIFE_PERFORMANCE");
    check({1920, 1080}, {1280, 720});
    check({960, 540}, {960, 540});

    setenv("FURAMI_RIFE_PERFORMANCE", "1", 1);
    check({1920, 1080}, {640, 360});
    check({2560, 1440}, {640, 360});
    check({640, 480}, {480, 360});
    check({2560, 1080}, {640, 270});
    check({1080, 1920}, {202, 360});
    check({320, 180}, {320, 180});

    for (Size capture : {Size{1280, 720}, {1920, 1080}, {2560, 1440}, {3840, 2160}}) {
        check(capture, {1152, 648}, InferenceProfile::NormalUpscaled);
        check(capture, {854, 480}, InferenceProfile::PerformanceUpscaled);
        check(capture, {1280, 720}, InferenceProfile::Normal);
        check(capture, {854, 480}, InferenceProfile::Performance);
    }
    check({1080, 1920}, {404, 720}, InferenceProfile::Normal);
    check({2560, 1080}, {1280, 540}, InferenceProfile::Normal);
    check({1024, 768}, {960, 720}, InferenceProfile::Normal);
    check({1152, 648}, {1152, 648}, InferenceProfile::NormalUpscaled);
    check({1080, 1920}, {364, 648}, InferenceProfile::NormalUpscaled);
    check({2560, 1080}, {1152, 486}, InferenceProfile::NormalUpscaled);
    check({1024, 768}, {864, 648}, InferenceProfile::NormalUpscaled);
    for (auto profile : {InferenceProfile::Performance, InferenceProfile::PerformanceUpscaled}) {
        check({1080, 1920}, {270, 480}, profile);
        check({2560, 1080}, {854, 360}, profile);
        check({1024, 768}, {640, 480}, profile);
        check({640, 480}, {640, 480}, profile);
    }
    check({1920, 1080}, {640, 360}); // Explicit profiles leave legacy selection intact.

    setenv("FURAMI_RIFE_PERFORMANCE", "480", 1);
    check({1920, 1080}, {854, 480});
    check({2560, 1440}, {854, 480});
    check({1080, 1920}, {270, 480});
    check({640, 480}, {640, 480});
    check({960, 540}, {960, 540}, InferenceProfile::Normal);
    check({960, 540}, {960, 540}, InferenceProfile::NormalUpscaled);

    for (const char* value : {"0", "", "10", "true", "480p"}) {
        setenv("FURAMI_RIFE_PERFORMANCE", value, 1);
        check({1920, 1080}, {1280, 720});
    }
}
