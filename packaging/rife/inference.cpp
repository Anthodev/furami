#include "inference.h"

#include "command.h"
#include "gpu.h"
#include "net.h"
#include "pipeline.h"
#include "rife_ops.h"
#include "native.comp.hex.h"
#include "native_pre.h"
#include "native_pre.comp.hex.h"
#include "rife_postproc.comp.hex.h"
#include "rife_preproc.comp.hex.h"
#include "rife_v4_timestep.comp.hex.h"

#include <algorithm>
#include <cstring>
#include <vector>

#if FURAMI_RIFE_DIAGNOSTICS
#include "rife_profile.h"
#include <cstdlib>
#include <optional>
#define RIFE_PROFILE(call) do { if (profile) profile->call; } while (false)
#else
#define RIFE_PROFILE(call) ((void)0)
#endif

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

bool upscaled(InferenceProfile profile) {
    return profile == InferenceProfile::NormalUpscaled || profile == InferenceProfile::PerformanceUpscaled;
}

constexpr unsigned native_group = 8;

} // namespace

bool native_candidate(const Layout& wire, int multiplier, const ncnn::Option& opt,
                      const VkPhysicalDeviceLimits& limits) {
    // Five storage buffers: flow, mask, both originals and the destination.
    return upscaled(wire.inference_profile) && multiplier == 2 &&
           opt.use_vulkan_compute && !opt.use_image_storage && opt.use_fp16_storage && opt.use_int8_storage &&
           limits.maxPerStageDescriptorStorageBuffers >= 5 && limits.maxDescriptorSetStorageBuffers >= 5 &&
           (wire.size.width + native_group - 1) / native_group <= limits.maxComputeWorkGroupCount[0] &&
           (wire.size.height + native_group - 1) / native_group <= limits.maxComputeWorkGroupCount[1];
}

bool NativePre::supported(Layout wire, Size padded, const VkPhysicalDeviceLimits& limits) {
    // Reconstruction already requires five SSBOs and both storage types.
    // Preparation dispatches over the padded tensor, not the original.
    return limits.maxComputeWorkGroupSize[0] >= native_group &&
           limits.maxComputeWorkGroupSize[1] >= native_group &&
           limits.maxComputeWorkGroupSize[2] >= 1 &&
           limits.maxComputeWorkGroupInvocations >= native_group * native_group &&
           (padded.width + native_group - 1) / native_group <= limits.maxComputeWorkGroupCount[0] &&
           (padded.height + native_group - 1) / native_group <= limits.maxComputeWorkGroupCount[1] &&
           limits.maxComputeWorkGroupCount[2] >= 1 &&
           limits.maxPushConstantsSize >= 16 * sizeof(int32_t) &&
           limits.maxStorageBufferRange >= wire.bytes() &&
           limits.maxStorageBufferRange >= padded.pixels() * 3 * sizeof(uint16_t);
}

std::unique_ptr<NativePre> NativePre::create(const ncnn::VulkanDevice& gpu, ncnn::VkCompute& cmd,
                                              const ncnn::Option& opt, Layout wire, Size size,
                                              Size padded, const VkPhysicalDeviceLimits& limits) {
    if (!supported(wire, padded, limits))
        return nullptr;
    auto pre = std::unique_ptr<NativePre>(new NativePre(gpu));
    pre->pipeline.set_optimal_local_size_xyz(native_group, native_group, 1);
    if (!compile(pre->pipeline, native_pre_comp_data, sizeof(native_pre_comp_data), opt, {}))
        return nullptr;

    const auto c = rgb_coefficients(wire);
    for (int value : {wire.size.width, wire.size.height, size.width, size.height,
                      padded.width, padded.height, int(padded.pixels()),
                      wire.chroma_rows, wire.chroma_x, wire.chroma_y,
                      c.y0, c.c_y, c.c_rv, c.c_gu, c.c_gv, c.c_bu}) {
        ncnn::vk_constant_type param;
        param.i = value;
        pre->params.push_back(param);
    }
    pre->grid.w = padded.width;
    pre->grid.h = padded.height;
    pre->grid.d = pre->grid.c = 1;

    // Immutable for this HELLO. record_clone copies into staging immediately.
    static_assert(sizeof(ResizeTap) == 2 * sizeof(int32_t));
    auto table = resize_taps(wire, size);
    if (table.size() * sizeof(ResizeTap) > limits.maxStorageBufferRange)
        return nullptr;
    cmd.record_clone(ncnn::Mat(int(table.size()), table.data(), sizeof(ResizeTap), 1), pre->taps, opt);
    if (pre->taps.empty())
        return nullptr;
    return pre;
}

bool NativePre::record(ncnn::VkCompute& cmd, const ncnn::VkMat& original,
                       ncnn::VkMat& tensor, ncnn::VkAllocator* blob) const {
    tensor.create(grid.w, grid.h, 3, std::size_t{2}, 1, blob);
    if (tensor.empty() || tensor.cstep != std::size_t(grid.w) * grid.h)
        return false;
    cmd.record_pipeline(&pipeline, {original, taps, tensor}, params, grid);
    return true;
}

struct Inference::Impl {
    const ncnn::VulkanDevice& gpu;
    const Layout wire;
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
    // Both representations share one cache key: the complete planar YUV slot.
    struct Prepared {
        ncnn::VkMat inference;
        ncnn::VkMat original;
    };
    Prepared previous_b;

    bool output_selected = false;
    std::unique_ptr<ncnn::Pipeline> reconstruction;
    std::unique_ptr<NativePre> native_pre;
    std::vector<ncnn::vk_constant_type> native_params;

#if FURAMI_RIFE_DIAGNOSTICS
    std::optional<Profile> profile;

    void enable_profile() {
        if (!Profile::requested(std::getenv("FURAMI_RIFE_PROFILE"), wire.inference_profile))
            return;

        const auto device = gpu.info.physical_device();
        const auto compute = gpu.info.compute_queue_family_index();
        uint32_t count = 0;
        vkGetPhysicalDeviceQueueFamilyProperties(device, &count, nullptr);
        std::vector<VkQueueFamilyProperties> families(count);
        if (count)
            vkGetPhysicalDeviceQueueFamilyProperties(device, &count, families.data());
        const auto bits = compute < count ? families[compute].timestampValidBits : 0;
        profile.emplace(wire, size, bits, gpu.info.timestamp_period());
    }
#endif

    Impl(const ncnn::VulkanDevice& device, Layout layout)
        : gpu(device), wire(layout), converter(layout), size(converter.inference_size()),
          padded{(size.width + 31) & ~31, (size.height + 31) & ~31}, rgb(size.pixels() * 3),
          pre(&gpu), post(&gpu), time(&gpu), blob(gpu.acquire_blob_allocator()),
          staging(gpu.acquire_staging_allocator()),
          // Even when inference is downscaled, the private YUV copy is full
          // resolution. Cap it at 7,372,800 bytes for the largest format (4:2:2).
          cache_bytes((layout.inference_profile == InferenceProfile::Normal ||
                       layout.inference_profile == InferenceProfile::Performance || upscaled(layout.inference_profile)) &&
                      layout.size.pixels() <= 2560u * 1440u ? layout.bytes() : 0) {}

    ~Impl() {
        previous_b = {};
        native_pre.reset();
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
#if FURAMI_RIFE_DIAGNOSTICS
        enable_profile();
#endif
        return LoadResult::Ready;
    }

    // Only pipeline setup may fall back to out0. The warm-up selects the
    // path once, before the first extraction or command submission.
    void select_output(int multiplier, ncnn::VkCompute& cmd, const ncnn::Option& opt) {
        output_selected = true;
        if (!upscaled(wire.inference_profile))
            return;
        VkPhysicalDeviceProperties2 properties{};
        properties.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        ncnn::vkGetPhysicalDeviceProperties2KHR(gpu.info.physical_device(), &properties);
        if (!native_candidate(wire, multiplier, net.opt, properties.properties.limits))
            return;

        auto pipeline = std::make_unique<ncnn::Pipeline>(&gpu);
        pipeline->set_optimal_local_size_xyz(native_group, native_group, 1);
        if (!compile(*pipeline, native_comp_data, sizeof(native_comp_data), net.opt, {}))
            return;

        native_params.resize(8);
        native_params[0].i = wire.size.width;
        native_params[1].i = wire.size.height;
        native_params[2].i = size.width;
        native_params[3].i = size.height;
        native_params[4].i = padded.width;
        native_params[5].i = wire.chroma_rows;
        native_params[6].i = wire.chroma_x;
        native_params[7].i = wire.chroma_y;
        reconstruction = std::move(pipeline);

        // A preparation setup failure must not downgrade reconstruction.
#ifdef FURAMI_TEST_PRE_FALLBACK
        properties.properties.limits.maxPushConstantsSize = 8 * sizeof(int32_t);
#endif
        native_pre = NativePre::create(gpu, cmd, opt, wire, size, padded, properties.properties.limits);
    }

    bool prepare(ncnn::VkCompute& cmd, const ncnn::Option& opt, const uint8_t* source,
                 Prepared& input, ncnn::VkMat& raw) {
        if (reconstruction) {
            // record_clone reads exactly the logical bytes into staging now.
            // Only ncnn's device allocation is rounded up to a multiple of 4.
            ncnn::Mat yuv(static_cast<int>(wire.bytes()), const_cast<uint8_t*>(source), std::size_t{1}, 1);
            cmd.record_clone(yuv, input.original, opt);
            if (input.original.empty())
                return false;
            if (native_pre)
                return native_pre->record(cmd, input.original, input.inference, blob);
        }
        auto& prepared = input.inference;
        RIFE_PROFILE(converting());
        converter.input(source, rgb.data());
        const auto in = opt.use_int8_storage
            ? ncnn::Mat(size.width, size.height, rgb.data(), std::size_t{3}, 1)
            : ncnn::Mat::from_pixels(rgb.data(), ncnn::Mat::PIXEL_RGB, size.width, size.height);
        RIFE_PROFILE(converted());
        if (in.empty())
            return false;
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

    bool download(ncnn::VkCompute& cmd, const ncnn::Option& opt,
                  const ncnn::VkMat& result, ncnn::Mat& destination) {
        RIFE_PROFILE(output_ready(cmd));
        ncnn::VkMat mapped;
        if (!result.allocator->mappable) {
            ncnn::Option copy = opt;
            copy.blob_vkallocator = staging;
            cmd.record_clone(result, mapped, copy);
            if (mapped.empty())
                return false;
        }
        cmd.record_clone(mapped.empty() ? result : mapped, destination, opt);
#if FURAMI_RIFE_DIAGNOSTICS
        if (profile)
            return !destination.empty() && profile->submit(cmd);
#endif
        return !destination.empty() && cmd.submit_and_wait() == 0;
    }

    bool field(const ncnn::VkMat& x, int pack) const {
        return !x.empty() && x.dims == 3 && x.w == padded.width && x.h == padded.height &&
               x.c == 1 && x.d == 1 && x.elempack == pack && x.elemsize == 2u * pack &&
               x.cstep == padded.pixels();
    }

    bool reconstruct(ncnn::Extractor& ex, ncnn::VkCompute& cmd, const ncnn::Option& opt,
                     const ncnn::VkMat& a, const ncnn::VkMat& b, uint8_t* dst) {
        // RIFE 4.6 splits the final flow and sigmoid mask upstream of out0.
        // Extract in this order on the same light-mode graph.
        ncnn::VkMat flow, mask;
        if (ex.extract("327", flow, cmd) != 0 || !field(flow, 4) ||
            ex.extract("332", mask, cmd) != 0 || !field(mask, 1))
            return false;
        if (a.empty() || b.empty() || a.elemsize != 1 || b.elemsize != 1 ||
            a.total() != wire.bytes() || b.total() != wire.bytes())
            return false;

        RIFE_PROFILE(inferred(cmd));
        const int length = static_cast<int>(wire.bytes());
        ncnn::VkMat frame(length, std::size_t{1}, 1, blob);
        if (frame.empty())
            return false;
        // One invocation per luma pixel, not per packed byte.
        ncnn::VkMat grid;
        grid.w = wire.size.width;
        grid.h = wire.size.height;
        grid.d = grid.c = 1;
        cmd.record_pipeline(reconstruction.get(), {flow, mask, a, b, frame}, native_params, grid);
        ncnn::Mat bytes(length, dst, std::size_t{1}, 1);
        return download(cmd, opt, frame, bytes) && bytes.data == dst;
    }

    bool render(ncnn::VkCompute& cmd, const ncnn::Option& opt, const Prepared& a,
                const Prepared& b, float t, uint8_t* dst) {
        RIFE_PROFILE(prepared(cmd));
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
        if (ex.input("in0", a.inference) != 0 || ex.input("in1", b.inference) != 0 ||
            ex.input("in2", time_map) != 0)
            return false;
        if (reconstruction)
            return reconstruct(ex, cmd, opt, a.original, b.original, dst);
        if (ex.extract("out0", frame, cmd) != 0 || frame.empty() || frame.w != padded.width ||
            frame.h != padded.height || frame.c != 3 || frame.elempack != 1)
            return false;

        RIFE_PROFILE(inferred(cmd));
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

        if (opt.use_int8_storage)
            readback = ncnn::Mat(size.width, size.height, rgb.data(), std::size_t{3}, 1);
        if (!download(cmd, opt, cropped, readback))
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
        RIFE_PROFILE(start(first == second, multiplier));
        ncnn::Option opt = net.opt;
        opt.blob_vkallocator = blob;
        opt.workspace_vkallocator = blob;
        opt.staging_vkallocator = staging;
        if (upscaled(wire.inference_profile) && multiplier != 2)
            return false;
        Prepared a, b;
        // The synthetic warm-up passes the same slot twice. Real slots are
        // overwritten between jobs; only their full YUV contents identify A.
        const bool cache = cache_bytes && multiplier == 2 && first != second;
        std::vector<uint8_t> snapshot;
        snapshot.swap(previous_yuv);
        if (cache && !previous_b.inference.empty() && snapshot.size() == cache_bytes &&
            std::memcmp(first, snapshot.data(), cache_bytes) == 0)
            a = previous_b;
        previous_b = {};

        // Reuse the private buffer, not the shared slot, as the source for B.
        // On failure both the snapshot and the tensors die with this job.
        if (cache) {
            snapshot.assign(second, second + cache_bytes);
            second = snapshot.data();
        }
        {
            // Keep RGB uploads alive until the first render waits for preprocessing to finish.
            ncnn::VkMat raw_a, raw_b;
            ncnn::VkCompute cmd(&gpu);
            if (!output_selected)
                select_output(multiplier, cmd, opt);
            RIFE_PROFILE(inputs(!a.inference.empty(), bool(reconstruction), opt.use_int8_storage, bool(native_pre)));
            RIFE_PROFILE(begin(cmd));
            if ((a.inference.empty() && !prepare(cmd, opt, first, a, raw_a)) ||
                !prepare(cmd, opt, second, b, raw_b) ||
                !render(cmd, opt, a, b, 1.f / multiplier, output[0]))
                return false;
            RIFE_PROFILE(returned());
        }
        for (int i = 2; i < multiplier; ++i) {
            ncnn::VkCompute cmd(&gpu);
            RIFE_PROFILE(begin(cmd));
            if (!render(cmd, opt, a, b, float(i) / multiplier, output[i - 1]))
                return false;
            RIFE_PROFILE(returned());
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
#if FURAMI_RIFE_DIAGNOSTICS
    const bool success = impl_->interpolate(a, b, output, multiplier);
    if (success && impl_->profile)
        impl_->profile->emit();
    return success;
#else
    return impl_->interpolate(a, b, output, multiplier);
#endif
}

} // namespace furami
