#include "stackpad/logstore.hpp"
#include "stackpad/session.hpp"

#include <catch2/catch_test_macros.hpp>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <memory>
#include <mutex>
#include <system_error>
#include <thread>
#include <utility>
#include <vector>

namespace {

using namespace std::chrono_literals;
using namespace stackpad;

class TemporaryDirectory {
public:
    TemporaryDirectory() {
        path = std::filesystem::temp_directory_path() /
            ("stackpad-session-" + std::to_string(
                std::chrono::steady_clock::now().time_since_epoch().count()));
        std::filesystem::create_directories(path);
    }
    ~TemporaryDirectory() {
        std::error_code ignored;
        std::filesystem::remove_all(path, ignored);
    }
    std::filesystem::path path;
};

struct Run {
    Run(Instance value, ProcessCallbacks valueCallbacks)
        : instance(std::move(value)), id(instance.id), callbacks(std::move(valueCallbacks)) {}
    Instance instance;
    InstanceId id;
    ProcessCallbacks callbacks;
    bool active = true;
    std::optional<ProcessMetrics> metrics;
    std::error_code metricsError = std::make_error_code(std::errc::operation_not_supported);
    mutable std::mutex mutex;
};

struct FakeBackend;

struct FakeHandle final : ProcessHandle {
    FakeHandle(FakeBackend& owner, std::shared_ptr<Run> value)
        : backend(owner), run(std::move(value)) {}
    ~FakeHandle() override;
    FakeBackend& backend;
    std::shared_ptr<Run> run;
};

struct FakeBackend final : ProcessBackend {
    bool earlyCallbacks = false;
    bool failNextStop = false;
    std::vector<std::shared_ptr<Run>> runs;
    std::vector<InstanceId> stopped;
    std::vector<const ProcessHandle*> stoppedTokens;
    std::error_code stopFailure = std::make_error_code(std::errc::operation_not_permitted);

    std::expected<std::unique_ptr<ProcessHandle>, std::error_code>
    start(const Instance& instance, ProcessCallbacks callbacks) override {
        auto run = std::make_shared<Run>(instance, std::move(callbacks));
        runs.push_back(run);
        auto handle = std::make_unique<FakeHandle>(*this, run);
        if (earlyCallbacks) {
            std::thread worker([run] {
                run->callbacks.onLine(run->id, {OutputStream::Stdout, "http://localhost:4317"});
                run->callbacks.onExit(run->id, {0, false});
                run->active = false;
            });
            worker.join();
        }
        return std::unique_ptr<ProcessHandle>(std::move(handle));
    }

    void end(const std::shared_ptr<Run>& run, ProcessExit exit) {
        if (!run->active) return;
        run->active = false;
        run->callbacks.onExit(run->id, exit);
    }
    std::expected<void, std::error_code> stop(const ProcessHandle& handle) override {
        const auto& fake = dynamic_cast<const FakeHandle&>(handle);
        stoppedTokens.push_back(&handle);
        if (failNextStop) {
            failNextStop = false;
            return std::unexpected(stopFailure);
        }
        if (fake.run->active) {
            stopped.push_back(fake.run->id);
            end(fake.run, {0, false, ProcessExitCause::RequestedStop});
        }
        return {};
    }
    std::expected<void, std::error_code> stopAll() override {
        for (const auto& run : runs)
            if (run->active) {
                stopped.push_back(run->id);
                if (run->callbacks.onExit)
                    end(run, {0, false, ProcessExitCause::RequestedStop});
                else
                    run->active = false;
            }
        return {};
    }
    std::expected<ProcessMetrics, std::error_code>
    sampleMetrics(const ProcessHandle&) override {
        std::lock_guard lock(metricsMutex);
        ++sampleCount;
        auto& run = runs.back();
        std::lock_guard runLock(run->mutex);
        if (!run->active || !run->metrics)
            return std::unexpected(run->metricsError);
        return *run->metrics;
    }
    std::mutex metricsMutex;
    std::size_t sampleCount = 0;
    std::shared_ptr<Run> latest(const InstanceId& id) {
        const auto it = std::find_if(runs.rbegin(), runs.rend(),
            [&](const auto& run) { return run->id == id; });
        return it == runs.rend() ? nullptr : *it;
    }
};

FakeHandle::~FakeHandle() {
    if (run->active) {
        backend.stopped.push_back(run->id);
        backend.end(run, {0, false, ProcessExitCause::RequestedStop});
    }
}

Instance makeInstance(std::string id) {
    return {.id = std::move(id),
            .name = "dev",
            .workingDir = ".",
            .command = {.executable = "test-helper", .args = {}}};
}

Project makeProject(std::vector<Instance> instances) {
    return {.id = "project", .name = "Project", .root = ".", .instances = std::move(instances)};
}

Project savedProject(ProjectStore& store, std::vector<Instance> instances) {
    auto project = makeProject(std::move(instances));
    REQUIRE(store.unlock("session-test-vault"));
    REQUIRE(store.add(project));
    return project;
}

struct EventCollector {
    std::mutex mutex;
    std::vector<SessionEvent> events;
    void add(const SessionEvent& event) {
        std::lock_guard lock(mutex);
        events.push_back(event);
    }
    std::vector<SessionEvent> snapshot() {
        std::lock_guard lock(mutex);
        return events;
    }
};

template <class Predicate>
bool wait_until(Predicate predicate) {
    const auto deadline = std::chrono::steady_clock::now() + 5s;
    while (std::chrono::steady_clock::now() < deadline) {
        if (predicate()) return true;
        std::this_thread::yield();
    }
    return predicate();
}

struct OverlapGate {
    std::mutex mutex;
    std::condition_variable cv;
    int waiting = 0;
    bool release = false;

    void arrive() {
        std::unique_lock lock(mutex);
        ++waiting;
        cv.notify_all();
        cv.wait(lock, [&] { return release; });
    }
    void waitForBoth() {
        std::unique_lock lock(mutex);
        cv.wait(lock, [&] { return waiting == 2; });
        release = true;
        cv.notify_all();
    }
};

TEST_CASE("Session metrics are sampled only while running and cleared when unavailable") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("metrics")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, [](const SessionEvent&) {});

    CHECK_FALSE(session.metrics("metrics"));
    REQUIRE(session.start("metrics"));
    REQUIRE(wait_until([&] {
        std::lock_guard lock(backend.metricsMutex);
        return backend.sampleCount > 0;
    }));
    CHECK_FALSE(session.metrics("metrics"));

    auto run = backend.latest("metrics");
    {
        std::lock_guard lock(run->mutex);
        run->metrics = ProcessMetrics{37.5, 123456};
    }
    REQUIRE(wait_until([&] {
        const auto value = session.metrics("metrics");
        return value && value->workingSetBytes == 123456;
    }));
    CHECK(session.metrics("metrics")->cpuPercent == 37.5);

    {
        std::lock_guard lock(run->mutex);
        run->metrics.reset();
    }
    CHECK(wait_until([&] { return !session.metrics("metrics"); }));
    REQUIRE(session.stop("metrics"));
    CHECK_FALSE(session.metrics("metrics"));
    REQUIRE(session.start("metrics"));
    CHECK_FALSE(session.metrics("metrics"));
    REQUIRE(session.stop("metrics"));
    CHECK_FALSE(session.metrics("metrics"));
}

TEST_CASE("Session starts all instances, attributes output and projects latest logs") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("a"), makeInstance("b")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.runAll());
    REQUIRE(backend.runs.size() == 2);
    CHECK(backend.runs[0]->id == "a");
    CHECK(backend.runs[1]->id == "b");
    backend.runs[1]->callbacks.onLine("b", {OutputStream::Stderr, "Error: http://127.0.0.1:4318/"});
    backend.runs[0]->callbacks.onLine("a", {OutputStream::Stdout, "ready"});
    backend.end(backend.runs[1], {1, false});

    const auto observed = events.snapshot();
    CHECK(std::any_of(observed.begin(), observed.end(), [](const auto& event) {
        return event.instanceId == "b" &&
               std::holds_alternative<SessionLogLine>(event.data) &&
               std::get<SessionLogLine>(event.data).errorLooking;
    }));
    CHECK(std::any_of(observed.begin(), observed.end(), [](const auto& event) {
        if (event.instanceId != "b" || !std::holds_alternative<InstanceUrls>(event.data)) return false;
        return std::get<InstanceUrls>(event.data).browser ==
               std::optional<std::string>{"http://127.0.0.1:4318/"};
    }));
    REQUIRE(session.status("b"));
    REQUIRE(session.status("a"));
    CHECK(session.status("b")->state() == InstanceState::Failed);
    CHECK(session.status("a")->state() == InstanceState::Running);
    REQUIRE(session.logPath("a"));
    REQUIRE(session.logPath("b"));
    CHECK(std::filesystem::exists(*session.logPath("a")));
    CHECK(std::filesystem::exists(*session.logPath("b")));

    REQUIRE(session.stopAll());
    CHECK(session.status("a")->state() == InstanceState::Stopped);
}

bool sameEnvironment(const std::map<std::string, std::string>& left,
                     const std::map<std::string, std::string>& right) {
    return left == right;
}

TEST_CASE("Session stop, restart and repeated launches use current run state") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("a")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    REQUIRE(session.status("a"));
    CHECK(session.status("a")->state() == InstanceState::Running);
    REQUIRE(session.stop("a"));
    REQUIRE(session.status("a"));
    CHECK(session.status("a")->state() == InstanceState::Stopped);
    REQUIRE(session.restart("a"));
    REQUIRE(backend.runs.size() == 2);
    REQUIRE(session.stop("a"));
    const auto observed = events.snapshot();
    std::vector<InstanceState> states;
    for (const auto& event : observed)
        if (event.instanceId == "a" && std::holds_alternative<InstanceStatus>(event.data))
            states.push_back(std::get<InstanceStatus>(event.data).state());
    REQUIRE(states.size() >= 6);
    CHECK(states[0] == InstanceState::Starting);
    CHECK(states[1] == InstanceState::Running);
}

TEST_CASE("Session orders early worker callbacks and destruction stops only its own token") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("mine")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    backend.earlyCallbacks = true;
    EventCollector events;
    backend.earlyCallbacks = false;
    auto foreign = makeInstance("foreign");
    auto foreignTokenResult = backend.start(foreign, {
        .onLine = [](const InstanceId&, const LogLine&) {},
        .onExit = [](const InstanceId&, ProcessExit) {},
    });
    REQUIRE(foreignTokenResult);
    auto foreignToken = std::move(*foreignTokenResult);
    auto foreignRun = backend.latest("foreign");
    REQUIRE(foreignRun);
    backend.earlyCallbacks = true;
    {
        Session session(std::move(project), backend, logs, store,
                        [&](const SessionEvent& event) { events.add(event); });
        REQUIRE(session.start("mine"));
        REQUIRE(session.status("mine"));
        CHECK(session.status("mine")->state() == InstanceState::Exited);
        backend.earlyCallbacks = false;
        REQUIRE(session.start("mine"));
        REQUIRE(backend.runs.size() == 3);
    }
    const auto observed = events.snapshot();
    auto running = std::find_if(observed.begin(), observed.end(), [](const auto& event) {
        return event.instanceId == "mine" && std::holds_alternative<InstanceStatus>(event.data) &&
               std::get<InstanceStatus>(event.data).state() == InstanceState::Running;
    });
    auto line = std::find_if(observed.begin(), observed.end(), [](const auto& event) {
        return event.instanceId == "mine" && std::holds_alternative<SessionLogLine>(event.data);
    });
    auto terminal = std::find_if(observed.begin(), observed.end(), [](const auto& event) {
        return event.instanceId == "mine" && std::holds_alternative<InstanceStatus>(event.data) &&
               std::get<InstanceStatus>(event.data).state() == InstanceState::Exited;
    });
    REQUIRE(running != observed.end());
    REQUIRE(line != observed.end());
    REQUIRE(terminal != observed.end());
    CHECK(running < line);
    CHECK(line < terminal);
    CHECK(foreignRun->active);
    CHECK(foreignToken != nullptr);
    REQUIRE(backend.latest("mine"));
    CHECK_FALSE(backend.latest("mine")->active);
    CHECK(backend.stopped == std::vector<InstanceId>{"mine"});
}

TEST_CASE("Session continues live output when log directory cannot open") {
    TemporaryDirectory temp;
    const auto blocker = temp.path / "not-a-directory";
    { std::ofstream file(blocker); file << "block"; }
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("a")});
    LogStore logs(blocker / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    REQUIRE(backend.latest("a"));
    backend.latest("a")->callbacks.onLine("a", {OutputStream::Stdout, "still live"});
    const auto observed = events.snapshot();
    CHECK(std::any_of(observed.begin(), observed.end(), [](const auto& event) {
        return std::holds_alternative<LogOpenWarning>(event.data);
    }));
    CHECK(std::any_of(observed.begin(), observed.end(), [](const auto& event) {
        return std::holds_alternative<SessionLogLine>(event.data);
    }));
    CHECK_FALSE(session.logPath("a"));
}

TEST_CASE("Session retains a live token after stop fails, then retries that token") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("a")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    auto run = backend.latest("a");
    REQUIRE(run);
    backend.failNextStop = true;
    auto first = session.stop("a");
    REQUIRE_FALSE(first);
    CHECK(first.error() == backend.stopFailure);
    CHECK(run->active);
    REQUIRE(session.status("a"));
    CHECK(session.status("a")->state() == InstanceState::Running);

    REQUIRE(session.stop("a"));
    REQUIRE(backend.stoppedTokens.size() == 2);
    CHECK(backend.stoppedTokens[0] == backend.stoppedTokens[1]);
    CHECK_FALSE(run->active);
    REQUIRE(session.status("a"));
    CHECK(session.status("a")->state() == InstanceState::Stopped);
}

TEST_CASE("Session attributes overlapping callbacks from different instances") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {makeInstance("a"), makeInstance("b")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });
    REQUIRE(session.runAll());
    REQUIRE(backend.runs.size() == 2);

    OverlapGate gate;
    auto a = backend.runs[0];
    auto b = backend.runs[1];
    std::thread workerA([&] {
        gate.arrive();
        a->callbacks.onLine("a", {OutputStream::Stdout, "line-a"});
    });
    std::thread workerB([&] {
        gate.arrive();
        b->callbacks.onLine("b", {OutputStream::Stderr, "line-b"});
    });
    gate.waitForBoth();
    workerA.join();
    workerB.join();

    const auto observed = events.snapshot();
    std::vector<InstanceId> callbackIds;
    for (const auto& event : observed)
        if (std::holds_alternative<SessionLogLine>(event.data))
            callbackIds.push_back(event.instanceId);
    REQUIRE(callbackIds.size() == 2);
    CHECK(std::count(callbackIds.begin(), callbackIds.end(), "a") == 1);
    CHECK(std::count(callbackIds.begin(), callbackIds.end(), "b") == 1);
    auto lineFor = [&](const InstanceId& id, const std::string& text) {
        return std::count_if(observed.begin(), observed.end(), [&](const auto& event) {
            return event.instanceId == id &&
                   std::holds_alternative<SessionLogLine>(event.data) &&
                   std::get<SessionLogLine>(event.data).line.text == text;
        });
    };
    CHECK(lineFor("a", "line-a") == 1);
    CHECK(lineFor("b", "line-b") == 1);
    REQUIRE(session.stopAll());
}

TEST_CASE("Session reads saved flags and environment on each start and restart") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto persisted = makeInstance("a");
    persisted.flags = {"--first"};
    persisted.environment = {{"MODE", "first"}};
    auto project = savedProject(store, {persisted});
    auto metadata = project;
    metadata.instances.front().environment.clear();
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(metadata), backend, logs, store, {});

    REQUIRE(session.start("a"));
    REQUIRE(backend.runs.size() == 1);
    CHECK((backend.runs[0]->instance.flags == std::vector<std::string>{"--first"}));
    CHECK(sameEnvironment(backend.runs[0]->instance.environment, {{"MODE", "first"}}));

    auto changed = persisted;
    changed.flags = {"--second", "--strict"};
    changed.environment = {{"MODE", "second"}};
    REQUIRE(session.updateInstance(changed));
    CHECK((backend.runs[0]->instance.flags == std::vector<std::string>{"--first"}));
    CHECK(sameEnvironment(backend.runs[0]->instance.environment, {{"MODE", "first"}}));
    REQUIRE(session.restart("a"));
    REQUIRE(backend.runs.size() == 2);
    CHECK((backend.runs[1]->instance.flags == std::vector<std::string>{"--second", "--strict"}));
    CHECK(sameEnvironment(backend.runs[1]->instance.environment, {{"MODE", "second"}}));

    auto loaded = store.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    REQUIRE(loaded->front().instances.size() == 1);
    CHECK((loaded->front().instances.front().flags == std::vector<std::string>{"--second", "--strict"}));
    CHECK(sameEnvironment(loaded->front().instances.front().environment, {{"MODE", "second"}}));

    auto externallyChanged = loaded->front();
    externallyChanged.instances.front().flags = {"--external"};
    externallyChanged.instances.front().environment = {{"MODE", "external"}};
    REQUIRE(store.update(externallyChanged));
    REQUIRE(session.restart("a"));
    REQUIRE(backend.runs.size() == 3);
    CHECK((backend.runs[2]->instance.flags == std::vector<std::string>{"--external"}));
    CHECK(sameEnvironment(backend.runs[2]->instance.environment, {{"MODE", "external"}}));
}

TEST_CASE("Session locked launch blocks saved overrides but runAll starts eligible instances") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto secretInstance = makeInstance("secret");
    secretInstance.environment = {{"TOKEN", "synthetic-override"}};
    auto project = savedProject(store, {secretInstance, makeInstance("plain")});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, {});

    REQUIRE(session.start("secret"));
    REQUIRE(backend.latest("secret"));
    const auto active = backend.latest("secret");
    store.lock();
    CHECK(active->active);
    REQUIRE(session.stop("secret"));
    CHECK_FALSE(active->active);

    const auto runsBeforeBatch = backend.runs.size();
    auto runAll = session.runAll();
    CHECK_FALSE(runAll);
    REQUIRE(backend.runs.size() == runsBeforeBatch + 1);
    CHECK(backend.runs.back()->id == "plain");
    CHECK(std::none_of(backend.runs.begin() + static_cast<std::ptrdiff_t>(runsBeforeBatch),
                       backend.runs.end(),
                       [](const auto& run) { return run->id == "secret"; }));
    auto blocked = session.restart("secret");
    CHECK_FALSE(blocked);
    CHECK(backend.runs.size() == runsBeforeBatch + 1);
}

TEST_CASE("Session locked flags-only edit preserves saved overrides for next launch") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto original = makeInstance("a");
    original.flags = {"--before"};
    original.environment = {{"TOKEN", "synthetic-override"}};
    auto project = savedProject(store, {original});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, {});
    store.lock();

    auto changed = original;
    changed.flags = {"--after"};
    changed.environment.clear();
    REQUIRE(session.updateInstance(changed));
    CHECK_FALSE(store.isUnlocked());
    auto launched = session.start("a");
    CHECK_FALSE(launched);
    CHECK(backend.runs.empty());

    REQUIRE(store.unlock("session-test-vault"));
    auto loaded = store.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    REQUIRE(loaded->front().instances.size() == 1);
    CHECK((loaded->front().instances.front().flags == std::vector<std::string>{"--after"}));
    CHECK(sameEnvironment(loaded->front().instances.front().environment, {{"TOKEN", "synthetic-override"}}));
}

TEST_CASE("Session update failure leaves settings unchanged and clearing overrides needs unlocked store") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto original = makeInstance("a");
    original.flags = {"--original"};
    original.environment = {{"TOKEN", "synthetic-override"}};
    auto project = savedProject(store, {original});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, {});
    store.lock();

    auto changed = original;
    changed.flags = {"--changed"};
    changed.environment = {{"TOKEN", "replacement-override"}};
    auto failed = session.updateInstance(changed);
    CHECK_FALSE(failed);
    REQUIRE(store.unlock("session-test-vault"));
    REQUIRE(session.start("a"));
    REQUIRE(backend.runs.size() == 1);
    CHECK((backend.runs[0]->instance.flags == std::vector<std::string>{"--original"}));
    CHECK(sameEnvironment(backend.runs[0]->instance.environment, {{"TOKEN", "synthetic-override"}}));

    REQUIRE(session.stop("a"));
    changed = original;
    changed.flags = {"--cleared"};
    changed.environment.clear();
    REQUIRE(session.updateInstance(changed));
    REQUIRE(session.restart("a"));
    REQUIRE(backend.runs.size() == 2);
    CHECK((backend.runs[1]->instance.flags == std::vector<std::string>{"--cleared"}));
    CHECK(backend.runs[1]->instance.environment.empty());
}

TEST_CASE("Session addInstance persists overrides and launches them when unlocked") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto project = savedProject(store, {});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, {});
    auto added = makeInstance("added");
    added.flags = {"--added"};
    added.environment = {{"TOKEN", "synthetic-override"}};

    REQUIRE(session.addInstance(added));
    REQUIRE(session.start("added"));
    REQUIRE(backend.runs.size() == 1);
    CHECK((backend.runs[0]->instance.flags == std::vector<std::string>{"--added"}));
    CHECK(sameEnvironment(backend.runs[0]->instance.environment, {{"TOKEN", "synthetic-override"}}));

    auto loaded = store.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    REQUIRE(loaded->front().instances.size() == 1);
    CHECK((loaded->front().instances.front().flags == std::vector<std::string>{"--added"}));
    CHECK(sameEnvironment(loaded->front().instances.front().environment,
                          {{"TOKEN", "synthetic-override"}}));
}

TEST_CASE("Session redacts override literals from output and logs before URL scanning") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto instance = makeInstance("a");
    instance.environment = {{"TOKEN", "http://localhost:48123/synthetic-secret"}};
    auto project = savedProject(store, {instance});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    auto run = backend.latest("a");
    REQUIRE(run);
    run->callbacks.onLine("a", {OutputStream::Stdout, "value=http://localhost:48123/synthetic-secret"});
    run->callbacks.onLine("a", {OutputStream::Stdout, "safe output"});

    const auto observed = events.snapshot();
    bool secretVisibleInLiveOutput = false;
    bool safeOutputPreserved = false;
    bool secretUrlEmitted = false;
    for (const auto& event : observed) {
        if (const auto* line = std::get_if<SessionLogLine>(&event.data)) {
            secretVisibleInLiveOutput |= line->line.text.find("synthetic-secret") != std::string::npos;
            safeOutputPreserved |= line->line.text == "safe output";
        }
        if (const auto* urls = std::get_if<InstanceUrls>(&event.data))
            secretUrlEmitted |= (urls->browser && urls->browser->find("synthetic-secret") != std::string::npos) ||
                                (urls->expo && urls->expo->find("synthetic-secret") != std::string::npos);
    }
    CHECK_FALSE(secretVisibleInLiveOutput);
    CHECK(safeOutputPreserved);
    CHECK_FALSE(secretUrlEmitted);

    auto path = session.logPath("a");
    REQUIRE(path);
    std::ifstream file(*path, std::ios::binary);
    const std::string contents((std::istreambuf_iterator<char>(file)), {});
    const bool secretVisibleInFile = contents.find("synthetic-secret") != std::string::npos;
    CHECK_FALSE(secretVisibleInFile);
    CHECK(contents.find("safe output") != std::string::npos);
}

TEST_CASE("Session redaction handles repeated overlapping and contained literals") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto instance = makeInstance("a");
    instance.environment = {
        {"REPEATED", "repeat-sensitive"},
        {"OVERLAP_A", "overlap-sensitive"},
        {"OVERLAP_B", "sensitive-tail"},
        {"CONTAINER", "contained-sensitive-value"},
        {"CONTAINED", "sensitive"},
    };
    auto project = savedProject(store, {instance});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    auto run = backend.latest("a");
    REQUIRE(run);
    run->callbacks.onLine("a", {OutputStream::Stdout,
        "before repeat-sensitive between repeat-sensitive after"});
    run->callbacks.onLine("a", {OutputStream::Stdout,
        "overlap-sensitive-tail"});
    run->callbacks.onLine("a", {OutputStream::Stdout,
        "contained-sensitive-value"});
    run->callbacks.onLine("a", {OutputStream::Stdout, "safe neighbor"});

    const auto observed = events.snapshot();
    std::vector<std::string> liveLines;
    for (const auto& event : observed)
        if (const auto* line = std::get_if<SessionLogLine>(&event.data))
            liveLines.push_back(line->line.text);
    const bool liveSafeNeighborPreserved =
        std::find(liveLines.begin(), liveLines.end(), "safe neighbor") != liveLines.end();
    const bool liveRepeatedLiteralExposed = std::any_of(liveLines.begin(), liveLines.end(),
        [](const auto& line) { return line.find("repeat-sensitive") != std::string::npos; });
    const bool liveOverlapLiteralExposed = std::any_of(liveLines.begin(), liveLines.end(),
        [](const auto& line) { return line.find("overlap-sensitive") != std::string::npos ||
                                     line.find("sensitive-tail") != std::string::npos; });
    const bool liveContainedLiteralExposed = std::any_of(liveLines.begin(), liveLines.end(),
        [](const auto& line) { return line.find("contained-sensitive-value") != std::string::npos ||
                                     line.find("sensitive") != std::string::npos; });
    CHECK(liveSafeNeighborPreserved);
    CHECK_FALSE(liveRepeatedLiteralExposed);
    CHECK_FALSE(liveOverlapLiteralExposed);
    CHECK_FALSE(liveContainedLiteralExposed);

    auto path = session.logPath("a");
    REQUIRE(path);
    std::ifstream file(*path, std::ios::binary);
    const std::string contents((std::istreambuf_iterator<char>(file)), {});
    const bool fileSafeNeighborPreserved = contents.find("safe neighbor") != std::string::npos;
    const bool fileRepeatedLiteralExposed = contents.find("repeat-sensitive") != std::string::npos;
    const bool fileOverlapLiteralExposed = contents.find("overlap-sensitive") != std::string::npos ||
                                           contents.find("sensitive-tail") != std::string::npos;
    const bool fileContainedLiteralExposed = contents.find("contained-sensitive-value") != std::string::npos ||
                                             contents.find("sensitive") != std::string::npos;
    CHECK(fileSafeNeighborPreserved);
    CHECK_FALSE(fileRepeatedLiteralExposed);
    CHECK_FALSE(fileOverlapLiteralExposed);
    CHECK_FALSE(fileContainedLiteralExposed);
}

TEST_CASE("Session override equal to redaction marker preserves unrelated safe lines") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto instance = makeInstance("a");
    instance.environment = {{"TOKEN", "[REDACTED]"}};
    auto project = savedProject(store, {instance});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    EventCollector events;
    Session session(std::move(project), backend, logs, store,
                    [&](const SessionEvent& event) { events.add(event); });

    REQUIRE(session.start("a"));
    auto run = backend.latest("a");
    REQUIRE(run);
    run->callbacks.onLine("a", {OutputStream::Stdout, "safe neighbor"});
    run->callbacks.onLine("a", {OutputStream::Stdout, "literal [REDACTED] value"});

    const auto observed = events.snapshot();
    bool liveSafeNeighborPreserved = false;
    for (const auto& event : observed)
        if (const auto* line = std::get_if<SessionLogLine>(&event.data))
            liveSafeNeighborPreserved |= line->line.text == "safe neighbor";
    CHECK(liveSafeNeighborPreserved);

    auto path = session.logPath("a");
    REQUIRE(path);
    std::ifstream file(*path, std::ios::binary);
    const std::string contents((std::istreambuf_iterator<char>(file)), {});
    const bool fileSafeNeighborPreserved = contents.find("safe neighbor") != std::string::npos;
    CHECK(fileSafeNeighborPreserved);
}

TEST_CASE("Session updating one instance preserves other encrypted overrides") {
    TemporaryDirectory temp;
    ProjectStore store(temp.path / "projects.json");
    auto first = makeInstance("first");
    first.environment = {{"TOKEN", "first-synthetic-override"}};
    auto second = makeInstance("second");
    second.environment = {{"TOKEN", "second-synthetic-override"}};
    auto project = savedProject(store, {first, second});
    LogStore logs(temp.path / "logs");
    FakeBackend backend;
    Session session(std::move(project), backend, logs, store, {});

    first.flags = {"--changed"};
    REQUIRE(session.updateInstance(first));
    auto loaded = store.listUnlocked();
    REQUIRE(loaded);
    REQUIRE(loaded->size() == 1);
    REQUIRE(loaded->front().instances.size() == 2);
    const auto secondLoaded = std::find_if(loaded->front().instances.begin(),
        loaded->front().instances.end(), [](const auto& item) { return item.id == "second"; });
    REQUIRE(secondLoaded != loaded->front().instances.end());
    CHECK(sameEnvironment(secondLoaded->environment, {{"TOKEN", "second-synthetic-override"}}));
}

} // namespace
