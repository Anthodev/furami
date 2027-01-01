// CPU only: configure with -DFURAMI_RIFE_BUILD_TESTS=ON, then build and run test-native.
#include "yuv.h"

#include "gpu.h"
#include "option.h"
#include "native.comp.hex.h"
#include "native_pre.comp.hex.h"
#include "native_pre.h"
#include "glslang/Public/ShaderLang.h"

#include <cstdio>
#include <vector>

namespace furami {
bool native_candidate(const Layout& wire, int multiplier, const ncnn::Option& opt,
                      const VkPhysicalDeviceLimits& limits);
}

// Use the pinned compiler and ncnn's actual SPIR-V reflection. No Vulkan instance.
static bool shader_contract(const ncnn::Option& opt, const char* data, std::size_t bytes,
                            int bindings, int constants) {
    if (!glslang::InitializeProcess())
        return false;
    std::vector<uint32_t> spirv;
    const int status = ncnn::compile_spirv_module(data, bytes, opt, spirv);
    glslang::FinalizeProcess();
    if (status != 0 || spirv.empty())
        return false;
    ncnn::ShaderInfo info{};
    if (ncnn::resolve_shader_info(spirv.data(), spirv.size() * sizeof(uint32_t), info) != 0)
        return false;
    if (info.binding_count != bindings || info.push_constant_count != constants) {
        std::fprintf(stderr, "bindings=%d push constants=%d\n", info.binding_count, info.push_constant_count);
        return false;
    }
    for (int i = 0; i < info.binding_count; ++i)
        if (info.binding_types[i] != 1) // storage buffer
            return false;
    return true;
}

int main() {
    using namespace furami;
    Layout wire{{854, 482}, 2, true, false, 128, 128};
    VkPhysicalDeviceLimits limits{};
    limits.maxPerStageDescriptorStorageBuffers = limits.maxDescriptorSetStorageBuffers = 5;
    limits.maxComputeWorkGroupCount[0] = 107;
    limits.maxComputeWorkGroupCount[1] = 61;
    ncnn::Option opt;
    opt.use_image_storage = false;
    opt.use_vulkan_compute = true;
    opt.use_fp16_storage = opt.use_int8_storage = true;
    opt.use_fp16_arithmetic = false;
    if (!shader_contract(opt, native_comp_data, sizeof(native_comp_data), 5, 8) ||
        !shader_contract(opt, native_pre_comp_data, sizeof(native_pre_comp_data), 3, 16))
        return 9;
    const auto candidate = [&](int multiplier = 2) { return native_candidate(wire, multiplier, opt, limits); };

    for (auto profile : {InferenceProfile::Legacy, InferenceProfile::Normal, InferenceProfile::Performance,
                         InferenceProfile::NormalUpscaled, InferenceProfile::PerformanceUpscaled}) {
        wire.inference_profile = profile;
        for (int multiplier : {2, 4}) {
            const bool expected = (unsigned(profile) == 3 || unsigned(profile) == 4) && multiplier == 2;
            if (candidate(multiplier) != expected) {
                std::fprintf(stderr, "profile=%u multiplier=%d\n", unsigned(profile), multiplier);
                return 1;
            }
        }
    }

    wire.inference_profile = InferenceProfile::NormalUpscaled;
    opt.use_fp16_storage = false;
    if (candidate()) return 2;
    opt.use_fp16_storage = true;
    opt.use_int8_storage = false;
    if (candidate()) return 3;
    opt.use_int8_storage = true;
    opt.use_image_storage = true;
    if (candidate()) return 4;
    opt.use_image_storage = false;
    limits.maxPerStageDescriptorStorageBuffers = 4;
    if (candidate()) return 5;
    limits.maxPerStageDescriptorStorageBuffers = 5;
    limits.maxDescriptorSetStorageBuffers = 4;
    if (candidate()) return 6;
    limits.maxDescriptorSetStorageBuffers = 5;
    --limits.maxComputeWorkGroupCount[0];
    if (candidate()) return 7;
    ++limits.maxComputeWorkGroupCount[0];
    --limits.maxComputeWorkGroupCount[1];
    if (candidate()) return 8;

    // The original still fits but its padded tensor needs a larger grid.
    limits.maxComputeWorkGroupCount[1] = 61;
    limits.maxComputeWorkGroupCount[2] = 1;
    limits.maxComputeWorkGroupSize[0] = limits.maxComputeWorkGroupSize[1] = 8;
    limits.maxComputeWorkGroupSize[2] = 1;
    limits.maxComputeWorkGroupInvocations = 64;
    limits.maxPushConstantsSize = 64;
    limits.maxStorageBufferRange = 864 * 512 * 6;
    auto prepare = [&] { return NativePre::supported(wire, {864, 512}, limits); };
    if (!candidate() || prepare()) return 10;
    limits.maxComputeWorkGroupCount[0] = 108;
    limits.maxComputeWorkGroupCount[1] = 64;
    if (!prepare()) return 11;
    for (auto* limit : {&limits.maxComputeWorkGroupCount[0], &limits.maxComputeWorkGroupCount[1],
                        &limits.maxComputeWorkGroupSize[0], &limits.maxComputeWorkGroupSize[1],
                        &limits.maxComputeWorkGroupInvocations, &limits.maxPushConstantsSize,
                        &limits.maxStorageBufferRange}) {
        --*limit;
        if (!candidate() || prepare()) return 12;
        ++*limit;
    }
    return 0;
}
