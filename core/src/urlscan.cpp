#include "stackpad/urlscan.hpp"

#include <cctype>
#include <charconv>

namespace stackpad {
namespace {

std::string stripAnsi(std::string_view line) {
    std::string out;
    out.reserve(line.size());
    for (std::size_t i = 0; i < line.size();) {
        if (line[i] == '\x1b' && i + 1 < line.size() && line[i + 1] == '[') {
            i += 2;
            while (i < line.size() && static_cast<unsigned char>(line[i]) >= 0x30 && static_cast<unsigned char>(line[i]) <= 0x3f) ++i;
            while (i < line.size() && static_cast<unsigned char>(line[i]) >= 0x20 && static_cast<unsigned char>(line[i]) <= 0x2f) ++i;
            if (i < line.size() && static_cast<unsigned char>(line[i]) >= 0x40 && static_cast<unsigned char>(line[i]) <= 0x7e) ++i;
            continue;
        }
        out += line[i++];
    }
    return out;
}

char lower(char c) { return c >= 'A' && c <= 'Z' ? static_cast<char>(c + ('a' - 'A')) : c; }
bool starts(std::string_view text, std::string_view prefix) {
    if (text.size() < prefix.size()) return false;
    for (std::size_t i = 0; i < prefix.size(); ++i) if (lower(text[i]) != prefix[i]) return false;
    return true;
}

bool validPort(std::string_view authority, std::string_view host) {
    if (authority.size() <= host.size() + 1 || authority[host.size()] != ':') return false;
    for (std::size_t i = 0; i < host.size(); ++i) if (lower(authority[i]) != host[i]) return false;
    unsigned port = 0;
    const auto digits = authority.substr(host.size() + 1);
    const auto [end, error] = std::from_chars(digits.data(), digits.data() + digits.size(), port);
    return error == std::errc{} && end == digits.data() + digits.size() && port > 0 && port <= 65535;
}

}

UrlScanner::UrlScanner(std::optional<std::string> manualUrl) {
    if (!manualUrl) return;
    if (starts(*manualUrl, "exp://")) { urls_.expo = *manualUrl; manualExpo_ = true; }
    else if (starts(*manualUrl, "http://") || starts(*manualUrl, "https://")) {
        urls_.browser = *manualUrl;
        browserPriority_ = 3;
    }
}

InstanceUrls UrlScanner::current() const { return urls_; }

std::optional<InstanceUrls> UrlScanner::scan(std::string_view line) {
    const auto text = stripAnsi(line);
    bool changed = false;
    int labelPriority = 2;
    bool hasLabel = false;
    for (std::size_t i = 0; i < text.size();) {
        const std::string_view rest(text.data() + i, text.size() - i);
        if ((!i || !(std::isalnum(static_cast<unsigned char>(text[i - 1])) || text[i - 1] == '_')) &&
            starts(rest, "local:")) { labelPriority = 3; hasLabel = true; i += 6; continue; }
        if ((!i || !(std::isalnum(static_cast<unsigned char>(text[i - 1])) || text[i - 1] == '_')) &&
            starts(rest, "network:")) { labelPriority = 1; hasLabel = true; i += 8; continue; }
        const bool expo = starts(rest, "exp://");
        const bool http = starts(rest, "http://") || starts(rest, "https://");
        if ((!expo && !http) || (i && (std::isalnum(static_cast<unsigned char>(text[i - 1])) || text[i - 1] == '_' || (!hasLabel && (text[i - 1] == ':' || text[i - 1] == '/'))))) { ++i; continue; }
        const auto start = i;
        auto end = i;
        while (end < text.size() && text[end] != ' ' && text[end] != '\t' && text[end] != '\r' && text[end] != '\n') ++end;
        i = end;
        const int priority = labelPriority;
        hasLabel = false;
        labelPriority = 2;
        std::string_view candidate(text.data() + start, end - start);
        while (!candidate.empty() && (candidate.back() == '.' || candidate.back() == ',' || candidate.back() == ';' || candidate.back() == ')' || candidate.back() == ']' || candidate.back() == '}' || candidate.back() == '"' || candidate.back() == '\'' || candidate.back() == '>')) candidate.remove_suffix(1);
        const auto scheme = candidate.find("://") + 3;
        auto authEnd = candidate.find_first_of("/?#", scheme);
        if (authEnd == std::string_view::npos) authEnd = candidate.size();
        const auto authority = candidate.substr(scheme, authEnd - scheme);
        if (expo) {
            if (!manualExpo_ && !urls_.expo && !authority.empty()) {
                urls_.expo = std::string(candidate);
                changed = true;
            }
        } else {
            const bool valid = validPort(authority, "localhost") || validPort(authority, "127.0.0.1");
            if (!valid) continue;
            if (priority > browserPriority_) {
                if (!urls_.browser || *urls_.browser != candidate) {
                    urls_.browser = std::string(candidate);
                    changed = true;
                }
                browserPriority_ = priority;
            }
        }
    }
    return changed ? std::optional<InstanceUrls>(urls_) : std::nullopt;
}

}
