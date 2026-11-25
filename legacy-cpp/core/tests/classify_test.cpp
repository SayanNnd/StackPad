#include <catch2/catch_test_macros.hpp>

#include "stackpad/classify.hpp"

TEST_CASE("LineClassifier recognizes error tokens case-insensitively") {
    const stackpad::LineClassifier classifier;
    for (auto line : {"error: failed", "2 ERRORS found", "ERR! missing module", "Traceback (most recent call last)"})
        CHECK(classifier.isErrorLooking(line));
    CHECK(classifier.isErrorLooking("npm install failed; npm ERR!"));
}

TEST_CASE("LineClassifier rejects benign summaries but retains real errors") {
    const stackpad::LineClassifier classifier;
    for (auto line : {"0 errors", "No errors found", "[0 errors]", "[no errors]", "Build complete"})
        CHECK_FALSE(classifier.isErrorLooking(line));
    for (auto line : {"terror errorless", "0 errors, 0 warnings; no\terrors", "ERR !"})
        CHECK_FALSE(classifier.isErrorLooking(line));
    CHECK(classifier.isErrorLooking("0 errors; error: failed"));
    CHECK(classifier.isErrorLooking("0 errors, 0 warnings; no errors; Traceback occurred"));
}
