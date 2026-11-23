#include "stackpad/classify.hpp"

namespace stackpad {
namespace {
char lower(char c) { return c >= 'A' && c <= 'Z' ? static_cast<char>(c + ('a' - 'A')) : c; }
bool word(char c) { c = lower(c); return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_'; }
bool space(char c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n'; }
}

bool LineClassifier::isErrorLooking(std::string_view line) const {
    std::size_t i = 0;
    while (i < line.size()) {
        if (i && word(line[i - 1])) { ++i; continue; }
        auto equal = [&](std::string_view token) {
            if (i + token.size() > line.size()) return false;
            for (std::size_t j = 0; j < token.size(); ++j)
                if (lower(line[i + j]) != token[j]) return false;
            return i + token.size() == line.size() || !word(line[i + token.size()]);
        };
        if (equal("traceback")) return true;
        if (equal("err") && i + 3 < line.size() && line[i + 3] == '!') return true;
        if (equal("error") || (i + 6 <= line.size() && equal("errors"))) {
            const auto end = i + (equal("errors") ? 6 : 5);
            auto previousEnd = i;
            while (previousEnd && space(line[previousEnd - 1])) --previousEnd;
            const bool separated = previousEnd < i;
            auto p = previousEnd;
            while (p && word(line[p - 1])) --p;
            const auto previous = line.substr(p, previousEnd - p);
            bool benign = previous == "0" || (previous.size() == 2 && lower(previous[0]) == 'n' && lower(previous[1]) == 'o');
            if (benign && !separated) benign = false;
            if (!benign) return true;
            i = end;
        } else ++i;
    }
    return false;
}
}
