#include "stackpad/process.hpp"

#include <type_traits>

static_assert(std::is_default_constructible_v<stackpad::LogLine>);
static_assert(std::is_default_constructible_v<stackpad::ProcessExit>);
static_assert(std::is_default_constructible_v<stackpad::ProcessMetrics>);
static_assert(std::is_default_constructible_v<stackpad::ProcessCallbacks>);

int main() {}
