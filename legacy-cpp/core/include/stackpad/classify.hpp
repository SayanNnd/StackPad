#pragma once

#include <string_view>

namespace stackpad {

class LineClassifier {
public:
    [[nodiscard]] bool isErrorLooking(std::string_view line) const;
};

} // namespace stackpad
