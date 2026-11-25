#pragma once

#include <optional>
#include <string>
#include <string_view>

namespace stackpad {

struct InstanceUrls {
    std::optional<std::string> browser;
    std::optional<std::string> expo;
};

// One scanner per instance run. Manual URL overrides its matching scheme slot.
class UrlScanner {
public:
    explicit UrlScanner(std::optional<std::string> manualUrl = std::nullopt);
    [[nodiscard]] InstanceUrls current() const;

    // Scan one line and report the new selection only if it changed.
    [[nodiscard]] std::optional<InstanceUrls> scan(std::string_view line);

private:
    InstanceUrls urls_;
    int browserPriority_ = 0;
    bool manualExpo_ = false;
};

} // namespace stackpad
