# Proposal 003: ProjectStore vault contract

**Status:** Approved at the Phase 7 interface gate. This records the frozen public contract and dependency decision; it does not authorize build-file or dependency changes.

## Scope

Freeze the Phase 7 boundary for one local JSON store and one in-memory vault. Preserve tasks 7.1–7.5. Profiles, `.env` import/export, recovery, cloud sync, and OS-account-bound encryption remain out of scope.

## Frozen public contract

Keep `Project` and `Instance` as the in-memory, decrypted launch model. Add a distinct metadata view so browsing while locked cannot be mistaken for a complete launch configuration:

```cpp
struct ProjectSummary {
    Project project;                 // environment maps are always empty here
    std::map<InstanceId, bool> hasSavedOverrides; // one entry per instance ID
};

enum class StoreErrorKind {
    Io, CorruptFile, UnsupportedVersion, InvalidProject, AlreadyExists,
    NotFound, VaultLocked, VaultAuthenticationFailed, CryptoFailure
};

class ProjectStore {
public:
    ProjectStore();
    explicit ProjectStore(std::filesystem::path file);

    [[nodiscard]] bool isUnlocked() const noexcept;
    [[nodiscard]] std::expected<void, StoreError> unlock(std::string_view passphrase);
    void lock() noexcept;

    [[nodiscard]] std::expected<std::vector<ProjectSummary>, StoreError>
        list() const; // readable metadata, no environment values
    [[nodiscard]] std::expected<std::vector<Project>, StoreError>
        listUnlocked() const; // decrypted values; VaultLocked otherwise

    [[nodiscard]] std::expected<void, StoreError> add(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> addMetadata(const Project& project);
    [[nodiscard]] std::expected<void, StoreError>
        addInstanceMetadata(const ProjectId& project, const Instance& instance);
    [[nodiscard]] std::expected<void, StoreError> update(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> updateMetadata(const Project& project);
    [[nodiscard]] std::expected<void, StoreError> remove(const ProjectId& project);
};
```

`add`/`update` accept full projects and require an unlocked vault. Locked `addMetadata` creates a project with no instances; locked `addInstanceMetadata` adds one instance with no overrides. `updateMetadata` updates non-environment fields of an existing project and its existing instances, preserving opaque encrypted environments by stable IDs; it rejects instance additions/removals and project identity changes. These metadata-only operations never infer “clear overrides” from an empty environment map. `remove` is a deliberate, explicit project-removal operation and may run while locked; it is distinct from a redacted update. This permits ordinary metadata work while locked while preventing secret loss. Deleting a record/ciphertext is an explicit user data-removal operation and is outside the at-rest confidentiality threat model; file deletion does not promise secure erasure from storage media or backups.

Unlock is process-local and does not write the file. Derive one key for the store on unlock and retain only that key until `lock()`; do not retain the passphrase. `ProjectStore` owns a fixed 32-byte key buffer, is non-copyable/non-movable, and wipes that buffer with `sodium_memzero` on lock and destruction. Unlocking a missing file prepares a new salt/key in memory; the first successful write atomically commits the new envelope and verifier. Empty passphrases are rejected. The app owns prompting and calls `lock()` on manual lock and app exit. A launch boundary must resolve an instance from `listUnlocked()` or otherwise obtain its complete saved environment before starting; if locked and that instance's summary indicator is true, return `VaultLocked`, never pass a redacted `Project` to `Session`. Instances whose indicator is false may launch while locked. Running processes retain their already-created environment when the store locks.

`StoreError` retains `cause` and optional `backup`; messages/UI must not include passphrases, values, or serialized payloads. An invalid verifier or AEAD tag returns the generic `VaultAuthenticationFailed`; it cannot reliably distinguish a wrong passphrase from tampered ciphertext, and must not claim otherwise. Authentication failure causes no backup, repair, or write. Malformed JSON/schema is `CorruptFile`; a recognized but unsupported `schemaVersion` is `UnsupportedVersion`; filesystem failures remain `Io`. Only corrupt/unsupported input may be copied to an opaque backup, and returning that error never overwrites the source. Backup-copy failure is reported as `Io` with source untouched. Backups preserve ciphertext exactly. No authentication failure triggers recovery.

## On-disk envelope and cryptographic boundary

Versioned UTF-8 JSON envelope: top-level literal `schemaVersion`, `vault`, and `projects`. Project and instance metadata (IDs, names, paths, stack, command, flags, URL, timestamps) remains readable. Each instance with a non-empty environment map has one authenticated ciphertext record; no record means no saved overrides, avoiding ambiguity between empty and redacted maps. `ProjectSummary::hasSavedOverrides` has one boolean per instance ID, derived from record presence.

The vault stores one random 16-byte KDF salt and fixed policy identifiers: Argon2id13, `opslimit=2`, `memlimit=67,108,864` bytes (64 MiB), and 32-byte output. These equal libsodium's documented interactive Argon2id parameters and the constants in the selected release. Accept only these exact version-1 values before derivation; reject any other value without attempting KDF. Changing policy requires a versioned migration decision, not attacker-controlled per-file costs. The vault verifier is an AEAD-authenticated fixed marker with its own fresh nonce and distinct purpose string as associated data. For each non-empty instance environment, encrypt the complete map with XChaCha20-Poly1305-IETF, a fresh random nonce, and associated data containing schema version, project ID, instance ID, and a distinct environment purpose string. Separate purpose strings prevent verifier/environment cross-use. The verifier is present even if no instance currently has overrides, so an empty vault can authenticate. Never serialize plaintext environment values, passphrase, or derived key; clear key and temporary plaintext buffers on lock/failure where practical.

Serialize filesystem paths as UTF-8 and reconstruct with `std::filesystem::u8path`, so saved projects round-trip when the app-data file moves between machines with different Windows usernames/drive roots, provided each referenced project path itself is valid on the destination. Do not serialize machine-specific absolute app-data paths as project identity.

Threat boundary: protects saved environment override values at rest from someone who can read/copy the file but does not know the passphrase. It does not conceal metadata, protect values while unlocked/from process memory or the launched child, prevent offline passphrase guessing, secure the user account/device, or protect plaintext `.env` files. There is no recovery path.

## Dependency recommendation

Approved dependency: official libsodium `1.0.22-stable` MSVC archive, `https://download.libsodium.org/libsodium/releases/libsodium-1.0.22-stable-msvc.zip`. SHA-256 measured from that archive: `e5c4112f60cf993d1dab5216e5bed5e20dc1e561041be98c57a260d6e67521d1` (local verification; upstream also publishes `.minisig`, not verified here). Archive inspection confirmed headers at `libsodium/include`, x64 MSVC v143 dynamic import library and DLL at `libsodium/x64/{Debug,Release}/v143/dynamic/`. Official docs state prebuilt MSVC libraries use `/MT`; therefore use the dynamic import library/DLL in both configurations, not the prebuilt static `.lib`, avoiding mixing its static CRT with StackPad's runtime. Runtime names are `libsodium.lib` and `libsodium.dll`; use matching Debug/Release paths. This choice requires packaging the matching DLL later. `sodium_init()` is required during implementation. There is no official CMake target in this archive; implementation must link the verified import library privately without exposing sodium headers in public interfaces. No archive was added to the repository.

Primary sources: [official release index](https://download.libsodium.org/libsodium/releases/), [official installation documentation](https://doc.libsodium.org/installation), and [official password-hashing documentation](https://doc.libsodium.org/password_hashing/default_phf). The 1.0.22 stable archive was inspected read-only from the approved temp directory; archive header confirmed Argon2id interactive constants `2` and `67108864`, and archive layout above.

## Persistence and tests

Phase sequencing: task 7.1 implements serialization plus the minimal persistence vertical slice needed to prove encrypted round-trip (unlock/initialize, add, list, listUnlocked); task 7.2 completes CRUD and locked metadata operations. Tasks 7.3–7.5 then cover corruption, atomicity, and independent same-folder instances. First write after successful unlock creates the directory/file, salt, verifier, and any ciphertext in one atomic commit; failure leaves no partially initialized store. Every mutation serializes a complete envelope to a uniquely named temp file in the same directory, flushes/closes it, then replaces the destination with the platform’s atomic replacement primitive; never truncate the destination first. Ensure directory creation and cleanup errors are reported. Do not expose a public test seam solely for replacement failures: test through the filesystem where feasible, otherwise use a private/internal implementation seam.

Compact acceptance checks: schema uses `schemaVersion`; metadata lists while locked; per-instance indicator gates launch; redacted edits/adds preserve existing ciphertext or reject; explicit remove works without masquerading as update; unlock derives once and retains no passphrase; verifier/auth failures do not write or recover; corrupt/unsupported backup remains opaque; failed atomic write preserves prior file; temp file contains no plaintext; another machine with the same passphrase can decrypt.

## Approval requested

Gate decisions approved: frozen API in `core/include/stackpad/store.hpp`; locked metadata additions/edits and explicit removal semantics; generic authentication-failure and backup/recovery rules; libsodium 1.0.22-stable dynamic MSVC x64/v143 integration; fixed Argon2id13 policy 2 ops/64 MiB. Build-system wiring, dependency acquisition, DLL packaging, implementation, and tests remain for the planned tasks and require no additional interface change.
