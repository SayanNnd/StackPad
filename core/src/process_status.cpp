#include "stackpad/process.hpp"

namespace stackpad {

InstanceState InstanceStatus::state() const {
    return state_;
}

std::optional<ProcessExit> InstanceStatus::exit() const {
    return exit_;
}

bool InstanceStatus::transitionTo(InstanceState next, std::optional<ProcessExit> exit) {
    bool valid = false;
    switch (state_) {
    case InstanceState::Idle:
    case InstanceState::Exited:
    case InstanceState::Failed:
    case InstanceState::Stopped:
        valid = next == InstanceState::Starting && !exit;
        break;
    case InstanceState::Starting:
        valid = (next == InstanceState::Running && !exit)
            || (next == InstanceState::Failed && !exit);
        break;
    case InstanceState::Running:
        if (exit) {
            const auto expected = exit->cause == ProcessExitCause::RequestedStop
                ? InstanceState::Stopped
                : exit->code == 0 ? InstanceState::Exited : InstanceState::Failed;
            valid = next == expected;
        }
        break;
    }

    if (!valid) {
        return false;
    }
    state_ = next;
    exit_ = std::move(exit);
    return true;
}

} // namespace stackpad
