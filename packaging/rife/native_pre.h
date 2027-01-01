#pragma once

#include "yuv.h"

#include "command.h"
#include "gpu.h"
#include "pipeline.h"

#include <memory>

namespace furami {

// Optional only after native reconstruction (including INT8/FP16 storage)
// has been selected. The coordinate buffer lives as long as the pipeline.
class NativePre {
public:
    static bool supported(Layout wire, Size padded, const VkPhysicalDeviceLimits& limits);
    static std::unique_ptr<NativePre> create(const ncnn::VulkanDevice& gpu, ncnn::VkCompute& cmd,
                                             const ncnn::Option& opt, Layout wire, Size size,
                                             Size padded, const VkPhysicalDeviceLimits& limits);
    bool record(ncnn::VkCompute& cmd, const ncnn::VkMat& original,
                ncnn::VkMat& tensor, ncnn::VkAllocator* blob) const;

private:
    explicit NativePre(const ncnn::VulkanDevice& gpu) : pipeline(&gpu) {}
    ncnn::Pipeline pipeline;
    ncnn::VkMat taps;
    ncnn::VkMat grid;
    std::vector<ncnn::vk_constant_type> params;
};

} // namespace furami
