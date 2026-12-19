#include "inference.h"

#include "command.h"
#include "gpu.h"
#include "net.h"
#include "pipeline.h"
#include "rife_ops.h"
#include "rife_postproc.comp.hex.h"
#include "rife_preproc.comp.hex.h"
#include "rife_v4_timestep.comp.hex.h"

#include <algorithm>
#include <cstring>
#include <vector>

namespace furami {

const ncnn::VulkanDevice* select_device(const std::array<uint8_t, 16>& uuid) {
    static_assert(VK_UUID_SIZE == 16);
    if (!ncnn::vkGetPhysicalDeviceProperties2KHR)
        return nullptr;
    int match = -1;
    for (int i = 0; i < ncnn::get_gpu_count(); ++i) {
        const auto& info = ncnn::get_gpu_info(i);
        if ((info.type() != 0 && info.type() != 1) || info.api_version() < VK_API_VERSION_1_1)
            continue;
        VkPhysicalDeviceIDProperties id{};
        id.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
        VkPhysicalDeviceProperties2 properties{};
        properties.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        properties.pNext = &id;
        ncnn::vkGetPhysicalDeviceProperties2KHR(info.physical_device(), &properties);
        if (std::memcmp(id.deviceUUID, uuid.data(), uuid.size()) == 0) {
            if (match >= 0)
                return nullptr;
            match = i;
        }
    }
    const auto* device = match >= 0 ? ncnn::get_gpu_device(match) : nullptr;
    return device && device->vkdevice() ? device : nullptr;
}

namespace {

DEFINE_LAYER_CREATOR(Warp)

// The pinned nihui v4 path expects RGB, padding to a multiple of 32,
// and an independent per-pixel time channel. No TTA, UHD or older model path.
bool compile(ncnn::Pipeline& pipeline, const char* data, std::size_t size,
             const ncnn::Option& opt, const std::vector<ncnn::vk_specialization_type>& constants) {
    std::vector<uint32_t> spirv;
    return ncnn::compile_spirv_module(data, size, opt, spirv) == 0 && !spirv.empty() &&
           pipeline.create(spirv.data(), spirv.size() * sizeof(uint32_t), constants) == 0;
}

void copy_geometry(std::vector<ncnn::vk_constant_type>& params, int offset, const ncnn::VkMat& image) {
    params[offset].i = image.w;
    params[offset + 1].i = image.h;
    params[offset + 2].i = static_cast<int>(image.cstep);
}

bool names_match(const std::vector<const char*>& actual, std::initializer_list<const char*> expected) {
    return actual.size() == expected.size() &&
           std::all_of(expected.begin(), expected.end(), [&](const char* name) {
               return std::any_of(actual.begin(), actual.end(), [&](const char* blob) {
                   return std::strcmp(blob, name) == 0;
               });
           });
}

} // namespace

struct Inference::Impl {
    const ncnn::VulkanDevice& gpu;
    YuvRgb converter;
    const Size size;
    const Size padded;
    std::vector<uint8_t> rgb;
    ncnn::Mat readback;
    ncnn::Net net;
    ncnn::Pipeline pre, post, time;
    ncnn::VkAllocator* const blob;
    ncnn::VkAllocator* const staging;
    const std::size_t cache_bytes;
    std::vector<uint8_t> previous_yuv;
    ncnn::VkMat previous_b;

    Impl(const ncnn::VulkanDevice& device, Layout layout)
        : gpu(device), converter(layout), size(converter.inference_size()),
          padded{(size.width + 31) & ~31, (size.height + 31) & ~31}, rgb(size.pixels() * 3),
          pre(&gpu), post(&gpu), time(&gpu), blob(gpu.acquire_blob_allocator()),
          staging(gpu.acquire_staging_allocator()),
          // Even when inference is downscaled, the private YUV copy is full
          // resolution. Cap it at 7,372,800 bytes for the largest format (4:2:2).
          cache_bytes(layout.inference_profile == InferenceProfile::Normal &&
                      layout.size.pixels() <= 2560u * 1440u ? layout.bytes() : 0) {}

    ~Impl() {
        previous_b.release();
        if (blob)
            gpu.reclaim_blob_allocator(blob);
        if (staging)
            gpu.reclaim_staging_allocator(staging);
    }

    LoadResult load(std::FILE* param, std::FILE* model) {
        if (!blob || !staging)
            return LoadResult::UnsupportedGpu;
        net.opt.num_threads = 1;
        net.opt.use_vulkan_compute = true;
        net.opt.use_image_storage = false;
        net.opt.use_fp16_packed = gpu.info.support_fp16_packed();
        net.opt.use_fp16_storage = gpu.info.support_fp16_storage();
        net.opt.use_fp16_arithmetic = false;
        net.opt.use_int8_storage = net.opt.use_fp16_storage && gpu.info.support_int8_storage();
        net.set_vulkan_device(&gpu);
        if (net.register_custom_layer("rife.Warp", Warp_layer_creator) != 0 ||
            net.load_param(param) != 0 ||
            !names_match(net.input_names(), {"in0", "in1", "in2"}) ||
            !names_match(net.output_names(), {"out0"}) ||
            net.load_model(model) != 0)
            return LoadResult::InvalidModel;
        if (!net.opt.use_vulkan_compute || net.vulkan_device() != &gpu)
            return LoadResult::UnsupportedGpu;
        pre.set_optimal_local_size_xyz(8, 8, 3);
        post.set_optimal_local_size_xyz(8, 8, 3);
        time.set_optimal_local_size_xyz(8, 8, 1);
        std::vector<ncnn::vk_specialization_type> rgb_order(1);
        rgb_order[0].i = 0;
        if (!compile(pre, rife_preproc_comp_data, sizeof(rife_preproc_comp_data), net.opt, rgb_order) ||
            !compile(post, rife_postproc_comp_data, sizeof(rife_postproc_comp_data), net.opt, rgb_order) ||
            !compile(time, rife_v4_timestep_comp_data, sizeof(rife_v4_timestep_comp_data), net.opt, {}))
            return LoadResult::UnsupportedGpu;
        return LoadResult::Ready;
    }

    bool prepare(ncnn::VkCompute& cmd, const ncnn::Option& opt, const uint8_t* source, ncnn::VkMat& prepared) {
        converter.input(source, rgb.data());
        const auto in = opt.use_int8_storage
            ? ncnn::Mat(size.width, size.height, rgb.data(), std::size_t{3}, 1)
            : ncnn::Mat::from_pixels(rgb.data(), ncnn::Mat::PIXEL_RGB, size.width, size.height);
        if (in.empty())
            return false;
        ncnn::VkMat raw;
        // record_clone copies this CPU input to staging before returning; the
        // same RGB scratch is reused for the second original and all outputs.
        cmd.record_clone(in, raw, opt);
        prepared.create(padded.width, padded.height, 3, opt.use_fp16_storage ? std::size_t{2} : 4, 1, blob);
        if (raw.empty() || prepared.empty())
            return false;
        std::vector<ncnn::vk_constant_type> constants(6);
        copy_geometry(constants, 0, raw);
        copy_geometry(constants, 3, prepared);
        cmd.record_pipeline(&pre, {raw, prepared}, constants, prepared);
        return true;
    }

    bool render(ncnn::VkCompute& cmd, const ncnn::Option& opt, const ncnn::VkMat& a,
                const ncnn::VkMat& b, float t, uint8_t* dst) {
        ncnn::VkMat time_map;
        time_map.create(padded.width, padded.height, 1, opt.use_fp16_storage ? std::size_t{2} : 4, 1, blob);
        if (time_map.empty())
            return false;
        std::vector<ncnn::vk_constant_type> time_params(4);
        copy_geometry(time_params, 0, time_map);
        time_params[3].f = t;
        cmd.record_pipeline(&time, {time_map}, time_params, time_map);

        ncnn::VkMat frame;
        ncnn::Extractor ex = net.create_extractor();
        ex.set_blob_vkallocator(blob);
        ex.set_workspace_vkallocator(blob);
        ex.set_staging_vkallocator(staging);
        if (ex.input("in0", a) != 0 || ex.input("in1", b) != 0 || ex.input("in2", time_map) != 0 ||
            ex.extract("out0", frame, cmd) != 0 || frame.empty() || frame.w != padded.width ||
            frame.h != padded.height || frame.c != 3 || frame.elempack != 1)
            return false;

        ncnn::VkMat cropped;
        if (opt.use_int8_storage)
            cropped.create(size.width, size.height, std::size_t{3}, 1, blob);
        else
            cropped.create(size.width, size.height, 3, std::size_t{4}, 1, blob);
        if (cropped.empty())
            return false;
        std::vector<ncnn::vk_constant_type> crop(6);
        copy_geometry(crop, 0, frame);
        copy_geometry(crop, 3, cropped);
        cmd.record_pipeline(&post, {frame, cropped}, crop, cropped);

        ncnn::VkMat mapped;
        if (!cropped.allocator->mappable) {
            ncnn::Option copy = opt;
            copy.blob_vkallocator = staging;
            cmd.record_clone(cropped, mapped, copy);
            if (mapped.empty())
                return false;
        }
        if (opt.use_int8_storage)
            readback = ncnn::Mat(size.width, size.height, rgb.data(), std::size_t{3}, 1);
        cmd.record_clone(mapped.empty() ? cropped : mapped, readback, opt);
        if (readback.empty() || cmd.submit_and_wait() != 0)
            return false;
        if (opt.use_int8_storage && readback.data != rgb.data())
            return false;
        if (!opt.use_int8_storage)
            readback.to_pixels(rgb.data(), ncnn::Mat::PIXEL_RGB);
        converter.output(rgb.data(), dst);
        return true;
    }

    bool interpolate(const uint8_t* first, const uint8_t* second,
                     const std::array<uint8_t*, 3>& output, int multiplier) {
        ncnn::Option opt = net.opt;
        opt.blob_vkallocator = blob;
        opt.workspace_vkallocator = blob;
        opt.staging_vkallocator = staging;
        ncnn::VkMat a, b;
        // The synthetic warm-up passes the same slot twice. Real slots are
        // overwritten between jobs; only their full YUV contents identify A.
        const bool cache = cache_bytes && multiplier == 2 && first != second;
        std::vector<uint8_t> snapshot;
        snapshot.swap(previous_yuv);
        if (cache && !previous_b.empty() && snapshot.size() == cache_bytes &&
            std::memcmp(first, snapshot.data(), cache_bytes) == 0)
            a = previous_b;
        previous_b.release();

        // Reuse the private buffer, not the shared slot, as the source for B.
        // On failure both the snapshot and the tensors die with this job.
        if (cache) {
            snapshot.assign(second, second + cache_bytes);
            second = snapshot.data();
        }
        {
            ncnn::VkCompute cmd(&gpu);
            if ((a.empty() && !prepare(cmd, opt, first, a)) || !prepare(cmd, opt, second, b) ||
                !render(cmd, opt, a, b, 1.f / multiplier, output[0]))
                return false;
        }
        for (int i = 2; i < multiplier; ++i) {
            ncnn::VkCompute cmd(&gpu);
            if (!render(cmd, opt, a, b, float(i) / multiplier, output[i - 1]))
                return false;
        }
        if (cache) {
            previous_yuv.swap(snapshot);
            previous_b = b;
        }
        return true;
    }
};

Inference::Inference(const ncnn::VulkanDevice& gpu, Layout layout) : impl_(std::make_unique<Impl>(gpu, layout)) {}
Inference::~Inference() = default;
LoadResult Inference::load(std::FILE* param, std::FILE* model) { return impl_->load(param, model); }
bool Inference::interpolate(const uint8_t* a, const uint8_t* b,
                            const std::array<uint8_t*, 3>& output, int multiplier) {
    return impl_->interpolate(a, b, output, multiplier);
}

} // namespace furami
