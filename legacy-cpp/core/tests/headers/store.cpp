#include "stackpad/store.hpp"

#include <type_traits>

static_assert(std::is_default_constructible_v<stackpad::StoreError>);

int main() {}
