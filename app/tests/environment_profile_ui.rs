#[test]
fn environment_profile_selectors_offer_no_legacy_option_and_expose_instance_migration() {
    let html = include_str!("../ui/index.html");
    let source = include_str!("../ui/src/main.ts");

    assert!(
        !source.contains("Legacy instance overrides")
            && !source.contains("Legacy overrides")
            && !html.contains("Migrate legacy overrides"),
        "desktop profile selection and migration UI must not present Legacy as a profile option"
    );
    assert!(
        source.contains("instance_environment_legacy_migrate"),
        "the frontend must provide the explicit per-instance encrypted migration action"
    );
}
