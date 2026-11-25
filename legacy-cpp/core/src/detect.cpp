#include "stackpad/detect.hpp"

#include <nlohmann/json.hpp>

#include <fstream>
#include <algorithm>
#include <system_error>
#include <string>
#include <cctype>

namespace stackpad {
namespace {

using Json = nlohmann::json;

Json readJson(const std::filesystem::path& path) {
    std::error_code error;
    if (!std::filesystem::is_regular_file(path, error) || error) return {};
    std::ifstream input(path);
    if (!input) return {};
    try {
        return Json::parse(input);
    } catch (const Json::exception&) {
        return {};
    }
}

bool runnableScript(const Json& scripts, const char* name) {
    return scripts.is_object() && scripts.contains(name) && scripts[name].is_string() &&
           scripts[name].get_ref<const std::string&>().find_first_not_of(" \t\r\n") != std::string::npos;
}

bool hasScript(const Json& scripts, const char* name) {
    return scripts.is_object() && scripts.contains(name) && scripts[name].is_string();
}

bool runsVite(const std::string& script) {
    for (std::size_t pos = script.find("vite"); pos != std::string::npos;
         pos = script.find("vite", pos + 1)) {
        const auto before = pos == 0 ? '\0' : script[pos - 1];
        const auto after = pos + 4 == script.size() ? '\0' : script[pos + 4];
        if ((pos == 0 || std::isspace(static_cast<unsigned char>(before)) || before == '/' || before == '\\') &&
            (after == '\0' || std::isspace(static_cast<unsigned char>(after)) || after == '.'))
            return true;
    }
    return false;
}

bool hasDependency(const Json& package, const std::string& name) {
    if (!package.is_object()) return false;
    for (const auto* section : {"dependencies", "devDependencies"}) {
        const auto& dependencies = package.value(section, Json::object());
        if (dependencies.is_object() && dependencies.contains(name)) return true;
    }
    return false;
}

} // namespace

std::vector<Instance> Detector::suggestInstances(const std::filesystem::path& root) const {
    static const std::vector<std::filesystem::path> excluded{
        ".git", "node_modules", "build", "dist", "out", "coverage",
        ".next", ".nuxt", ".output", ".turbo", ".expo", ".cache",
        "target", "vendor", "Pods", "DerivedData"
    };
    struct Candidate {
        std::filesystem::path path;
        unsigned depth;
    };
    std::vector<Candidate> pending{{root, 0}};
    std::vector<Instance> instances;
    for (std::size_t i = 0; i < pending.size(); ++i) {
        const auto current = pending[i];
        const auto detection = detect(current.path);
        if (detection.command) {
            Instance instance;
            const auto name = current.path.filename().u8string();
            const auto utf8 = name.empty() ? current.path.u8string() : name;
            instance.name.assign(reinterpret_cast<const char*>(utf8.data()), utf8.size());
            instance.workingDir = current.path;
            instance.stack = detection.stack;
            instance.command = *detection.command;
            instances.push_back(std::move(instance));
        }
        if (current.depth == 2) continue;
        std::error_code error;
        std::filesystem::directory_iterator it(
            current.path, std::filesystem::directory_options::skip_permission_denied, error), end;
        if (error) continue;
        std::vector<std::filesystem::path> children;
        for (; it != end; it.increment(error)) {
            if (error) { error.clear(); continue; }
            const auto& entry = *it;
            const auto name = entry.path().filename();
            if (std::find(excluded.begin(), excluded.end(), name) != excluded.end()) continue;
            std::error_code typeError;
            if (!entry.is_symlink(typeError) && !typeError &&
                entry.is_directory(typeError) && !typeError) children.push_back(entry.path());
        }
        std::sort(children.begin(), children.end());
        for (auto& child : children) pending.push_back({std::move(child), current.depth + 1});
    }
    return instances;
}

PackageManager Detector::packageManager(const std::filesystem::path& folder) const {
    for (const auto& [lockfile, manager] : {
             std::pair{"package-lock.json", PackageManager::Npm},
             std::pair{"pnpm-lock.yaml", PackageManager::Pnpm},
             std::pair{"yarn.lock", PackageManager::Yarn},
             std::pair{"bun.lockb", PackageManager::Bun},
         }) {
        std::error_code error;
        if (std::filesystem::is_regular_file(folder / lockfile, error) && !error) {
            return manager;
        }
    }
    return PackageManager::Npm;
}

Detection Detector::detect(const std::filesystem::path& folder) const {
    const auto package = readJson(folder / "package.json");
    const auto app = readJson(folder / "app.json");
    const auto scripts = package.is_object()
        ? package.value("scripts", Json::object())
        : Json::object();
    const bool expo = hasDependency(package, "expo") ||
                      (app.is_object() && app.contains("expo") && app["expo"].is_object());
    const bool dev = hasScript(scripts, "dev");
    const bool start = hasScript(scripts, "start");
    const bool vite = hasDependency(package, "vite") ||
                      (dev && runsVite(scripts["dev"].get<std::string>()));

    Detection result;
    if (expo) result.stack = DetectedStack::Expo;
    else if (vite) result.stack = DetectedStack::Vite;
    else if (start || dev) result.stack = DetectedStack::Node;
    else return result;

    const auto script = result.stack == DetectedStack::Vite ? "dev" : start ? "start" : "dev";
    if (runnableScript(scripts, script)) {
        const auto manager = packageManager(folder);
        const auto executable = manager == PackageManager::Pnpm ? "pnpm"
            : manager == PackageManager::Yarn ? "yarn"
            : manager == PackageManager::Bun ? "bun" : "npm";
        result.command = Command{executable, {"run", script}};
    }
    return result;
}

} // namespace stackpad
