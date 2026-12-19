#include "inference.h"

#include "gpu.h"

#include <array>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

namespace {

constexpr int control_fd = 3;
constexpr int frames_fd = 4;
constexpr int param_fd = 5;
constexpr int model_fd = 6;
constexpr int exec_fd = 7;
constexpr uint32_t magic = 0x31465246;
using Packet = std::array<uint32_t, 16>;
static_assert(sizeof(Packet) == 64 && __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__);

enum Type : uint32_t { Hello = 1, Ready, Job, Result, Error };
enum Reason : uint32_t { BadRequest = 1, UnsupportedGpu, InvalidModel, InferenceFailed };
enum class Receive { Message, End, Invalid };

struct InheritedDescriptors {
    ~InheritedDescriptors() {
        ::close(frames_fd);
        ::close(control_fd);
    }
};

struct Mapping {
    const std::size_t size;
    void* const address = mmap(nullptr, size, PROT_READ | PROT_WRITE, MAP_SHARED, frames_fd, 0);

    ~Mapping() {
        if (address != MAP_FAILED)
            munmap(address, size);
    }

    uint8_t* slot(std::size_t n, std::size_t slot_bytes) const {
        return static_cast<uint8_t*>(address) + n * slot_bytes;
    }
};

bool control_socket() {
    for (int option : {SO_DOMAIN, SO_TYPE}) {
        int value = 0;
        socklen_t bytes = sizeof(value);
        if (getsockopt(control_fd, SOL_SOCKET, option, &value, &bytes) != 0 ||
            bytes != sizeof(value) || value != (option == SO_DOMAIN ? AF_UNIX : SOCK_SEQPACKET))
            return false;
    }
    // A blocking helper waits for jobs; clear any inherited O_NONBLOCK that a
    // polling parent may have left on the accepted socket.
    const int flags = fcntl(control_fd, F_GETFL);
    if (flags < 0 || (flags & O_NONBLOCK) && fcntl(control_fd, F_SETFL, flags & ~O_NONBLOCK) != 0)
        return false;
    return true;
}

Receive receive(Packet& packet) {
    iovec iov{packet.data(), sizeof(packet)};
    msghdr msg{};
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    ssize_t count;
    do {
        count = recvmsg(control_fd, &msg, 0);
    } while (count < 0 && errno == EINTR);
    if (count == 0)
        return Receive::End;
    if (count != static_cast<ssize_t>(sizeof(packet)) || (msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)))
        return Receive::Invalid;
    return Receive::Message;
}

bool send_packet(Type type, uint32_t a = 0, uint32_t b = 0) {
    const Packet packet{magic, type, a, b};
    ssize_t count;
    do {
        count = send(control_fd, packet.data(), sizeof(packet), MSG_NOSIGNAL);
    } while (count < 0 && errno == EINTR);
    return count == static_cast<ssize_t>(sizeof(packet));
}

int fail(Reason reason) {
    send_packet(Error, reason);
    return 1;
}

bool valid(const Packet& p, Type expected, std::size_t reserved_from) {
    if (p[0] != magic || p[1] != expected)
        return false;
    for (std::size_t i = reserved_from; i < p.size(); ++i)
        if (p[i] != 0)
            return false;
    return true;
}

bool silence_driver_logs() {
    // The pinned inference libraries write diagnostics directly to stderr.
    // After Ready, all worker errors are signalled over the private socket.
    const int fd = open("/dev/null", O_WRONLY | O_CLOEXEC);
    if (fd < 0)
        return false;
    const bool success = dup2(fd, STDERR_FILENO) >= 0;
    if (fd != STDERR_FILENO)
        close(fd);
    return success;
}

using ModelFile = std::unique_ptr<std::FILE, decltype(&std::fclose)>;

ModelFile open_model_file(int fd, const char* proc_link) {
    // A dup would share the owner's file offset, including across graph rebuilds.
    constexpr int required = F_SEAL_WRITE | F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL;
    const int seals = fcntl(fd, F_GET_SEALS);
    ModelFile file(seals >= 0 && (seals & required) == required
                       ? std::fopen(proc_link, "rbe") : nullptr,
                   std::fclose);
    ::close(fd);
    return file;
}

int serve() {
    Packet p;
    auto param = open_model_file(param_fd, "/proc/self/fd/5");
    auto model = open_model_file(model_fd, "/proc/self/fd/6");
    if (!param || !model)
        return fail(InvalidModel);

    const auto hello = receive(p);
    if (hello == Receive::End)
        return 0;
    // Five worst-case 4:2:2 slots must fit in the 256 MiB wire budget,
    // regardless of the requested layout or multiplier. Check before narrowing.
    constexpr uint64_t max_mapping_bytes = 256ULL * 1024 * 1024;
    constexpr uint64_t max_pixels = max_mapping_bytes / (5 * 2);
    if (hello != Receive::Message || !valid(p, Hello, 15) ||
        p[14] > static_cast<uint32_t>(furami::InferenceProfile::PerformanceUpscaled) ||
        (p[5] != 2 && p[14] > static_cast<uint32_t>(furami::InferenceProfile::Performance)) ||
        p[2] == 0 || p[3] == 0 || ((p[2] | p[3]) & 1) ||
        uint64_t(p[2]) * p[3] > max_pixels ||
        (p[4] != 1 && p[4] != 2) || (p[5] != 2 && p[5] != 4) ||
        (p[6] | p[7] | p[8] | p[9]) == 0 || (p[10] != 1 && p[10] != 2) || (p[11] != 1 && p[11] != 2) ||
        (p[12] != 0 && p[12] != 128) || (p[13] != 0 && (p[4] == 2 || (p[13] != 128 && p[13] != 256))))
        return fail(BadRequest);

    const furami::Layout layout{{int(p[2]), int(p[3])}, p[4] == 1 ? 2 : 1, p[10] == 2, p[11] == 2,
                                int(p[12]), int(p[13]), static_cast<furami::InferenceProfile>(p[14])};
    const int multiplier = int(p[5]);
    const auto slot_bytes = layout.bytes();
    const auto extent = uint64_t(1 + multiplier) * slot_bytes;
    struct stat status{};
    if (fstat(frames_fd, &status) != 0 || !S_ISREG(status.st_mode) ||
        status.st_size != static_cast<off_t>(extent))
        return fail(BadRequest);
    const Mapping frames{extent};
    if (frames.address == MAP_FAILED)
        return fail(BadRequest);

    std::array<uint8_t, 16> uuid;
    std::memcpy(uuid.data(), p.data() + 6, uuid.size());
    if (ncnn::create_gpu_instance() != 0)
        return fail(UnsupportedGpu);
    struct GpuInstance {
        ~GpuInstance() { ncnn::destroy_gpu_instance(); }
    } gpu_instance;
    const auto* gpu = furami::select_device(uuid);
    if (!gpu)
        return fail(UnsupportedGpu);
    furami::Inference inference(*gpu, layout);
    const auto loaded = inference.load(param.get(), model.get());
    param.reset();
    model.reset();
    switch (loaded) {
    case furami::LoadResult::Ready: break;
    case furami::LoadResult::InvalidModel: return fail(InvalidModel);
    case furami::LoadResult::UnsupportedGpu: return fail(UnsupportedGpu);
    }
    if (!silence_driver_logs())
        return fail(InferenceFailed);
    auto* a = frames.slot(0, slot_bytes);
    const uint8_t* b = frames.slot(1, slot_bytes);
    std::array<uint8_t*, 3> output{frames.slot(2, slot_bytes), nullptr, nullptr};
    if (multiplier == 4) {
        output[1] = frames.slot(3, slot_bytes);
        output[2] = frames.slot(4, slot_bytes);
    }
    // The filter does not touch the frame slots until Ready. Exercise the
    // real-size GPU path on synthetic black, without publishing an output.
    const auto pixels = layout.size.pixels();
    std::memset(a, layout.full_range ? 0 : 16, pixels);
    std::memset(a + pixels, 128, slot_bytes - pixels);
    if (!inference.interpolate(a, a, output, multiplier))
        return fail(InferenceFailed);
    if (!send_packet(Ready))
        return 1;
    uint64_t previous = 0;
    for (;;) {
        const auto result = receive(p);
        if (result == Receive::End)
            return 0;
        if (result != Receive::Message || !valid(p, Job, 4))
            return fail(BadRequest);
        const uint64_t sequence = (uint64_t(p[3]) << 32) | p[2];
        if (sequence <= previous)
            return fail(BadRequest);
        previous = sequence;
        if (!inference.interpolate(a, b, output, multiplier))
            return fail(InferenceFailed);
        if (!send_packet(Result, p[2], p[3]))
            return 1;
    }
}

} // namespace

int main(int argc, char**) {
    ::close(exec_fd);
    const InheritedDescriptors inherited;
    // dup2 clears CLOEXEC for this launch; do not pass the session on to
    // anything the Vulkan runtime might execute.
    if (argc != 1 || !control_socket() ||
        fcntl(control_fd, F_SETFD, FD_CLOEXEC) < 0 ||
        fcntl(frames_fd, F_SETFD, FD_CLOEXEC) < 0) {
        ::close(param_fd);
        ::close(model_fd);
        return 2;
    }
    try {
        return serve();
    } catch (const std::bad_alloc&) {
        return fail(InferenceFailed);
    }
}
