#include "stackpad/detect.hpp"

#include <catch2/catch_test_macros.hpp>

#include <algorithm>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <stdexcept>
#include <string>
#include <vector>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#endif

namespace {
std::filesystem::path fixture(const char* name) {
    return std::filesystem::path(STACKPAD_FIXTURE_DIR) / name;
}

struct TempDirectory {
    std::filesystem::path path;
    TempDirectory() {
        const auto base = std::filesystem::temp_directory_path();
        for (int attempt = 0; attempt < 100; ++attempt) {
            path = base / ("stackpad-detect-" + std::to_string(
                std::chrono::steady_clock::now().time_since_epoch().count()) +
                "-" + std::to_string(attempt));
            std::error_code error;
            if (std::filesystem::create_directory(path, error)) return;
            if (error) throw std::filesystem::filesystem_error(
                "create temporary test directory", path, error);
        }
        throw std::runtime_error("could not create unique temporary test directory");
    }
    ~TempDirectory() { std::error_code error; std::filesystem::remove_all(path, error); }
};

void runnable(const std::filesystem::path& folder) {
    std::filesystem::create_directories(folder);
    std::ofstream(folder / "package.json")
        << R"({"scripts":{"start":"node server.js"}})";
}
}

TEST_CASE("Detector recognizes seeded Vite and npm script", "[detect]") {
    const auto result = stackpad::Detector{}.detect(fixture("vite-react"));
    CHECK(result.stack == stackpad::DetectedStack::Vite);
    REQUIRE(result.command);
    CHECK(result.command->executable == "npm");
    CHECK(result.command->args == std::vector<std::string>{"run", "dev"});
}

TEST_CASE("Detector recognizes seeded Node and npm script", "[detect]") {
    const auto result = stackpad::Detector{}.detect(fixture("plain-node-api"));
    CHECK(result.stack == stackpad::DetectedStack::Node);
    REQUIRE(result.command);
    CHECK(result.command->executable == "npm");
    CHECK(result.command->args == std::vector<std::string>{"run", "start"});
}

TEST_CASE("Detector recognizes seeded Expo and npm script", "[detect]") {
    const auto result = stackpad::Detector{}.detect(fixture("expo-app"));
    CHECK(result.stack == stackpad::DetectedStack::Expo);
    REQUIRE(result.command);
    CHECK(result.command->executable == "npm");
    CHECK(result.command->args == std::vector<std::string>{"run", "start"});
}

TEST_CASE("Detector recognizes monorepo leaves", "[detect]") {
    const auto root = fixture("monorepo-front-back");
    const auto frontend = stackpad::Detector{}.detect(root / "frontend");
    const auto backend = stackpad::Detector{}.detect(root / "backend");
    CHECK(frontend.stack == stackpad::DetectedStack::Vite);
    REQUIRE(frontend.command);
    CHECK(frontend.command->args == std::vector<std::string>{"run", "dev"});
    CHECK(backend.stack == stackpad::DetectedStack::Node);
    REQUIRE(backend.command);
    CHECK(backend.command->args == std::vector<std::string>{"run", "start"});
}

TEST_CASE("suggestInstances returns only runnable paths in named monorepo", "[detect]") {
    const auto root = fixture("monorepo-front-back");
    const auto instances = stackpad::Detector{}.suggestInstances(root);
    REQUIRE(instances.size() == 2);
    const auto backend = std::find_if(instances.begin(), instances.end(),
        [&](const auto& item) { return item.workingDir == root / "backend"; });
    const auto frontend = std::find_if(instances.begin(), instances.end(),
        [&](const auto& item) { return item.workingDir == root / "frontend"; });
    REQUIRE(backend != instances.end());
    CHECK(backend->stack == stackpad::DetectedStack::Node);
    CHECK(backend->command.executable == "npm");
    CHECK(backend->command.args == std::vector<std::string>{"run", "start"});
    REQUIRE(frontend != instances.end());
    CHECK(frontend->stack == stackpad::DetectedStack::Vite);
    CHECK(frontend->command.executable == "npm");
    CHECK(frontend->command.args == std::vector<std::string>{"run", "dev"});
}

TEST_CASE("suggestInstances includes runnable root, scans through depth two, and skips excluded directories", "[detect]") {
    TempDirectory temp;
    const auto root = temp.path;
    runnable(root);
    runnable(root / "one" / "two");
    runnable(root / "one" / "two" / "three");
    runnable(root / ".git" / "hidden");
    runnable(root / "node_modules" / "hidden");
    runnable(root / "build" / "hidden");

    const auto instances = stackpad::Detector{}.suggestInstances(root);
    REQUIRE(instances.size() == 2);
    CHECK(instances[0].workingDir == root);
    CHECK(instances[0].stack == stackpad::DetectedStack::Node);
    CHECK(instances[1].workingDir == root / "one" / "two");
    CHECK(instances[1].stack == stackpad::DetectedStack::Node);
}

TEST_CASE("Detector returns no command for unknown and empty folders", "[detect]") {
    const auto unknown = stackpad::Detector{}.detect(fixture("unknown"));
    CHECK(unknown.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(unknown.command);

    const auto empty = stackpad::Detector{}.detect(fixture("empty"));
    CHECK(empty.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(empty.command);
}

TEST_CASE("Detector recognizes Vite script without dependency", "[detect]") {
    CHECK(stackpad::Detector{}.detect(fixture("vite-script-only")).stack == stackpad::DetectedStack::Vite);
}

TEST_CASE("Detector selects package manager from lockfile", "[detect]") {
    const stackpad::Detector detector;
    const auto check = [&](const char* name, stackpad::PackageManager manager,
                           const char* executable) {
        const auto folder = fixture(name);
        CHECK(detector.packageManager(folder) == manager);
        const auto result = detector.detect(folder);
        REQUIRE(result.command);
        CHECK(result.command->executable == executable);
        CHECK(result.command->args == std::vector<std::string>{"run", "dev"});
    };

    check("manager-npm-default", stackpad::PackageManager::Npm, "npm");
    check("manager-npm-lock", stackpad::PackageManager::Npm, "npm");
    check("manager-pnpm", stackpad::PackageManager::Pnpm, "pnpm");
    check("manager-yarn", stackpad::PackageManager::Yarn, "yarn");
    check("manager-bun", stackpad::PackageManager::Bun, "bun");
}

TEST_CASE("Detector recognizes Expo-shaped app.json without command", "[detect]") {
    const auto result = stackpad::Detector{}.detect(fixture("expo-config-only"));
    CHECK(result.stack == stackpad::DetectedStack::Expo);
    CHECK_FALSE(result.command);
}

TEST_CASE("Detector handles malformed and wrongly typed metadata", "[detect]") {
    TempDirectory temp;
    const auto package = temp.path / "package.json";

    std::ofstream(package) << R"({"scripts":)";
    auto result = stackpad::Detector{}.detect(temp.path);
    CHECK(result.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(result.command);

    std::ofstream(package) << R"({"scripts":"start","dependencies":[]})";
    result = stackpad::Detector{}.detect(temp.path);
    CHECK(result.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(result.command);
}

TEST_CASE("Detector does not treat blank scripts or incidental vite text as runnable Vite", "[detect]") {
    TempDirectory temp;
    const auto package = temp.path / "package.json";
    std::ofstream(package) << R"({"scripts":{"start":"   "}})";
    const auto blank = stackpad::Detector{}.detect(temp.path);
    CHECK(blank.stack == stackpad::DetectedStack::Node);
    CHECK_FALSE(blank.command);
    CHECK(stackpad::Detector{}.suggestInstances(temp.path).empty());

    std::ofstream(package) << R"({"scripts":{"dev":"node invite.js","start":"node server.js"}})";
    const auto incidental = stackpad::Detector{}.detect(temp.path);
    CHECK(incidental.stack == stackpad::DetectedStack::Node);
    REQUIRE(incidental.command);
    CHECK(incidental.command->args == std::vector<std::string>{"run", "start"});
}

TEST_CASE("Detector handles missing, empty, and space-containing folders", "[detect]") {
    TempDirectory temp;
    const auto detector = stackpad::Detector{};
    const auto missing = detector.detect(temp.path / "does not exist");
    CHECK(missing.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(missing.command);

    const auto empty = detector.detect(temp.path);
    CHECK(empty.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(empty.command);

    const auto spaced = temp.path / "project with spaces";
    runnable(spaced);
    const auto result = detector.detect(spaced);
    CHECK(result.stack == stackpad::DetectedStack::Node);
    REQUIRE(result.command);
    CHECK(result.command->args == std::vector<std::string>{"run", "start"});
}

#ifdef _WIN32
TEST_CASE("Detector treats a package file denied for sharing as unreadable", "[detect]") {
    TempDirectory temp;
    runnable(temp.path);
    const auto file = temp.path / "package.json";
    const auto handle = CreateFileW(file.c_str(), GENERIC_READ, 0, nullptr, OPEN_EXISTING,
                                    FILE_ATTRIBUTE_NORMAL, nullptr);
    REQUIRE(handle != INVALID_HANDLE_VALUE);
    struct HandleGuard {
        HANDLE value;
        ~HandleGuard() { CloseHandle(value); }
    } guard{handle};

    const auto result = stackpad::Detector{}.detect(temp.path);
    CHECK(result.stack == stackpad::DetectedStack::Unknown);
    CHECK_FALSE(result.command);
}
#endif
