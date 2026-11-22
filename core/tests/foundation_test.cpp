#include <catch2/catch_test_macros.hpp>

#include "stackpad/process.hpp"

#include <optional>

namespace {

using stackpad::InstanceState;
using stackpad::InstanceStatus;
using stackpad::ProcessExit;
using stackpad::ProcessExitCause;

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
