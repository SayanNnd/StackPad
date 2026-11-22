#include "stackpad/session.hpp"

#include <type_traits>

static_assert(std::is_default_constructible_v<stackpad::SessionLogLine>);
static_assert(std::is_default_constructible_v<stackpad::LogOpenWarning>);
static_assert(std::is_default_constructible_v<stackpad::SessionEvent>);

int main() {}
