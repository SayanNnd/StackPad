#include <catch2/catch_test_macros.hpp>

#include "stackpad/store.hpp"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <chrono>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#endif

namespace {

class TemporaryDirectory {
public:
    TemporaryDirectory() {
        path_ = std::filesystem::temp_directory_path() /
            ("stackpad-store-" + std::to_string(
                std::chrono::steady_clock::now().time_since_epoch().count()));
        std::filesystem::create_directories(path_);
    }
    ~TemporaryDirectory() {
        std::error_code error;
        std::filesystem::remove_all(path_, error);
    }
    const std::filesystem::path& path() const { return path_; }

private:
    std::filesystem::path path_;
};

std::string readFile(const std::filesystem::path& path) {
    std::ifstream file(path, std::ios::binary);
    return {std::istreambuf_iterator<char>(file), {}};
}

void writeFile(const std::filesystem::path& path, const std::string& contents) {
    std::ofstream file(path, std::ios::binary | std::ios::trunc);
    file.write(contents.data(), static_cast<std::streamsize>(contents.size()));
    file.close();
    REQUIRE(file.good());
}

stackpad::Project sampleProject();

template <typename Mutate>
void checkTamperedVaultRejected(Mutate mutate) {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(sampleProject()));

    auto document = nlohmann::json::parse(readFile(file));
    mutate(document["vault"]);
    const auto tampered = document.dump();
    writeFile(file, tampered);

    auto loaded = store.listUnlocked();
    CHECK((!loaded && loaded.error().kind ==
           stackpad::StoreErrorKind::VaultAuthenticationFailed));
    auto added = store.add(sampleProject());
    CHECK((!added && added.error().kind ==
           stackpad::StoreErrorKind::VaultAuthenticationFailed));
    CHECK(readFile(file) == tampered);
}

stackpad::Project sampleProject() {
    using namespace stackpad;
    Instance instance{
        .id = "instance-custom",
        .name = "Frontend",
        .workingDir = std::filesystem::path(u8"Café 项目/frontend"),
        .stack = DetectedStack::Vite,
        .command = {
            .executable = std::filesystem::path(u8"Café 项目/tools/node.exe"),
            .args = {"run", "dev", "--host"},
        },
        .flags = {"--port", "4317", "--strictPort"},
        .environment = {
            {"API_TOKEN", "test-secret-value"},
            {"MODE", "development"},
        },
        .manualUrl = "http://localhost:4317",
    };
    return {
        .id = "project-custom",
        .name = "Café app",
        .root = std::filesystem::path(u8"Café 项目"),
        .instances = {std::move(instance)},
        .lastRun = std::chrono::sys_seconds{std::chrono::seconds{1'700'000'000}},
    };
}

} // namespace

TEST_CASE("ProjectStore round-trips encrypted projects across copied files",
          "[store][serialization][vault]") {
    TemporaryDirectory temp;
    const auto source = temp.path() / "source" / "projects.json";
    const auto copy = temp.path() / "other-machine" / "projects.json";
    const std::string passphrase = "vault-test-passphrase";
    const auto project = sampleProject();

    {
        stackpad::ProjectStore store(source);
        REQUIRE(store.unlock(passphrase));
        REQUIRE(store.add(project));
        store.lock();
    }

    REQUIRE(std::filesystem::is_regular_file(source));
    const auto persisted = readFile(source);
    CHECK(persisted.find("schemaVersion") != std::string::npos);
    CHECK(persisted.find("test-secret-value") == std::string::npos);
    CHECK(persisted.find("development") == std::string::npos);

    stackpad::ProjectStore original(source);
    REQUIRE(original.unlock(passphrase));
    auto summaries = original.list();
    REQUIRE(summaries);
    REQUIRE(summaries->size() == 1);
    const auto& summary = summaries->front();
    CHECK(summary.project.id == project.id);
    CHECK(summary.project.name == project.name);
    CHECK(summary.project.root == project.root);
    REQUIRE(summary.project.instances.size() == 1);
    CHECK(summary.project.instances.front().environment.empty());
    REQUIRE(summary.hasSavedOverrides.size() == 1);
    CHECK(summary.hasSavedOverrides.at(project.instances.front().id));

    auto unlocked = original.listUnlocked();
    REQUIRE(unlocked);
    REQUIRE(unlocked->size() == 1);
    const auto& loaded = unlocked->front();
    CHECK(loaded.id == project.id);
    CHECK(loaded.name == project.name);
    CHECK(loaded.root == project.root);
    CHECK(loaded.lastRun == project.lastRun);
    REQUIRE(loaded.instances.size() == 1);
    const auto& instance = loaded.instances.front();
    CHECK(instance.id == project.instances.front().id);
    CHECK(instance.name == project.instances.front().name);
    CHECK(instance.workingDir == project.instances.front().workingDir);
    CHECK(instance.stack == project.instances.front().stack);
    CHECK(instance.command.executable == project.instances.front().command.executable);
    CHECK(instance.command.args == project.instances.front().command.args);
    CHECK(instance.flags == project.instances.front().flags);
    CHECK(instance.manualUrl == project.instances.front().manualUrl);
    CHECK(instance.environment.size() == 2);
    CHECK(instance.environment.at("API_TOKEN") == "test-secret-value");
    CHECK(instance.environment.at("MODE") == "development");

    std::filesystem::create_directories(copy.parent_path());
    std::filesystem::copy_file(source, copy);
    const auto copiedContents = readFile(copy);
    CHECK(copiedContents == persisted);

    stackpad::ProjectStore moved(copy);
    REQUIRE(moved.unlock(passphrase));
    auto copiedProjects = moved.listUnlocked();
    REQUIRE(copiedProjects);
    REQUIRE(copiedProjects->size() == 1);
    const auto& copiedEnvironment = copiedProjects->front().instances.front().environment;
    CHECK(copiedEnvironment.size() == 2);
    CHECK(copiedEnvironment.at("API_TOKEN") == "test-secret-value");
    CHECK(copiedEnvironment.at("MODE") == "development");

    const auto beforeWrongPassphrase = readFile(copy);
    stackpad::ProjectStore wrongPassword(copy);
    auto wrongUnlock = wrongPassword.unlock("wrong-test-passphrase");
    REQUIRE_FALSE(wrongUnlock);
    CHECK(wrongUnlock.error().kind == stackpad::StoreErrorKind::VaultAuthenticationFailed);
    CHECK(readFile(copy) == beforeWrongPassphrase);
    std::size_t fileCount = 0;
    for (const auto& entry : std::filesystem::recursive_directory_iterator(temp.path())) {
        fileCount += entry.is_regular_file();
    }
    CHECK(fileCount == 2);
}

TEST_CASE("ProjectStore authenticates ciphertext against unambiguous project and instance IDs",
          "[store][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto first = sampleProject();
    first.id = "a:b";
    first.instances.front().id = "c";
    first.instances.front().environment = {{"TOKEN", "first-project-value"}};
    auto second = sampleProject();
    second.id = "a";
    second.instances.front().id = "b:c";
    second.instances.front().environment = {{"TOKEN", "second-project-value"}};

    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(first));
    REQUIRE(store.add(second));

    auto document = nlohmann::json::parse(readFile(file));
    std::swap(document["projects"][0]["environments"]["c"],
              document["projects"][1]["environments"]["b:c"]);
    writeFile(file, document.dump());

    auto loaded = store.listUnlocked();
    CHECK((!loaded && loaded.error().kind ==
           stackpad::StoreErrorKind::VaultAuthenticationFailed));
}

TEST_CASE("ProjectStore detects a changed salt before reading or committing",
          "[store][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(sampleProject()));

    auto document = nlohmann::json::parse(readFile(file));
    auto& salt = document["vault"]["salt"].get_ref<std::string&>();
    REQUIRE_FALSE(salt.empty());
    salt[0] = salt[0] == '0' ? '1' : '0';
    const auto tampered = document.dump();
    writeFile(file, tampered);

    auto loaded = store.listUnlocked();
    CHECK((!loaded && loaded.error().kind ==
           stackpad::StoreErrorKind::VaultAuthenticationFailed));
    auto added = store.add(sampleProject());
    CHECK((!added && added.error().kind ==
           stackpad::StoreErrorKind::VaultAuthenticationFailed));
    CHECK(readFile(file) == tampered);
}

TEST_CASE("ProjectStore rechecks KDF policy before reading or committing",
          "[store][vault]") {
    checkTamperedVaultRejected([](nlohmann::json& vault) {
        vault["opslimit"] = 3;
    });
}

TEST_CASE("ProjectStore rechecks verifier before reading or committing",
          "[store][vault]") {
    checkTamperedVaultRejected([](nlohmann::json& vault) {
        auto& ciphertext = vault["verifier"]["ciphertext"].get_ref<std::string&>();
        REQUIRE_FALSE(ciphertext.empty());
        ciphertext[0] = ciphertext[0] == '0' ? '1' : '0';
    });
}

TEST_CASE("ProjectStore enforces the exact per-instance encrypted size boundary",
          "[store][vault][size]") {
    constexpr std::size_t maxValueBytes = 16 * 1024 * 1024 - 24;
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(sampleProject()));

    auto maximum = sampleProject();
    maximum.id = "maximum-override";
    maximum.instances.front().environment = {
        {"K", std::string(maxValueBytes, 'x')},
    };
    REQUIRE(store.add(maximum));

    store.lock();
    stackpad::ProjectStore reopened(file);
    REQUIRE(reopened.unlock("vault-test-passphrase"));
    auto loaded = reopened.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 2);
    auto saved = std::find_if(loaded->begin(), loaded->end(), [](const auto& project) {
        return project.id == "maximum-override";
    });
    REQUIRE(saved != loaded->end());
    REQUIRE(saved->instances.size() == 1);
    CHECK(saved->instances.front().environment.size() == 1);
    CHECK(saved->instances.front().environment.at("K").size() == maxValueBytes);

    const auto beforeOneOver = readFile(file);
    auto oneOver = sampleProject();
    oneOver.id = "one-over-override";
    oneOver.instances.front().environment = {
        {"K", std::string(maxValueBytes + 1, 'y')},
    };
    auto rejected = reopened.add(oneOver);
    REQUIRE_FALSE(rejected);
    CHECK(rejected.error().kind == stackpad::StoreErrorKind::InvalidProject);
    CHECK(readFile(file) == beforeOneOver);
}

TEST_CASE("ProjectStore rejects an aggregate store over the file-size limit without commit",
          "[store][vault][size]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(sampleProject()));
    const auto before = readFile(file);

    auto large = sampleProject();
    large.id = "aggregate-limit";
    auto second = large.instances.front();
    large.instances.front().id = "large-a";
    large.instances.front().environment = {
        {"K", std::string(16 * 1024 * 1024 - 24, 'a')},
    };
    second.id = "large-b";
    second.environment = {
        {"K", std::string(16 * 1024 * 1024 - 24, 'b')},
    };
    large.instances.push_back(std::move(second));

    auto added = store.add(large);
    CHECK_FALSE(added.has_value());
    if (!added) CHECK(added.error().kind == stackpad::StoreErrorKind::Io);
    CHECK(readFile(file) == before);
}

TEST_CASE("ProjectStore CRUD persists across fresh instances and creates nested storage",
          "[store][crud]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "nested folder" / "projects.json";
    auto project = sampleProject();
    const auto id = project.id;

    {
        stackpad::ProjectStore store(file);
        CHECK(store.list()->empty());
        REQUIRE(store.unlock("vault-test-passphrase"));
        CHECK(store.add(project));
        auto duplicate = store.add(project);
        CHECK_FALSE(duplicate);
        CHECK(duplicate.error().kind == stackpad::StoreErrorKind::AlreadyExists);
    }
    REQUIRE(std::filesystem::is_regular_file(file));

    {
        stackpad::ProjectStore store(file);
        REQUIRE(store.unlock("vault-test-passphrase"));
        auto projects = store.listUnlocked();
        REQUIRE(projects);
        REQUIRE(projects->size() == 1);
        auto changed = projects->front();
        changed.name = "Renamed";
        REQUIRE(store.update(changed));
        auto missing = changed;
        missing.id = "missing-project";
        auto absent = store.update(missing);
        CHECK_FALSE(absent);
        CHECK(absent.error().kind == stackpad::StoreErrorKind::NotFound);
    }
    {
        stackpad::ProjectStore store(file);
        auto summaries = store.list();
        REQUIRE(summaries);
        REQUIRE(summaries->size() == 1);
        CHECK(summaries->front().project.name == "Renamed");
        CHECK(store.remove(id));
        auto absent = store.remove(id);
        CHECK_FALSE(absent);
        CHECK(absent.error().kind == stackpad::StoreErrorKind::NotFound);
    }
    stackpad::ProjectStore empty(file);
    auto summaries = empty.list();
    REQUIRE(summaries);
    CHECK(summaries->empty());
}

TEST_CASE("ProjectStore preserves independent custom instances sharing a folder",
          "[store][serialization][instances]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto project = sampleProject();
    auto first = project.instances.front();
    first.id = "instance-one";
    first.name = "First";
    first.flags = {"--port", "4317", "--strictPort"};
    first.environment["SHARED_KEY"] = "first-value";
    auto second = first;
    second.id = "instance-two";
    second.name = "Second";
    second.command.executable = "other-tool";
    second.command.args = {"serve", "second"};
    second.flags = {"--host", "127.0.0.1"};
    second.environment["SHARED_KEY"] = "second-value";
    second.manualUrl.reset();
    project.instances = {first, second};

    {
        stackpad::ProjectStore store(file);
        REQUIRE(store.unlock("vault-test-passphrase"));
        REQUIRE(store.add(project));

        auto changed = project;
        changed.instances[0].name = "First renamed";
        changed.instances[0].flags = {"--strictPort", "--port", "4320"};
        changed.instances[0].environment["SHARED_KEY"] = "updated-value";
        REQUIRE(store.update(changed));
    }

    stackpad::ProjectStore reopened(file);
    REQUIRE(reopened.unlock("vault-test-passphrase"));
    auto loaded = reopened.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    REQUIRE(loaded->front().instances.size() == 2);
    const auto& instances = loaded->front().instances;
    CHECK(instances[0].id == "instance-one");
    CHECK(instances[0].name == "First renamed");
    CHECK(instances[0].workingDir == instances[1].workingDir);
    CHECK(instances[0].command.executable != instances[1].command.executable);
    CHECK(instances[0].command.args != instances[1].command.args);
    CHECK((instances[0].flags ==
           std::vector<std::string>{"--strictPort", "--port", "4320"}));
    CHECK(instances[0].environment.at("SHARED_KEY") == "updated-value");
    CHECK(instances[0].manualUrl.has_value());
    CHECK(instances[1].id == "instance-two");
    CHECK(instances[1].name == "Second");
    CHECK((instances[1].flags ==
           std::vector<std::string>{"--host", "127.0.0.1"}));
    CHECK(instances[1].environment.at("SHARED_KEY") == "second-value");
    CHECK_FALSE(instances[1].manualUrl.has_value());

    reopened.lock();
    auto summaries = reopened.list();
    REQUIRE(summaries);
    REQUIRE(summaries->size() == 1);
    CHECK(summaries->front().hasSavedOverrides.at("instance-one"));
    CHECK(summaries->front().hasSavedOverrides.at("instance-two"));
    CHECK(summaries->front().project.instances.size() == 2);
}

TEST_CASE("ProjectStore atomically adds locked metadata with instances",
          "[store][atomic-locked-add]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto project = sampleProject();
    project.id = "metadata-project";
    project.instances[0].environment.clear();
    auto second = project.instances[0];
    second.id = "metadata-instance-two";
    second.name = "Second";
    project.instances.push_back(second);

    stackpad::ProjectStore store(file);
    REQUIRE(store.addMetadata(project));
    auto summaries = store.list();
    REQUIRE(summaries);
    REQUIRE(summaries->size() == 1);
    REQUIRE(summaries->front().project.instances.size() == 2);
    CHECK_FALSE(summaries->front().hasSavedOverrides.at(project.instances[0].id));
    CHECK_FALSE(summaries->front().hasSavedOverrides.at(second.id));
    const auto envelope = nlohmann::json::parse(readFile(file));
    CHECK(envelope["vault"].is_null());
    CHECK(envelope["projects"].size() == 1);
    CHECK(envelope["projects"][0]["environments"].is_object());
    CHECK(envelope["projects"][0]["environments"].empty());
}

TEST_CASE("ProjectStore adds locked metadata beside encrypted projects",
          "[store][atomic-locked-add]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto existing = sampleProject();
    {
        stackpad::ProjectStore store(file);
        REQUIRE(store.unlock("vault-test-passphrase"));
        REQUIRE(store.add(existing));
        store.lock();
    }
    const auto before = nlohmann::json::parse(readFile(file));
    const auto oldVault = before["vault"];
    const auto oldEnvironments = before["projects"][0]["environments"];
    auto metadata = existing;
    metadata.id = "metadata-project";
    metadata.instances[0].id = "metadata-instance";
    metadata.instances[0].environment.clear();

    stackpad::ProjectStore locked(file);
    REQUIRE(locked.addMetadata(metadata));
    const auto after = nlohmann::json::parse(readFile(file));
    CHECK(after["vault"] == oldVault);
    CHECK(after["projects"][0]["environments"] == oldEnvironments);
    CHECK(readFile(file).find("test-secret-value") == std::string::npos);
    REQUIRE(locked.unlock("vault-test-passphrase"));
    auto projects = locked.listUnlocked();
    REQUIRE(projects);
    REQUIRE(projects->size() == 2);
    CHECK(projects->front().instances.front().environment.size() == 2);
}

TEST_CASE("ProjectStore rejects invalid locked metadata without changing file",
          "[store][atomic-locked-add]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    auto valid = sampleProject();
    valid.instances.front().environment.clear();
    REQUIRE(store.addMetadata(valid));
    const auto before = readFile(file);

    auto withEnvironment = valid;
    withEnvironment.id = "environment-project";
    withEnvironment.instances.front().environment["SYNTHETIC_KEY"] = "synthetic-value";
    auto invalidId = valid;
    invalidId.id = "";
    auto duplicateInstance = valid;
    duplicateInstance.id = "duplicate-instance-project";
    duplicateInstance.instances.push_back(duplicateInstance.instances.front());
    const auto envRejected = store.addMetadata(withEnvironment);
    const auto idRejected = store.addMetadata(invalidId);
    const auto instanceRejected = store.addMetadata(duplicateInstance);
    const auto duplicateProject = store.addMetadata(valid);
    CHECK((!envRejected && envRejected.error().kind == stackpad::StoreErrorKind::InvalidProject));
    CHECK((!idRejected && idRejected.error().kind == stackpad::StoreErrorKind::InvalidProject));
    CHECK((!instanceRejected && instanceRejected.error().kind == stackpad::StoreErrorKind::InvalidProject));
    CHECK((!duplicateProject && duplicateProject.error().kind == stackpad::StoreErrorKind::AlreadyExists));
    const bool unchanged = readFile(file) == before;
    CHECK(unchanged);
}

TEST_CASE("ProjectStore metadata add after uninitialized unlock leaves vault null",
          "[store][atomic-locked-add]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    auto project = sampleProject();
    project.instances.front().environment.clear();
    REQUIRE(store.addMetadata(project));
    const auto envelope = nlohmann::json::parse(readFile(file));
    CHECK(envelope["vault"].is_null());
    auto projects = store.listUnlocked();
    REQUIRE(projects);
    REQUIRE(projects->size() == 1);
    CHECK(projects->front().instances.front().environment.empty());
}

#ifdef _WIN32
TEST_CASE("ProjectStore metadata add failure preserves file",
          "[store][atomic-locked-add]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto original = sampleProject();
    original.instances.front().environment.clear();
    stackpad::ProjectStore store(file);
    REQUIRE(store.addMetadata(original));
    const auto before = readFile(file);

    HANDLE handle = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    REQUIRE(handle != INVALID_HANDLE_VALUE);
    auto added = original;
    added.id = "second-project";
    added.instances.front().id = "second-instance";
    const auto blocked = store.addMetadata(added);
    CHECK_FALSE(blocked);
    if (!blocked) CHECK(blocked.error().kind == stackpad::StoreErrorKind::Io);
    const bool preserved = readFile(file) == before;
    CHECK(preserved);
    CHECK(CloseHandle(handle) != 0);
}

TEST_CASE("ProjectStore atomic replacement preserves encrypted file when destination is locked",
          "[store][atomic][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto original = sampleProject();
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(original));
    const auto before = readFile(file);
    REQUIRE(before.find("test-secret-value") == std::string::npos);

    HANDLE handle = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    REQUIRE(handle != INVALID_HANDLE_VALUE);

    auto added = original;
    added.id = "second-project";
    added.name = "Second project";
    auto blocked = store.add(added);
    CHECK_FALSE(blocked);
    if (!blocked) {
        CHECK(blocked.error().kind == stackpad::StoreErrorKind::Io);
        CHECK(blocked.error().cause.value() != 0);
    }
    CHECK(readFile(file) == before);
    CHECK(std::distance(std::filesystem::directory_iterator(temp.path()),
                        std::filesystem::directory_iterator{}) == 1);
    CHECK(CloseHandle(handle) != 0);

    REQUIRE(store.add(added));
    stackpad::ProjectStore reopened(file);
    REQUIRE(reopened.unlock("vault-test-passphrase"));
    auto projects = reopened.listUnlocked();
    REQUIRE(projects);
    REQUIRE(projects->size() == 2);
    CHECK(projects->front().id == original.id);
    CHECK(projects->back().id == added.id);
    CHECK(readFile(file).find("test-secret-value") == std::string::npos);
}

TEST_CASE("ProjectStore update preserves encrypted file when destination is locked",
          "[store][atomic][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto original = sampleProject();
    stackpad::ProjectStore store(file);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(original));
    const auto before = readFile(file);
    REQUIRE(before.find("test-secret-value") == std::string::npos);

    HANDLE handle = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    REQUIRE(handle != INVALID_HANDLE_VALUE);

    auto changed = original;
    changed.name = "Updated project";
    auto blocked = store.update(changed);
    CHECK_FALSE(blocked);
    if (!blocked) {
        CHECK(blocked.error().kind == stackpad::StoreErrorKind::Io);
        CHECK(blocked.error().cause.value() != 0);
    }
    const bool preserved = readFile(file) == before;
    CHECK(preserved);
    CHECK(std::distance(std::filesystem::directory_iterator(temp.path()),
                        std::filesystem::directory_iterator{}) == 1);
    CHECK(CloseHandle(handle) != 0);

    REQUIRE(store.update(changed));
    stackpad::ProjectStore reopened(file);
    REQUIRE(reopened.unlock("vault-test-passphrase"));
    auto projects = reopened.listUnlocked();
    REQUIRE(projects);
    REQUIRE(projects->size() == 1);
    CHECK(projects->front().name == "Updated project");
    CHECK(readFile(file).find("test-secret-value") == std::string::npos);
}
#endif

TEST_CASE("ProjectStore supports locked metadata writes without changing saved ciphertext",
          "[store][metadata][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto project = sampleProject();
    const auto originalId = project.instances.front().id;
    stackpad::ProjectStore writer(file);
    REQUIRE(writer.unlock("vault-test-passphrase"));
    REQUIRE(writer.add(project));
    const auto before = nlohmann::json::parse(readFile(file));

    writer.lock();
    auto renamed = project;
    renamed.name = "Metadata-only rename";
    renamed.instances.front().name = "Renamed frontend";
    renamed.instances.front().environment.clear();
    REQUIRE(writer.updateMetadata(renamed));
    auto changedId = renamed;
    changedId.instances.front().id = "different-instance";
    auto rejectedId = writer.updateMetadata(changedId);
    CHECK_FALSE(rejectedId);
    CHECK(rejectedId.error().kind == stackpad::StoreErrorKind::InvalidProject);
    auto addedInstance = renamed.instances.front();
    addedInstance.id = "extra-instance";
    addedInstance.environment.clear();
    REQUIRE(writer.addInstanceMetadata(renamed.id, addedInstance));

    auto after = nlohmann::json::parse(readFile(file));
    REQUIRE(after["projects"][0]["environments"][originalId].is_object());
    CHECK(after["projects"][0]["environments"][originalId] ==
          before["projects"][0]["environments"][originalId]);

    stackpad::ProjectStore reader(file);
    auto summaries = reader.list();
    REQUIRE(summaries);
    REQUIRE(summaries->size() == 1);
    CHECK(summaries->front().project.name == "Metadata-only rename");
    CHECK(summaries->front().project.instances.front().environment.empty());
    CHECK(summaries->front().hasSavedOverrides.at(originalId));
    CHECK_FALSE(summaries->front().hasSavedOverrides.at("extra-instance"));
    REQUIRE(reader.unlock("vault-test-passphrase"));
    auto loaded = reader.listUnlocked();
    REQUIRE(loaded);
    CHECK(loaded->front().instances.front().environment ==
          project.instances.front().environment);
}

TEST_CASE("ProjectStore locked metadata creation and explicit removal preserve metadata",
          "[store][metadata]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "nested" / "projects.json";
    auto project = sampleProject();
    project.instances.clear();
    stackpad::ProjectStore store(file);
    REQUIRE(store.addMetadata(project));
    auto instance = sampleProject().instances.front();
    instance.environment.clear();
    REQUIRE(store.addInstanceMetadata(project.id, instance));
    auto invalid = project;
    invalid.id.clear();
    auto rejected = store.addMetadata(invalid);
    CHECK_FALSE(rejected);
    CHECK(rejected.error().kind == stackpad::StoreErrorKind::InvalidProject);
    REQUIRE(std::filesystem::is_regular_file(file));

    stackpad::ProjectStore reopened(file);
    auto summaries = reopened.list();
    REQUIRE(summaries);
    REQUIRE(summaries->size() == 1);
    REQUIRE(summaries->front().project.instances.size() == 1);
    CHECK_FALSE(summaries->front().hasSavedOverrides.at(instance.id));
    CHECK(reopened.remove(project.id));
    CHECK(reopened.list()->empty());
}

TEST_CASE("ProjectStore full writes require unlock even without overrides",
          "[store][vault]") {
    TemporaryDirectory temp;
    stackpad::ProjectStore store(temp.path() / "projects.json");
    auto project = sampleProject();
    project.instances.front().environment.clear();
    auto added = store.add(project);
    CHECK_FALSE(added);
    CHECK(added.error().kind == stackpad::StoreErrorKind::VaultLocked);
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(project));
    store.lock();
    project.name = "Changed";
    auto updated = store.update(project);
    CHECK_FALSE(updated);
    CHECK(updated.error().kind == stackpad::StoreErrorKind::VaultLocked);
}

TEST_CASE("ProjectStore unlocks metadata-only store and adds secrets without losing metadata",
          "[store][metadata][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    auto metadata = sampleProject();
    metadata.instances.clear();
    stackpad::ProjectStore store(file);
    REQUIRE(store.addMetadata(metadata));

    stackpad::ProjectStore reopened(file);
    REQUIRE(reopened.unlock("vault-test-passphrase"));
    auto complete = metadata;
    auto instance = sampleProject().instances.front();
    complete.instances.push_back(instance);
    REQUIRE(reopened.update(complete));

    stackpad::ProjectStore check(file);
    REQUIRE(check.unlock("vault-test-passphrase"));
    auto loaded = check.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    CHECK(loaded->front().name == metadata.name);
    CHECK(loaded->front().root == metadata.root);
    REQUIRE(loaded->front().instances.size() == 1);
    CHECK(loaded->front().instances.front().environment == instance.environment);
}

TEST_CASE("ProjectStore backs up malformed and unsupported files without replacing them",
          "[store][recovery]") {
    for (const auto& [contents, kind] : {
             std::pair{std::string{"{\"schemaVersion\":"},
                       stackpad::StoreErrorKind::CorruptFile},
             std::pair{std::string{R"({"schemaVersion":987654,"vault":{},"projects":[]})"},
                       stackpad::StoreErrorKind::UnsupportedVersion}}) {
        TemporaryDirectory temp;
        const auto file = temp.path() / "projects.json";
        writeFile(file, contents);

        stackpad::ProjectStore store(file);
        auto listed = store.list();
        REQUIRE_FALSE(listed);
        CHECK(listed.error().kind == kind);
        REQUIRE(listed.error().backup);
        CHECK(std::filesystem::is_regular_file(*listed.error().backup));
        CHECK(readFile(*listed.error().backup) == contents);
        CHECK(readFile(file) == contents);

        auto added = store.addMetadata(sampleProject());
        CHECK_FALSE(added);
        CHECK(readFile(file) == contents);
        CHECK(readFile(*listed.error().backup) == contents);
    }
}

TEST_CASE("ProjectStore future-version backup preserves encrypted bytes and opaque fields",
          "[store][recovery][vault]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore writer(file);
    REQUIRE(writer.unlock("vault-test-passphrase"));
    REQUIRE(writer.add(sampleProject()));
    writer.lock();

    auto document = nlohmann::json::parse(readFile(file));
    document["schemaVersion"] = 987654;
    document["futureField"] = {{"unknown", "future-only"}};
    const auto futureContents = document.dump();
    writeFile(file, futureContents);

    stackpad::ProjectStore reader(file);
    auto listed = reader.list();
    REQUIRE_FALSE(listed);
    CHECK(listed.error().kind == stackpad::StoreErrorKind::UnsupportedVersion);
    REQUIRE(listed.error().backup);
    CHECK(readFile(*listed.error().backup) == futureContents);
    CHECK(readFile(file) == futureContents);
    CHECK(futureContents.find("test-secret-value") == std::string::npos);
    CHECK(futureContents.find("future-only") != std::string::npos);
}

TEST_CASE("ProjectStore rejects malformed known project schema without listing or mutation",
          "[store][recovery]") {
    TemporaryDirectory temp;
    const auto file = temp.path() / "projects.json";
    stackpad::ProjectStore writer(file);
    auto metadata = sampleProject();
    metadata.instances.clear();
    REQUIRE(writer.addMetadata(metadata));

    auto document = nlohmann::json::parse(readFile(file));
    document["projects"] = 42;
    const auto malformed = document.dump();
    writeFile(file, malformed);

    stackpad::ProjectStore reader(file);
    auto listed = reader.list();
    REQUIRE_FALSE(listed);
    CHECK(listed.error().kind == stackpad::StoreErrorKind::CorruptFile);
    REQUIRE(listed.error().backup);
    CHECK(readFile(*listed.error().backup) == malformed);
    CHECK(readFile(file) == malformed);
    auto removed = reader.remove("project-custom");
    CHECK_FALSE(removed);
    CHECK(readFile(file) == malformed);
}

TEST_CASE("ProjectStore default path uses redirected Unicode AppData",
          "[store][path]") {
    TemporaryDirectory temp;
    char* previous = nullptr;
    std::size_t previousSize = 0;
    REQUIRE(_dupenv_s(&previous, &previousSize, "APPDATA") == 0);
    struct RestoreAppData {
        char* value;
        ~RestoreAppData() {
            _putenv_s("APPDATA", value ? value : "");
            free(value);
        }
    } restore{previous};

    const auto appData = temp.path() / std::filesystem::path(u8"App Data Café");
    REQUIRE(_putenv_s("APPDATA", appData.string().c_str()) == 0);
    stackpad::ProjectStore store;
    REQUIRE(store.unlock("vault-test-passphrase"));
    REQUIRE(store.add(sampleProject()));
    CHECK(std::filesystem::is_regular_file(appData / "stackpad" / "projects.json"));
}
