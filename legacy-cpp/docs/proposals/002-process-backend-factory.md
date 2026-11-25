# 002: Process backend factory

Approved for Phase 3. Declare `makeProcessBackend()` in `stackpad/process.hpp` to return the native implementation as `std::unique_ptr<ProcessBackend>`. The CLI and integration tests can construct it without depending on Win32 types. The existing interface and its ownership rules are unchanged.
