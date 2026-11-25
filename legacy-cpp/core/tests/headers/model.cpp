#include "stackpad/model.hpp"

#include <type_traits>

static_assert(std::is_default_constructible_v<stackpad::Command>);
static_assert(std::is_default_constructible_v<stackpad::Instance>);
static_assert(std::is_default_constructible_v<stackpad::Project>);

int main() {}
