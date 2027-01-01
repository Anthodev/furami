// Differential Vulkan test, no model. Pass the selected device UUID (32 hex digits).
#include "inference.h"
#include "native_pre.h"
#include "rife_preproc.comp.hex.h"

#include <cstring>
#include <random>

using namespace furami;

static bool compare(const ncnn::VulkanDevice& gpu, const ncnn::Option& opt,
                    const ncnn::Pipeline& pre, const VkPhysicalDeviceLimits& limits,
                    Layout wire, std::mt19937& random) {
    YuvRgb converter(wire);
    const auto size = converter.inference_size();
    const Size padded{(size.width + 31) & ~31, (size.height + 31) & ~31};
    std::vector<uint8_t> yuv(wire.bytes()), rgb(size.pixels() * 3);
    for (auto& value : yuv)
        value = random();
    // Mix noise, ramps, saturated samples and isolated impulses in each plane.
    const std::size_t y = wire.size.pixels(), uv = (wire.bytes() - y) / 2;
    for (auto start : {std::size_t{0}, y, y + uv}) {
        const auto n = start ? uv : y;
        for (std::size_t i = 0; i < n / 8; ++i) {
            yuv[start + i] = i;
            yuv[start + n / 8 + i] = (i & 1) ? 0 : 255;
            yuv[start + n / 4 + i] = i % 53 ? 0 : 255;
        }
    }

    converter.input(yuv.data(), rgb.data());
    ncnn::VkCompute cmd(&gpu);
    auto native = NativePre::create(gpu, cmd, opt, wire, size, padded, limits);
    if (!native)
        return false;
    ncnn::VkMat original, raw, expected, actual;
    cmd.record_clone(ncnn::Mat(int(yuv.size()), yuv.data(), std::size_t{1}, 1), original, opt);
    cmd.record_clone(ncnn::Mat(size.width, size.height, rgb.data(), std::size_t{3}, 1), raw, opt);
    expected.create(padded.width, padded.height, 3, std::size_t{2}, 1, opt.blob_vkallocator);
    if (original.empty() || raw.empty() || expected.empty())
        return false;
    std::vector<ncnn::vk_constant_type> constants(6);
    constants[0].i = raw.w;
    constants[1].i = raw.h;
    constants[2].i = int(raw.cstep);
    constants[3].i = expected.w;
    constants[4].i = expected.h;
    constants[5].i = int(expected.cstep);
    cmd.record_pipeline(&pre, {raw, expected}, constants, expected);
    if (!native->record(cmd, original, actual, opt.blob_vkallocator))
        return false;

    // record_download would convert the tensor to FP32. Clone raw bits instead.
    ncnn::Mat ref, got;
    cmd.record_clone(expected, ref, opt);
    cmd.record_clone(actual, got, opt);
    if (cmd.submit_and_wait() != 0 || ref.empty() || got.empty() ||
        ref.elemsize != 2 || got.elemsize != 2 || ref.total() != 3 * padded.pixels() ||
        got.total() != ref.total())
        return false;
    for (std::size_t i = 0; i < ref.total(); ++i) {
        const uint16_t a = static_cast<const uint16_t*>(ref.data)[i];
        const uint16_t b = static_cast<const uint16_t*>(got.data)[i];
        if (a != b) {
            std::fprintf(stderr, "FP16[%zu] expected %04x got %04x\n", i, a, b);
            return false;
        }
    }
    return true;
}

static bool run(const ncnn::VulkanDevice& gpu, const ncnn::Option& opt) {
    VkPhysicalDeviceProperties2 properties{};
    properties.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    ncnn::vkGetPhysicalDeviceProperties2KHR(gpu.info.physical_device(), &properties);
    ncnn::Pipeline pre(&gpu);
    pre.set_optimal_local_size_xyz(8, 8, 3);
    std::vector<uint32_t> spirv;
    std::vector<ncnn::vk_specialization_type> order(1);
    order[0].i = 0;
    if (ncnn::compile_spirv_module(rife_preproc_comp_data, sizeof(rife_preproc_comp_data), opt, spirv) ||
        pre.create(spirv.data(), spirv.size() * sizeof(uint32_t), order))
        return false;
    std::mt19937 random(17);
    unsigned count = 0;
    // Identity, one-sample planes, generic ratios, 3:2, 2:1, 3:1, 427-wide chroma.
    for (Size input : {Size{2, 2}, {34, 18}, {854, 480}, {1728, 972}, {2304, 1296},
                       {3456, 1944}, {2560, 1440}, {1918, 1078}, {2, 1026}})
    for (auto profile : {InferenceProfile::NormalUpscaled, InferenceProfile::PerformanceUpscaled})
    for (int rows : {1, 2})
    for (int cx : {0, 128})
    for (int cy : {0, 128, 256})
    for (bool full : {false, true})
    for (bool bt709 : {false, true}) {
        if (rows == 1 && cy)
            continue;
        Layout wire{input, rows, bt709, full, cx, cy, profile};
        if (!compare(gpu, opt, pre, properties.properties.limits, wire, random)) {
            std::fprintf(stderr, "%dx%d profile=%u rows=%d cx=%d cy=%d full=%d bt709=%d\n",
                         input.width, input.height, unsigned(profile), rows, cx, cy, full, bt709);
            return false;
        }
        ++count;
    }
    std::printf("%u FP16 tensors matched, including padding\n", count);
    return true;
}

int main(int argc, char** argv) {
    std::array<uint8_t, 16> uuid{};
    if (argc != 2 || std::strlen(argv[1]) != 32 ||
        std::strspn(argv[1], "0123456789abcdefABCDEF") != 32)
        return 2;
    for (unsigned i = 0; i < uuid.size(); ++i)
        if (std::sscanf(argv[1] + i * 2, "%2hhx", &uuid[i]) != 1)
            return 2;
    if (ncnn::create_gpu_instance() != 0)
        return 1;
    const auto* gpu = select_device(uuid);
    bool ok = false;
    if (gpu && gpu->info.support_fp16_storage() && gpu->info.support_int8_storage()) {
        ncnn::Option opt;
        opt.use_vulkan_compute = opt.use_fp16_storage = opt.use_int8_storage = true;
        opt.use_image_storage = opt.use_fp16_arithmetic = false;
        opt.use_fp16_packed = gpu->info.support_fp16_packed();
        opt.blob_vkallocator = gpu->acquire_blob_allocator();
        opt.staging_vkallocator = gpu->acquire_staging_allocator();
        ok = opt.blob_vkallocator && opt.staging_vkallocator && run(*gpu, opt);
        if (opt.blob_vkallocator)
            gpu->reclaim_blob_allocator(opt.blob_vkallocator);
        if (opt.staging_vkallocator)
            gpu->reclaim_staging_allocator(opt.staging_vkallocator);
    }
    ncnn::destroy_gpu_instance();
    return ok ? 0 : 1;
}
