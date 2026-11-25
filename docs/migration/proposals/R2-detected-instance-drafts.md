# R2 proposal: ID-free detection drafts

Status: approved by maintainer; implementation pending.

## Change

R1 freezes `Detector::suggest_instances` as returning `Vec<Instance>`, but `Instance` requires a nonempty `InstanceId`. R1 also says suggestions are drafts and the caller assigns IDs. Return an ID-free draft instead:

```rust
// model
pub struct DetectedInstanceDraft {
    pub name: String,
    pub working_dir: PathBuf,
    pub stack: DetectedStack,
    pub command: Command,
}

// detect
impl Detector {
    pub fn suggest_instances(
        &self,
        root: &Path,
    ) -> Result<Vec<DetectedInstanceDraft>, DetectError>;
}
```

The caller converts each draft to a final `Instance`, assigning its `InstanceId` and initializing `flags` and `environment` empty and `manual_url` to `None`. Drafts represent runnable suggestions, so `command` remains required.

## Rationale and impact

An ID-free type makes the draft/final-instance boundary explicit and removes the need to invent IDs during discovery. This changes the public Rust interface frozen by R1; approval is required before R2 implementation. No C++ interface changes. R1 behavior for unreadable paths remains `DetectError::Io`, despite legacy C++ returning Unknown. No dependencies added.
