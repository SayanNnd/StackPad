#include <catch2/catch_test_macros.hpp>

#include "stackpad/logstore.hpp"
#include "stackpad/process.hpp"

#include <array>
#include <chrono>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <optional>
#include <regex>
#include <sstream>
#include <string>
#include <vector>

namespace {

using stackpad::InstanceState;
using stackpad::InstanceStatus;
using stackpad::ProcessExit;
using stackpad::ProcessExitCause;

class TemporaryDirectory {
public:
    TemporaryDirectory() {
        path_ = std::filesystem::temp_directory_path() /
            ("stackpad-logstore-" + std::to_string(
                std::chrono::steady_clock::now().time_since_epoch().count()));
    }
    ~TemporaryDirectory() {
        std::error_code error;
        std::filesystem::remove_all(path_, error);
    }
    const std::filesystem::path& path() const { return path_; }

private:
    std::filesystem::path path_;
};

TEST_CASE("LogStore creates its root and opens a movable per-instance log", "[logstore]") {
    TemporaryDirectory temp;
    const auto root = temp.path() / "nested" / "logs";
    stackpad::LogStore store(root);
    auto result = store.open("project", "instance");
    REQUIRE(result.has_value());
    auto file = std::move(*result);
    CHECK(std::filesystem::is_directory(root));
    CHECK(std::filesystem::is_regular_file(file.path()));
    CHECK(file.path().parent_path() == root);
}

TEST_CASE("LogStore preserves a closed log across rapid opens", "[logstore]") {
    TemporaryDirectory temp;
    stackpad::LogStore store(temp.path());
    std::filesystem::path firstPath;
    {
        auto first = store.open("project", "instance");
        REQUIRE(first.has_value());
        firstPath = first->path();
    }
    {
        std::ofstream sentinel(firstPath, std::ios::binary | std::ios::trunc);
        REQUIRE(sentinel.good());
        sentinel << "keep existing log";
        REQUIRE(sentinel.good());
    }
    auto second = store.open("project", "instance");
    REQUIRE(second.has_value());
    // Rapid opens exercise distinct results, but do not force equal timestamps.
    CHECK(firstPath != second->path());
    std::ifstream existing(firstPath, std::ios::binary);
    REQUIRE(existing.good());
    CHECK(std::string(std::istreambuf_iterator<char>(existing), {}) == "keep existing log");
    CHECK(std::filesystem::is_regular_file(firstPath));
    CHECK(std::filesystem::is_regular_file(second->path()));
}

TEST_CASE("LogStore keeps adversarial IDs as filename components", "[logstore]") {
    TemporaryDirectory temp;
    const auto root = temp.path() / "logs";
    stackpad::LogStore store(root);
    const std::string ids[] = {
        "../outside", "a/b", "a\\\\b", "CON", "NUL.txt", "name:with*reserved?chars",
    };
    for (const auto& id : ids) {
        auto result = store.open(id, id);
        REQUIRE(result.has_value());
        CHECK(result->path().parent_path() == root);
        CHECK(std::filesystem::is_regular_file(result->path()));
    }
    CHECK_FALSE(std::filesystem::exists(temp.path() / "outside"));
}

TEST_CASE("LogStore reports an unusable log root", "[logstore]") {
    TemporaryDirectory temp;
    REQUIRE(std::filesystem::create_directories(temp.path()));
    const auto root = temp.path() / "not-a-directory";
    {
        std::ofstream blocker(root);
        REQUIRE(blocker.good());
    }
    stackpad::LogStore store(root);
    auto result = store.open("project", "instance");
    REQUIRE_FALSE(result.has_value());
    CHECK(result.error());
}

TEST_CASE("LogStore appends timestamped stream-tagged lines without changing callbacks",
          "[logstore]") {
    TemporaryDirectory temp;
    stackpad::LogStore store(temp.path());
    const stackpad::LogLine lines[] = {
        {stackpad::OutputStream::Stdout, "VITE ready at http://localhost:5173"},
        {stackpad::OutputStream::Stderr, "⚠ build warning: café"},
        {stackpad::OutputStream::Stdout, "ready"},
    };
    const auto originals = std::array{lines[0], lines[1], lines[2]};
    std::filesystem::path path;
    {
        auto result = store.open("project", "instance");
        REQUIRE(result.has_value());
        auto file = std::move(*result);
        path = file.path();
        CHECK(std::filesystem::file_size(path) == 0);
        for (const auto& line : lines) REQUIRE(file.append(line).has_value());
    }

    std::ifstream input(path, std::ios::binary);
    REQUIRE(input.good());
    const std::string contents(std::istreambuf_iterator<char>(input), {});
    const std::regex record(
        R"(^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?Z \[(stdout|stderr)\] .+$)");
    std::istringstream records(contents);
    std::string line;
    std::vector<std::string> actual;
    while (std::getline(records, line)) {
        CHECK(std::regex_match(line, record));
        actual.push_back(line);
    }
    REQUIRE(actual.size() == 3);
    CHECK(actual[0].ends_with("[stdout] VITE ready at http://localhost:5173"));
    CHECK(actual[1].ends_with("[stderr] ⚠ build warning: café"));
    CHECK(actual[2].ends_with("[stdout] ready"));
    for (std::size_t i = 0; i < std::size(lines); ++i) {
        CHECK(lines[i].stream == originals[i].stream);
        CHECK(lines[i].text == originals[i].text);
    }
}

TEST_CASE("LogStore caps saved output at 20 MB with one truncation marker", "[logstore]") {
    constexpr std::uintmax_t cap = 20'000'000;
    const std::string marker = "[log truncated]\n";
    TemporaryDirectory temp;
    stackpad::LogStore store(temp.path());

    std::size_t recordPrefix = 0;
    {
        auto sample = store.open("project", "sample");
        REQUIRE(sample.has_value());
        REQUIRE(sample->append({stackpad::OutputStream::Stdout, "x"}).has_value());
        std::ifstream input(sample->path(), std::ios::binary);
        REQUIRE(input.good());
        std::string record;
        REQUIRE(std::getline(input, record));
        REQUIRE(record.ends_with("[stdout] x"));
        recordPrefix = record.size() - 1; // Includes timestamp and stream tag, excludes payload.
    }

    auto result = store.open("project", "instance");
    REQUIRE(result.has_value());
    auto file = std::move(*result);
    const auto path = file.path();
    const std::size_t payloadSize =
        static_cast<std::size_t>(cap - marker.size()) - recordPrefix - 1;
    const std::string payload(payloadSize, 'a');
    const stackpad::LogLine boundary{stackpad::OutputStream::Stdout, payload};
    REQUIRE(file.append(boundary).has_value());
    CHECK(std::filesystem::file_size(path) == cap - marker.size());

    const stackpad::LogLine overflow{stackpad::OutputStream::Stderr, "must not be saved"};
    REQUIRE(file.append(overflow).has_value());
    CHECK(overflow.text == "must not be saved");
    CHECK(std::filesystem::file_size(path) == cap);

    const stackpad::LogLine later{stackpad::OutputStream::Stdout, "later"};
    REQUIRE(file.append(later).has_value());
    CHECK(later.text == "later");
    CHECK(std::filesystem::file_size(path) == cap);

    std::ifstream input(path, std::ios::binary);
    REQUIRE(input.good());
    input.seekg(-static_cast<std::streamoff>(marker.size()), std::ios::end);
    std::string tail(marker.size(), '\0');
    input.read(tail.data(), static_cast<std::streamsize>(tail.size()));
    REQUIRE(input.gcount() == static_cast<std::streamsize>(tail.size()));
    CHECK(tail == marker);
}

TEST_CASE("LogStore writes only the marker when the first line exceeds the cap", "[logstore]") {
    constexpr std::uintmax_t cap = 20'000'000;
    const std::string marker = "[log truncated]\n";
    TemporaryDirectory temp;
    stackpad::LogStore store(temp.path());
    auto result = store.open("project", "instance");
    REQUIRE(result.has_value());
    auto file = std::move(*result);
    const auto path = file.path();

    const stackpad::LogLine huge{stackpad::OutputStream::Stderr,
                                 std::string(static_cast<std::size_t>(cap + 1), 'z')};
    REQUIRE(file.append(huge).has_value());
    CHECK(huge.text.size() == cap + 1);
    CHECK(std::filesystem::file_size(path) == marker.size());

    REQUIRE(file.append({stackpad::OutputStream::Stdout, "ignored"}).has_value());
    CHECK(std::filesystem::file_size(path) == marker.size());
    std::ifstream input(path, std::ios::binary);
    REQUIRE(input.good());
    std::string savedMarker(marker.size(), '\0');
    input.read(savedMarker.data(), static_cast<std::streamsize>(savedMarker.size()));
    REQUIRE(input.gcount() == static_cast<std::streamsize>(savedMarker.size()));
    CHECK(savedMarker == marker);
}

TEST_CASE("InstanceStatus accepts only documented state transitions", "[process][status]") {
    constexpr InstanceState states[] = {
        InstanceState::Idle, InstanceState::Starting, InstanceState::Running,
        InstanceState::Exited, InstanceState::Failed, InstanceState::Stopped,
    };
    for (const auto from : states) {
        for (const auto next : states) {
            InstanceStatus status;
            if (from != InstanceState::Idle) {
                REQUIRE(status.transitionTo(InstanceState::Starting));
                if (from == InstanceState::Running || from == InstanceState::Exited ||
                    from == InstanceState::Stopped) {
                    REQUIRE(status.transitionTo(InstanceState::Running));
                    if (from == InstanceState::Exited)
                        REQUIRE(status.transitionTo(from, ProcessExit{0, false}));
                    else if (from == InstanceState::Stopped)
                        REQUIRE(status.transitionTo(
                            from, ProcessExit{7, false, ProcessExitCause::RequestedStop}));
                } else if (from == InstanceState::Failed) {
                    REQUIRE(status.transitionTo(from));
                }
            }
            CHECK(status.state() == from);

            std::optional<ProcessExit> details;
            if (from == InstanceState::Running && next == InstanceState::Exited)
                details = ProcessExit{0, false};
            else if (from == InstanceState::Running && next == InstanceState::Failed)
                details = ProcessExit{1, false};
            else if (from == InstanceState::Running && next == InstanceState::Stopped)
                details = ProcessExit{1, false, ProcessExitCause::RequestedStop};

            const bool accepted =
                ((from == InstanceState::Idle || from == InstanceState::Exited ||
                  from == InstanceState::Failed || from == InstanceState::Stopped) &&
                 next == InstanceState::Starting) ||
                (from == InstanceState::Starting &&
                 (next == InstanceState::Running || next == InstanceState::Failed)) ||
                (from == InstanceState::Running &&
                 (next == InstanceState::Exited || next == InstanceState::Failed ||
                  next == InstanceState::Stopped));
            CHECK(status.transitionTo(next, details) == accepted);
            if (!accepted) CHECK(status.state() == from);
        }
    }
}

TEST_CASE("InstanceStatus rejects invalid transitions without changing details", "[process][status]") {
    InstanceStatus status;
    REQUIRE(status.transitionTo(InstanceState::Starting));
    REQUIRE(status.transitionTo(InstanceState::Running));
    const ProcessExit exit{23, true, ProcessExitCause::RequestedStop};
    REQUIRE(status.transitionTo(InstanceState::Stopped, exit));

    CHECK_FALSE(status.transitionTo(InstanceState::Running));
    CHECK(status.state() == InstanceState::Stopped);
    REQUIRE(status.exit().has_value());
    CHECK(status.exit()->code == exit.code);
    CHECK(status.exit()->forced == exit.forced);
    CHECK(status.exit()->cause == exit.cause);
}

TEST_CASE("InstanceStatus rejects terminal transitions with mismatched exit details",
          "[process][status]") {
    const ProcessExit invalid_details[] = {
        {0, false, ProcessExitCause::RequestedStop},
        {1, false, ProcessExitCause::Unrequested},
    };
    for (const auto details : invalid_details) {
        InstanceStatus status;
        REQUIRE(status.transitionTo(InstanceState::Starting));
        REQUIRE(status.transitionTo(InstanceState::Running));
        CHECK_FALSE(status.transitionTo(InstanceState::Exited, details));
        CHECK(status.state() == InstanceState::Running);
        CHECK_FALSE(status.exit().has_value());
    }
}

TEST_CASE("InstanceStatus restart clears prior run details", "[process][status]") {
    InstanceStatus status;
    REQUIRE(status.transitionTo(InstanceState::Starting));
    REQUIRE(status.transitionTo(InstanceState::Running));
    REQUIRE(status.transitionTo(InstanceState::Failed, ProcessExit{9, false}));
    REQUIRE(status.transitionTo(InstanceState::Starting));
    CHECK(status.state() == InstanceState::Starting);
    CHECK_FALSE(status.exit().has_value());
}

TEST_CASE("InstanceStatus classifies running exits by cause and code", "[process][status]") {
    struct ExitCase {
        std::uint32_t code;
        ProcessExitCause cause;
        InstanceState expected;
    };
    const ExitCase cases[] = {
        {0, ProcessExitCause::Unrequested, InstanceState::Exited},
        {1, ProcessExitCause::Unrequested, InstanceState::Failed},
        {0, ProcessExitCause::RequestedStop, InstanceState::Stopped},
        {1, ProcessExitCause::RequestedStop, InstanceState::Stopped},
    };

    for (const auto& test : cases) {
        InstanceStatus status;
        REQUIRE(status.transitionTo(InstanceState::Starting));
        REQUIRE(status.transitionTo(InstanceState::Running));
        REQUIRE(status.transitionTo(test.expected, ProcessExit{test.code, false, test.cause}));
        CHECK(status.state() == test.expected);
        REQUIRE(status.exit().has_value());
        CHECK(status.exit()->code == test.code);
        CHECK(status.exit()->cause == test.cause);
    }
}

} // namespace

TEST_CASE("Core test runner executes a test", "[foundation]") {
    SUCCEED();
}
