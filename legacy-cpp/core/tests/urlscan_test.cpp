#include <catch2/catch_test_macros.hpp>

#include "stackpad/urlscan.hpp"

#include <filesystem>
#include <fstream>
#include <string>
#include <vector>

TEST_CASE("captured Vite, Next.js, Expo, and Node log excerpts scan correctly") {
    const auto fixtureLines = [](const char* name) {
        std::ifstream input(std::filesystem::path(STACKPAD_FIXTURE_DIR) / "logs" / name);
        REQUIRE(input.good());
        std::string line;
        std::vector<std::string> result;
        while (std::getline(input, line)) {
            if (!line.starts_with("#") && !line.empty()) result.push_back(line);
        }
        return result;
    };
    const auto scan = [&](const char* name, stackpad::UrlScanner& scanner) {
        bool changed = false;
        for (const auto& line : fixtureLines(name))
            changed = scanner.scan(line).has_value() || changed;
        return changed;
    };
    stackpad::UrlScanner vite;
    CHECK(scan("vite.log", vite));
    CHECK(vite.current().browser == "http://localhost:5173/");
    stackpad::UrlScanner next;
    CHECK(scan("next.log", next));
    CHECK(next.current().browser == "http://localhost:3000");
    stackpad::UrlScanner expo;
    CHECK(scan("expo.log", expo));
    CHECK(expo.current().expo == "exp://192.168.1.10:19000");
    stackpad::UrlScanner node;
    CHECK(scan("node.log", node));
    CHECK(node.current().browser == "http://127.0.0.1:60753/");
}

TEST_CASE("URL scanner extracts local browser URLs and keeps priority") {
    stackpad::UrlScanner scanner;
    const auto local = scanner.scan("\x1b[32mLocal:\x1b[0m http://localhost:5173/path?q=1#top");
    REQUIRE(local.has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/path?q=1#top");
    const auto network = scanner.scan("Network: http://127.0.0.1:3000/");
    CHECK_FALSE(network.has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/path?q=1#top");
}

TEST_CASE("URL scanner ignores non-loopback and preserves first equal-priority URL") {
    stackpad::UrlScanner scanner;
    const auto first = scanner.scan("http://localhost:3000/first, then http://localhost:4000/second");
    CHECK(first.has_value());
    CHECK(scanner.current().browser == "http://localhost:3000/first");
    stackpad::UrlScanner invalid;
    CHECK_FALSE(invalid.scan("http://192.168.1.2:3000/").has_value());
    CHECK_FALSE(invalid.scan("http://localhost/").has_value());
    CHECK_FALSE(invalid.current().browser);
}

TEST_CASE("URL scanner supports HTTPS and keeps suffix before trailing punctuation") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Local: https://localhost:8443/app?q=ok#view.").has_value());
    CHECK(scanner.current().browser == "https://localhost:8443/app?q=ok#view");
}

TEST_CASE("URL scanner strips quote wrappers and ANSI CSI sequences") {
    stackpad::UrlScanner quoted;
    REQUIRE(quoted.scan("URL: \"https://localhost:8443/a?b=2#c\"").has_value());
    CHECK(quoted.current().browser == "https://localhost:8443/a?b=2#c");

    stackpad::UrlScanner colored;
    REQUIRE(colored.scan("\x1b[38:2::255:0:0mLocal:\x1b[0m http://localhost:5173/\x1b[?25l").has_value());
    CHECK(colored.current().browser == "http://localhost:5173/");
}

TEST_CASE("URL scanner chooses Local over Network on one line") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Network: http://127.0.0.1:3000/ Local: http://localhost:5173/").has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/");
}

TEST_CASE("URL scanner finds a labeled URL after repeated invalid URL tokens") {
    std::string line;
    for (int i = 0; i < 4096; ++i) line += "http://localhost:invalid ";
    line += "Local: http://localhost:5173/ready";
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan(line).has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/ready");
}

TEST_CASE("same-value Local observation upgrades priority without notification") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Network: http://localhost:5173/").has_value());
    CHECK_FALSE(scanner.scan("Local: http://localhost:5173/").has_value());
    CHECK_FALSE(scanner.scan("http://127.0.0.1:3000/").has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/");
}

TEST_CASE("URL scanner selects browser and Expo URLs from one line") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Local: http://localhost:5173/ Metro: exp://192.168.1.4:8081").has_value());
    CHECK(scanner.current().browser == "http://localhost:5173/");
    CHECK(scanner.current().expo == "exp://192.168.1.4:8081");
}

TEST_CASE("URL scanner rejects malformed localhost ports and authorities") {
    for (const auto host : {"localhost", "127.0.0.1"}) {
        for (const auto suffix : {":0/", ":65536/", ":text/", ":5173:9000/",
                                  ":4294967297/", ":99999999999999999999999/"}) {
            stackpad::UrlScanner scanner;
            CHECK_FALSE(scanner.scan(std::string("http://") + host + suffix).has_value());
            CHECK_FALSE(scanner.current().browser);
        }
    }
}

TEST_CASE("manual scheme matching is case-insensitive and preserves original URL") {
    stackpad::UrlScanner scanner("HTTP://localhost:8080/Original");
    CHECK(scanner.current().browser == "HTTP://localhost:8080/Original");
    CHECK_FALSE(scanner.scan("http://localhost:3000/").has_value());
}

TEST_CASE("URL scanner does not treat nested URL text as a second URL") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("http://localhost:3000/path/https://localhost:4000/inner").has_value());
    CHECK(scanner.current().browser == "http://localhost:3000/path/https://localhost:4000/inner");
    stackpad::UrlScanner query;
    CHECK_FALSE(query.scan("https://example.org/?next=http://localhost:3000").has_value());
    CHECK_FALSE(query.current().browser);
}

TEST_CASE("manual browser URL overrides browser slot, not Expo slot") {
    stackpad::UrlScanner scanner("http://localhost:8080/manual");
    CHECK_FALSE(scanner.scan("http://localhost:3000/").has_value());
    CHECK(scanner.scan("exp://192.168.1.3:8081").has_value());
    CHECK(scanner.current().browser == "http://localhost:8080/manual");
    CHECK(scanner.current().expo == "exp://192.168.1.3:8081");
}

TEST_CASE("manual Expo URL overrides Expo slot, not browser slot") {
    stackpad::UrlScanner scanner("exp://192.168.1.9:8081");
    CHECK(scanner.scan("http://127.0.0.1:3000/").has_value());
    CHECK_FALSE(scanner.scan("exp://192.168.1.3:8081").has_value());
    CHECK(scanner.current().browser == "http://127.0.0.1:3000/");
    CHECK(scanner.current().expo == "exp://192.168.1.9:8081");
}

TEST_CASE("URL scanner upgrades Network to unlabeled to Local and reports changes") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Network: http://127.0.0.1:5173/").has_value());
    CHECK(scanner.current().browser == "http://127.0.0.1:5173/");
    REQUIRE(scanner.scan("http://localhost:3000/").has_value());
    CHECK(scanner.current().browser == "http://localhost:3000/");
    REQUIRE(scanner.scan("Local: http://localhost:4173/").has_value());
    CHECK(scanner.current().browser == "http://localhost:4173/");
    CHECK_FALSE(scanner.scan("Local: http://localhost:4173/").has_value());
}

TEST_CASE("Expo URL has independent first-wins slot") {
    stackpad::UrlScanner scanner;
    REQUIRE(scanner.scan("Metro waiting on exp://192.168.1.4:8081").has_value());
    CHECK_FALSE(scanner.scan("exp://192.168.1.5:8082").has_value());
    CHECK(scanner.current().expo == "exp://192.168.1.4:8081");
}
