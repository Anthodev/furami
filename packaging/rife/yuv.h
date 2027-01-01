#pragma once

#include <cstddef>
#include <cstdint>
#include <vector>

namespace furami {

struct Size {
    int width;
    int height;

    bool operator==(const Size& other) const {
        return width == other.width && height == other.height;
    }
    std::size_t pixels() const { return static_cast<std::size_t>(width) * height; }
};

// HELLO word 14. Only legacy senders defer to FURAMI_RIFE_PERFORMANCE.
enum class InferenceProfile : uint32_t {
    Legacy = 0,
    Normal = 1,
    Performance = 2,
    // Upscaling is only available for 2x interpolation.
    NormalUpscaled = 3,
    PerformanceUpscaled = 4,
};

// The wire is always planar: FFmpeg unpacks NV12/YUYV before sharing a slot.
struct Layout {
    Size size;
    int chroma_rows; // luma rows per chroma sample: 2 for 420, 1 for 422
    bool bt709;
    bool full_range;
    int chroma_x; // 1/256 luma sample
    int chroma_y;
    InferenceProfile inference_profile = InferenceProfile::Legacy;

    std::size_t bytes() const { return size.pixels() + size.pixels() / chroma_rows; }
};

struct RgbCoefficients {
    int32_t y0, c_y, c_rv, c_gu, c_gv, c_bu;
};

struct ResizeTap {
    int32_t lo, w1;
};

RgbCoefficients rgb_coefficients(Layout layout);
// Concatenated X/Y luma, then X/Y chroma, in native_pre.comp binding order.
std::vector<ResizeTap> resize_taps(Layout wire, Size size);

class YuvRgb {
public:
    explicit YuvRgb(Layout wire);
    Size inference_size() const { return small_.size; }
    void input(const uint8_t* source, uint8_t* rgb);
    void output(const uint8_t* rgb, uint8_t* destination);

private:
    struct Tap {
        int lo;
        int hi;
        uint16_t w0;
        uint16_t w1;
    };

    Layout wire_;
    Layout small_;
    std::vector<uint8_t> scratch_;
    std::vector<Tap> x_taps_;
    std::vector<uint16_t> row0_;
    std::vector<uint16_t> row1_;
    std::vector<int16_t> u_line_;
    std::vector<int16_t> v_line_;
};

} // namespace furami
