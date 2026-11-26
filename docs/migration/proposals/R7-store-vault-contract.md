# R7.1: Rust store/vault contract

Status: approved at R7.2. This contract covers schema-1 storage and vault compatibility only. CLI and UI changes are outside R7. The locked Rust 1.90 build and synthetic compatibility vectors remain implementation gates.

## Contract

Keep the R1 signatures unchanged:

```rust
pub struct ProjectSummary {
    pub project: Project, // every Instance.environment is empty
    pub has_saved_overrides: BTreeMap<InstanceId, bool>,
}
pub struct ProjectStore { /* path, fixed key and pending salt; no Clone */ }
pub enum StoreError { /* see taxonomy below */ }

impl ProjectStore {
    pub fn open(path: PathBuf) -> Self;
    pub fn is_unlocked(&self) -> bool;
    pub fn unlock(&mut self, passphrase: &str) -> Result<(), StoreError>;
    pub fn lock(&mut self);
    pub fn list(&self) -> Result<Vec<ProjectSummary>, StoreError>;
    pub fn list_unlocked(&self) -> Result<Vec<Project>, StoreError>;
    pub fn add(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn add_metadata(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn add_instance_metadata(&mut self, project: &ProjectId, instance: &Instance)
        -> Result<(), StoreError>;
    pub fn update(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn update_metadata(&mut self, project: &Project) -> Result<(), StoreError>;
    pub fn remove(&mut self, project: &ProjectId) -> Result<(), StoreError>;
}
```

Change only two `StoreError` variants: `CorruptFile { backup: Option<PathBuf> }` and `UnsupportedVersion { backup: PathBuf }`. A structural load failure has a backup; corruption discovered later while opening a vault or decoding authenticated plaintext may have none, matching the legacy distinction. Keep `Io(std::io::Error)` and all other variants unchanged. Distinguish verifier/tag failures (`VaultAuthenticationFailed`) from KDF or entropy-provider failures (`CryptoFailure`). Diagnostics must not include payloads, passphrases, environment values, or serialized contents.

`unlock(&str)` clears prior unlocked state before attempting authentication. Borrow the passphrase for the call and reject empty input. Store is not `Clone`; keep the fixed `[u8; 32]` derived key, `[u8; 16]` salt, and initialization state without retaining a passphrase or plaintext. Wipe owned temporary plaintext, KDF working memory, and temporary key buffers on success and error, and clear retained key/salt on lock or drop. Do not promise erasure of caller-owned `Project`/`String` values or compiler/runtime copies.

## Schema-1 compatibility

Preserve the existing JSON envelope exactly: top-level `schemaVersion`, `vault`, `projects`; each project has `metadata` and `environments`; metadata fields and enum integer mapping match `legacy-cpp/core/src/store.cpp`. Environment records are absent for empty maps and otherwise `{nonce,ciphertext}` hex strings. Paths serialize as UTF-8; instance order and stable IDs are preserved. `lastRun` retains the legacy epoch-seconds representation.

Vault parameters are fixed and validated before KDF: `algorithm="argon2id13"`, ops limit 2, memory 67,108,864 bytes, 16-byte random salt, 32-byte key. Verifier uses the existing marker and verifier AAD. Environment encryption uses XChaCha20-Poly1305-IETF, 24-byte nonce, ciphertext including 16-byte tag, lowercase hex. AAD is byte-exact `StackPad\0environment\0v1\0` then each UTF-8 project and instance ID prefixed by its 8-byte big-endian byte length. Do not alter KDF, verifier, AAD, nonce/tag layout, or metadata JSON for Rust convenience.

Readable locked summaries redact all environments and derive one saved-overrides boolean per instance from ciphertext-record presence. Full reads/writes require unlock. `add_metadata` and `add_instance_metadata` accept only empty environment maps; metadata updates may not change project/instance IDs or membership and must preserve every associated ciphertext record byte-for-byte. Explicit `remove` may run locked and is the only metadata operation that intentionally deletes ciphertext. No-op unlock, wrong passphrase, authentication failure, corruption, unsupported schema, and rejected mutation do not rewrite the source.

On a missing file or null vault, unlock prepares salt/key in memory; it does not create or rewrite the file. First successful full write commits vault verifier and project data together. A metadata-only write must not initialize a null vault. Existing environment records are not decrypted or re-encrypted during metadata writes. Structural load errors and unsupported schemas require a unique byte-for-byte backup, then return the typed error. Backup failure returns an I/O error and leaves the source untouched. Authentication failure never creates a backup or repairs data.

Every mutation serializes the new envelope, enforces legacy input/output limits, creates a unique temp in the same directory with create-new semantics, writes and syncs it, closes it, then replaces the destination with `std::fs::rename`. Never truncate the destination. On failure before replacement, remove the temp where possible and preserve original bytes. Temp files contain encrypted records only. Rust 1.90 [documents](https://doc.rust-lang.org/1.90.0/std/fs/fn.rename.html) replacement via `MoveFileExW` with a Windows fallback; no new Win32 feature is needed. Test replacement and failure on Windows. Atomic replacement does not guarantee power-loss durability or serialize two independent C++/Rust writers; use one writer during coexistence.

## Dependencies and gate

Retain `serde_json = "1"` (currently 1.0.154); no direct `serde` or derive dependency is proposed. Keep `windows-sys` unchanged.

Proposed exact direct pins; disable default features for all four:

| Crate | Features and use | Registry `rust-version` |
|---|---|---|
| [argon2 =0.5.3](https://index.crates.io/ar/go/argon2) | `zeroize`; Argon2id v1.3, 65,536 KiB, 2 iterations, 1 lane, 32 bytes; supply a heap working buffer and wipe it | 1.65 |
| [chacha20poly1305 =0.10.1](https://index.crates.io/ch/ac/chacha20poly1305) | `alloc`; XChaCha20-Poly1305 with a 24-byte nonce and explicit OS entropy | Unspecified |
| [getrandom =0.3.4](https://index.crates.io/ge/tr/getrandom) | None; `fill` for salts and nonces | 1.63 |
| [zeroize =1.8.2](https://index.crates.io/ze/ro/zeroize) | `alloc`; wipe owned scratch buffers and retained keys | 1.60 |

The registry lists all four releases as non-yanked. After approval, verify the exact resolved dependency graph by compiling the locked workspace on Rust 1.90 before adopting the crypto implementation. Only the current stable toolchain was available during proposal drafting. Stop if the resolved graph fails the MSRV or compatibility gate.

## Compatibility evidence and test gate

Use only synthetic fixed data; never read real app-data/vault files or request/display passphrases. Before any Rust write implementation is approved, establish this sequence:

1. Generate a fixed synthetic schema-1 fixture with the legacy libsodium primitives and schema layout, without modifying frozen legacy sources. Record expected JSON, KDF output, verifier bytes, nonce/ciphertext, and AAD as test assets. Use fixed inputs only in test tooling.
2. Independently verify the fixture with the legacy reader and Rust read path. Assert metadata, locked indicators, and decrypted synthetic values.
3. Create a Rust-produced synthetic output with deterministic test-only entropy injection kept private to tests. Verify legacy C++ can read it and compare KDF/verifier/AAD/AEAD intermediates against fixed vectors. No production deterministic RNG or public test seam.
4. Only after both directions match, enable Rust writes. Assert C++ can read Rust output; Rust can read C++ output; failed unlock/tamper/schema/corrupt paths preserve source bytes; metadata edits preserve ciphertext bytes; atomic failure preserves prior file and leaves no plaintext temp.
5. Run the same vectors and failure gates again after any crypto/serialization dependency or format change. Any mismatch stops R7 before CRUD/write rollout; do not “fix” vectors by changing schema-1 semantics.

R7.3–R7.6 acceptance remains as in the migration plan: metadata round-trip, CRUD, corruption/unsupported-version and wrong-passphrase no-rewrite, atomic writes, and multi-instance settings. Test synthetic data only; assert secret-like values are absent from errors and on-disk JSON.

## Risks and maintainer decisions required

- Approve the exact direct pins and features, subject to the locked Rust 1.90 build and fixed vectors. Keep R1 method signatures and approve only the two backup-related public error changes.
- Rust zeroization cannot guarantee erasure of caller strings, allocator copies, or serde internals; contract is best-effort owned-buffer clearing, not forensic memory erasure.
- JSON reserialization can reorder object keys or change whitespace. Compatibility is semantic except opaque ciphertext records, which metadata-only writes must preserve exactly; full writes may produce fresh randomized ciphertext.
- Windows replacement and cleanup failure need tests. Check sequential coexistence in both directions; parallel cross-binary writers are outside the parity claim.
- Legacy implementation's plaintext JSON serialization and some exceptional paths may leave transient copies; Rust must avoid broad copies and ensure owned temporary buffers are zeroized without promising impossible allocator guarantees.
