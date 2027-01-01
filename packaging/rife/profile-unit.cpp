// Synthetic query/command results: no model, Vulkan device or ncnn required.
#include "rife_profile.h"

#include <cassert>
#include <string>
#include <unistd.h>

using namespace furami;

struct Command {
    int creates = 0, submits = 0, reads = 0;
    int create_result = 0, submit_result = 0, read_result = 0;
    std::vector<uint32_t> marks;

    int create_query_pool(uint32_t count) {
        assert(count == 5);
        ++creates;
        return create_result;
    }

    void record_write_timestamp(uint32_t id) { marks.push_back(id); }

    int submit_and_wait() {
        ++submits;
        return submit_result;
    }

    int get_query_pool_results(uint32_t first, uint32_t count, std::vector<uint64_t>& results) {
        assert(first == 0 && count == 5 && submits == 1);
        ++reads;
        // The 36-bit counter wraps. Upper bits outside timestampValidBits are undefined.
        results = {(1ULL << 36) - 1000, 0, 1000, (1ULL << 48) + 2000, 3000};
        return read_result;
    }
};

static bool render(Profile& p, Command& cmd) {
    p.begin(cmd);
    p.prepared(cmd);
    p.inferred(cmd);
    p.output_ready(cmd);
    if (!p.submit(cmd))
        return false;
    p.returned();
    return true;
}

int main() {
    using Mode = InferenceProfile;
    assert(!Profile::requested(nullptr, Mode::Normal));
    assert(!Profile::requested("01", Mode::Normal));
    assert(!Profile::requested("0", Mode::Normal));
    assert(!Profile::requested("1", Mode::Legacy));

    for (Mode mode : {Mode::Normal, Mode::Performance, Mode::NormalUpscaled, Mode::PerformanceUpscaled}) {
        assert(Profile::requested("1", mode));
        Layout wire{{8, 8}, 2, true, false, 0, 0, mode};
        Profile p(wire, {4, 4}, 36, 1.5);
        Command cmd;
        p.start(true, 2);
        p.inputs(false, false, true, false);
        assert(render(p, cmd));
        assert(cmd.creates == 1 && cmd.submits == 1 && cmd.reads == 1);
        assert((cmd.marks == std::vector<uint32_t>{0, 1, 2, 3, 4}));
        auto line = p.line();
        assert(line.find("furami_rife_profile {") == 0 && line.back() == '\n');
        assert(line.find("\"profile\":" + std::to_string(unsigned(mode))) != std::string::npos);
        assert(line.find("\"warmup\":true") != std::string::npos);
        assert(line.find("\"upload_bytes\":96,") != std::string::npos);
        assert(line.find("\"download_bytes\":48,") != std::string::npos);
        assert(line.find("\"gpu_us\":6.000") != std::string::npos);
        assert(line.find("\"gpu_inference_us\":1.500") != std::string::npos);

        p.start(false, 2);
        p.inputs(true, true, true, false);
        Command missing;
        missing.read_result = -1;
        assert(render(p, missing));
        line = p.line();
        assert(line.find("\"cache_hit\":true") != std::string::npos);
        assert(line.find("\"native\":true") != std::string::npos);
        assert(line.find("\"upload_bytes\":144,") != std::string::npos);
        assert(line.find("\"download_bytes\":96,") != std::string::npos);
        assert(line.find("\"gpu_us\":null") != std::string::npos);
        assert(line.find("\"gpu_inference_us\":null") != std::string::npos);
        assert(line.find("\"gpu_preparation\":false") != std::string::npos);

        for (bool hit : {false, true}) {
            p.start(false, 2);
            p.inputs(hit, true, true, true);
            line = p.line();
            assert(line.find("\"gpu_preparation\":true") != std::string::npos);
            assert(line.find(hit ? "\"upload_bytes\":96," : "\"upload_bytes\":192,") != std::string::npos);
            assert(line.find("\"download_bytes\":96,") != std::string::npos);
            assert(line.find("\"input_conversion_us\":0.000") != std::string::npos);
        }
    }

    Layout wire{{8, 8}, 1, true, false, 0, 0, Mode::Normal};
    Profile unsupported(wire, {4, 4}, 0, 1);
    unsupported.start(false, 4);
    unsupported.inputs(false, false, false, false);
    for (int i = 0; i < 3; ++i) {
        Command cmd;
        assert(render(unsupported, cmd));
        assert(cmd.creates == 0 && cmd.marks.empty() && cmd.submits == 1 && cmd.reads == 0);
    }
    auto line = unsupported.line();
    assert(line.find("\"gpu_us\":null") != std::string::npos);
    assert(line.find("\"upload_bytes\":384,") != std::string::npos);
    assert(line.find("\"download_bytes\":576,") != std::string::npos);

    // serve() redirects fd 2 to silence driver logs *after* loading the model.
    auto* sink = std::tmpfile();
    assert(sink);
    const int saved = dup(STDERR_FILENO);
    assert(saved >= 0 && dup2(fileno(sink), STDERR_FILENO) >= 0);
    Profile p(wire, {4, 4}, 64, 1);
    assert(dup2(saved, STDERR_FILENO) >= 0);
    close(saved);
    Command no_pool;
    no_pool.create_result = -1;
    p.start(false, 2);
    assert(render(p, no_pool));
    assert(no_pool.marks.empty() && no_pool.submits == 1 && no_pool.reads == 0);
    assert(p.line().find("\"gpu_us\":null") != std::string::npos);

    p.emit();
    std::rewind(sink);
    char row[1024];
    assert(std::fgets(row, sizeof(row), sink));
    assert(std::string(row).find("furami_rife_profile {") == 0);
    std::fclose(sink);

    Command failed;
    failed.submit_result = -1;
    p.start(false, 2);
    assert(!render(p, failed));
    assert(failed.submits == 1 && failed.reads == 0);
}
