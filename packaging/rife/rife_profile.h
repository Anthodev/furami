#pragma once

#include "yuv.h"

#include <array>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <iomanip>
#include <locale>
#include <sstream>
#include <unistd.h>
#include <vector>

namespace furami {

// Diagnostic builds only. One sample per successful interpolate(), including
// the synthetic warm-up. Never combine CPU wall times with device timestamps.
class Profile {
    using Clock = std::chrono::steady_clock;
    static double elapsed(Clock::time_point from, Clock::time_point to) {
        return std::chrono::duration<double, std::micro>(to - from).count();
    }

    enum Marker { Start, Prepared, Inferred, OutputReady, Downloaded, Count };
    struct Sample {
        bool warmup = false, native = false, gpu_preparation = false, hit = false;
        int outputs = 0;
        std::size_t upload = 0, download = 0;
        Clock::time_point start, conversion, stage;
        double prepare = 0, input_conversion = 0, record = 0, submit_wait = 0, returned = 0;
        const char* unavailable = nullptr;
        std::array<double, Count - 1> gpu{};
    } job;

    const Layout wire;
    const Size size;
    const uint32_t bits;
    const double period_ns;
    std::vector<uint64_t> ticks;
    // Keep only this diagnostic stream across serve()'s silence_driver_logs().
    // Do not reopen stderr for ncnn, or leak the descriptor into child processes.
    const int sink = ::fcntl(STDERR_FILENO, F_DUPFD_CLOEXEC, 8);

    template<class Command>
    void mark(Command& cmd, Marker marker) {
        if (!job.unavailable)
            cmd.record_write_timestamp(marker);
    }

    void collect(double wait_us) {
        // Only the low timestampValidBits are meaningful. Allow a wrap
        // between markers, but not a whole counter cycle during submission.
        if (wait_us * 1000 >= std::ldexp(period_ns, bits)) {
            job.unavailable = "ambiguous_wrap";
            return;
        }
        const uint64_t mask = UINT64_MAX >> (64 - bits);
        for (unsigned i = 0; i < job.gpu.size(); ++i)
            job.gpu[i] += ((ticks[i + 1] - ticks[i]) & mask) * period_ns / 1000;
    }

public:
    static bool requested(const char* value, InferenceProfile mode) {
        return mode != InferenceProfile::Legacy && value && std::strcmp(value, "1") == 0;
    }

    Profile(Layout layout, Size inference, uint32_t valid_bits, double tick_ns)
        : wire(layout), size(inference), bits(valid_bits), period_ns(tick_ns), ticks(Count) {}

    Profile(const Profile&) = delete;
    Profile& operator=(const Profile&) = delete;
    ~Profile() {
        if (sink >= 0)
            ::close(sink);
    }

    void emit() const {
        if (sink >= 0)
            ::dprintf(sink, "%s", line().c_str());
    }

    void start(bool warmup, int multiplier) {
        job = {};
        job.start = Clock::now();
        job.outputs = multiplier - 1;
        job.warmup = warmup;
        if (bits < 36 || bits > 64 || !std::isfinite(period_ns) || period_ns <= 0)
            job.unavailable = "unsupported";
    }

    void inputs(bool hit, bool native, bool int8, bool gpu_preparation) {
        job.gpu_preparation = gpu_preparation;
        job.native = native;
        job.hit = hit;
        // Logical per-frame payload, not PCIe traffic or one-time setup tables.
        const auto rgb = size.pixels() * 3 * (int8 ? 1 : sizeof(float));
        job.upload = (hit ? 1 : 2) * ((gpu_preparation ? 0 : rgb) + (native ? wire.bytes() : 0));
        job.download = job.outputs * (native ? wire.bytes() : rgb);
    }

    void converting() { job.conversion = Clock::now(); }
    void converted() { job.input_conversion += elapsed(job.conversion, Clock::now()); }

    template<class Command>
    void begin(Command& cmd) {
        if (!job.unavailable && cmd.create_query_pool(Count) != 0)
            job.unavailable = "query_pool_failed";
        mark(cmd, Start);
    }

    template<class Command>
    void prepared(Command& cmd) {
        mark(cmd, Prepared);
        job.stage = Clock::now();
        if (job.prepare == 0)
            job.prepare = elapsed(job.start, job.stage);
    }

    template<class Command>
    void inferred(Command& cmd) { mark(cmd, Inferred); }

    template<class Command>
    void output_ready(Command& cmd) { mark(cmd, OutputReady); }

    template<class Command>
    bool submit(Command& cmd) {
        mark(cmd, Downloaded);
        const auto before = Clock::now();
        job.record += elapsed(job.stage, before);
        if (cmd.submit_and_wait() != 0)
            return false;
        const double wait = elapsed(before, Clock::now());
        job.submit_wait += wait;
        // The existing fence has completed. No WAIT_BIT or retry. A reset
        // inside ncnn (e.g. CPU fallback) can leave earlier markers missing.
        if (!job.unavailable) {
            if (cmd.get_query_pool_results(0, Count, ticks) != 0)
                job.unavailable = "results_unavailable";
            else
                collect(wait);
        }
        job.stage = Clock::now();
        return true;
    }

    void returned() { job.returned += elapsed(job.stage, Clock::now()); }

    std::string line() const {
        const double total = elapsed(job.start, Clock::now());
        std::ostringstream out;
        out.imbue(std::locale::classic());
        out << std::boolalpha << std::fixed << std::setprecision(3)
            << "furami_rife_profile {\"profile\":" << unsigned(wire.inference_profile)
            << ",\"warmup\":" << job.warmup << ",\"native\":" << job.native
            << ",\"gpu_preparation\":" << job.gpu_preparation
            << ",\"cache_hit\":" << job.hit << ",\"upload_bytes\":" << job.upload
            << ",\"download_bytes\":" << job.download << ",\"total_us\":" << total
            << ",\"prepare_us\":" << job.prepare << ",\"input_conversion_us\":" << job.input_conversion
            << ",\"record_us\":" << job.record << ",\"submit_wait_us\":" << job.submit_wait
            << ",\"return_us\":" << job.returned
            << ",\"gpu_status\":\"" << (job.unavailable ? job.unavailable : "ok") << '"';
        const auto gpu = [&](const char* name, double value) {
            out << ",\"" << name << "\":";
            if (job.unavailable)
                out << "null";
            else
                out << value;
        };
        gpu("gpu_prepare_us", job.gpu[0]);
        gpu("gpu_inference_us", job.gpu[1]);
        gpu("gpu_output_us", job.gpu[2]);
        gpu("gpu_download_us", job.gpu[3]);
        gpu("gpu_us", job.gpu[0] + job.gpu[1] + job.gpu[2] + job.gpu[3]);
        out << "}\n";
        return out.str();
    }
};

} // namespace furami
