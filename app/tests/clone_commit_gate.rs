use stackpad_app::CloneCommitGate;

#[test]
fn accepted_cancel_prevents_commit_claim() {
    let gate = CloneCommitGate::default();

    assert!(gate.cancel());
    assert!(!gate.claim_commit(), "cancelled operation must not publish");
}

#[test]
fn commit_claim_makes_cancel_too_late() {
    let gate = CloneCommitGate::default();

    assert!(gate.claim_commit());
    assert!(!gate.cancel(), "claimed commit must reject cancellation");
}
