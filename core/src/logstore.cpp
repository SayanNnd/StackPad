#include "stackpad/logstore.hpp"

#include <cerrno>
#include <chrono>
#include <ctime>
#include <fstream>
#include <iomanip>
#include <sstream>
#include <string_view>
#include <utility>

namespace stackpad {
namespace {

std::string encodeId(const std::string& id) {
    constexpr char digits[] = "0123456789abcdef";
    std::string encoded = "x";
    encoded.reserve(1 + id.size() * 2);
    for (const unsigned char byte : id) {
        encoded.push_back(digits[byte >> 4]);
        encoded.push_back(digits[byte & 0x0f]);
    }
    return encoded;
}

std::pair<std::tm, std::chrono::milliseconds::rep> utcComponents(
    std::chrono::system_clock::time_point now) {
    const auto milliseconds = std::chrono::duration_cast<std::chrono::milliseconds>(
        now.time_since_epoch());
    const auto seconds = std::chrono::floor<std::chrono::seconds>(milliseconds);
    const std::time_t time = std::chrono::system_clock::to_time_t(
        std::chrono::system_clock::time_point{seconds});
    std::tm utc{};
#ifdef _WIN32
    gmtime_s(&utc, &time);
#else
    gmtime_r(&time, &utc);
#endif
    return {utc, (milliseconds - seconds).count()};
}

std::string utcTimestamp(std::chrono::system_clock::time_point now) {
    const auto [utc, millisecond] = utcComponents(now);
    std::ostringstream result;
    result << std::put_time(&utc, "%Y%m%dT%H%M%S")
           << std::setw(3) << std::setfill('0')
           << millisecond << 'Z';
    return result.str();
}

std::string utcIsoTimestamp() {
    const auto [utc, millisecond] = utcComponents(std::chrono::system_clock::now());
    std::ostringstream result;
    result << std::put_time(&utc, "%Y-%m-%dT%H:%M:%S")
           << '.' << std::setw(3) << std::setfill('0')
           << millisecond << 'Z';
    return result.str();
}

} // namespace

class LogStore::File::Impl {
public:
    Impl(std::filesystem::path filePath, std::ofstream file)
        : path(std::move(filePath)), stream(std::move(file)) {}

    std::filesystem::path path;
    std::ofstream stream;
    std::uintmax_t bytes = 0;
    bool truncated = false;
};

LogStore::File::File(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
LogStore::File::File(File&&) noexcept = default;
LogStore::File::~File() = default;

const std::filesystem::path& LogStore::File::path() const {
    static const std::filesystem::path empty;
    return impl_ ? impl_->path : empty;
}

std::expected<void, std::error_code> LogStore::File::append(const LogLine& line) {
    if (!impl_ || !impl_->stream.is_open())
        return std::unexpected(std::make_error_code(std::errc::bad_file_descriptor));
    if (!impl_->stream)
        return std::unexpected(std::make_error_code(std::errc::io_error));
    if (impl_->truncated) return {};

    const auto timestamp = utcIsoTimestamp();
    if (timestamp.empty())
        return std::unexpected(std::make_error_code(std::errc::io_error));

    constexpr std::uintmax_t cap = 20'000'000;
    constexpr std::string_view marker = "[log truncated]\n";
    const std::string_view tag =
        line.stream == OutputStream::Stdout ? " [stdout] " : " [stderr] ";
    const auto remaining = cap - marker.size() - impl_->bytes;
    const auto prefixSize = timestamp.size() + tag.size();
    if (prefixSize >= remaining || line.text.size() > remaining - prefixSize - 1) {
        impl_->stream.write(marker.data(), static_cast<std::streamsize>(marker.size()));
        impl_->truncated = true;
        impl_->stream.flush();
        if (!impl_->stream)
            return std::unexpected(std::make_error_code(std::errc::io_error));
        impl_->bytes += marker.size();
        return {};
    }

    impl_->stream.write(timestamp.data(), static_cast<std::streamsize>(timestamp.size()));
    impl_->stream.write(tag.data(), static_cast<std::streamsize>(tag.size()));
    impl_->stream.write(line.text.data(), static_cast<std::streamsize>(line.text.size()));
    impl_->stream.put('\n');
    impl_->stream.flush();
    if (!impl_->stream)
        return std::unexpected(std::make_error_code(std::errc::io_error));
    impl_->bytes += prefixSize + line.text.size() + 1;
    return {};
}

LogStore::LogStore(std::filesystem::path logsDirectory)
    : directory_(std::move(logsDirectory)) {}

std::expected<LogStore::File, std::error_code> LogStore::open(
    const ProjectId& project, const InstanceId& instance) const {
    std::error_code error;
    std::filesystem::create_directories(directory_, error);
    if (error) return std::unexpected(error);

    const auto now = std::chrono::system_clock::now();
    const auto stem = encodeId(project) + "_" + encodeId(instance) + "_" + utcTimestamp(now);
    for (unsigned attempt = 0; attempt < 1000; ++attempt) {
        auto path = directory_ / (stem + "_" + std::to_string(attempt) + ".log");
        std::ofstream stream;
        errno = 0;
        stream.open(path, std::ios::binary | std::ios::out | std::ios::noreplace);
        if (stream) {
            return File(std::make_unique<File::Impl>(std::move(path), std::move(stream)));
        }

        const int openError = errno;
        if (openError == EEXIST) continue;
        return std::unexpected(openError
            ? std::error_code(openError, std::generic_category())
            : std::make_error_code(std::errc::io_error));
    }
    return std::unexpected(std::make_error_code(std::errc::file_exists));
}

} // namespace stackpad
