use std::path::PathBuf;

use stackpad_app::{GitHubClonePlan, plan_github_clone};

fn plan(input: &str, destination_name: &str) -> GitHubClonePlan {
    plan_github_clone(input, destination_name).expect("valid GitHub clone input")
}

#[test]
fn plans_github_https_repository_and_branch_link() {
    assert_eq!(
        plan("https://github.com/acme/widget", "widget"),
        GitHubClonePlan {
            repository: "https://github.com/acme/widget.git".into(),
            branch: None,
            destination_name: "widget".into(),
        }
    );
    assert_eq!(
        plan(
            "https://github.com/acme/widget/tree/feature%2Ffast",
            "my-widget"
        ),
        GitHubClonePlan {
            repository: "https://github.com/acme/widget.git".into(),
            branch: Some("feature/fast".into()),
            destination_name: "my-widget".into(),
        }
    );
}

#[test]
fn plans_github_ssh_and_scp_repository_forms() {
    for input in [
        "ssh://git@github.com/acme/widget.git",
        "git@github.com:acme/widget.git",
    ] {
        assert_eq!(
            plan(input, "widget").repository,
            "git@github.com:acme/widget.git"
        );
    }
}

#[test]
fn rejects_non_github_or_ambiguous_urls_and_git_options() {
    for input in [
        "http://github.com/acme/widget",
        "https://evil.example/acme/widget",
        "https://github.com.evil.example/acme/widget",
        "https://user:pass@github.com/acme/widget",
        "https://github.com/acme/widget?tab=readme",
        "https://github.com/acme/widget#readme",
        "https://github.com/acme/widget/tree/main/extra",
        "https://github.com/acme/widget/tree/feature/fast",
        "https://github.com/acme/widget/tree/",
        "https://github.com/acme/widget/tree/feature..fast",
        "https://github.com/acme/widget/tree/.feature",
        "https://github.com/acme/widget/tree/feature.lock",
        "https://github.com/acme/widget/tree/feature.",
        "https://github.com/acme/widget.git --upload-pack=evil",
        "-oProxyCommand=evil",
        "C:\\repos\\widget",
        "../widget",
    ] {
        assert!(
            plan_github_clone(input, "widget").is_err(),
            "accepted untrusted or ambiguous input: {input:?}"
        );
    }
}

#[test]
fn rejects_ssh_credentials_and_non_github_hosts() {
    for input in [
        "ssh://attacker@github.com/acme/widget",
        "ssh://git@github.com.evil.example/acme/widget",
        "git@evil.example:acme/widget",
        "git@github.com:../widget",
        "ssh://git@github.com/acme/widget?tab=readme",
        "ssh://git@github.com/acme/widget#readme",
        "ssh://git@github.com:2222/acme/widget",
        r"ssh://git@github.com\acme\widget",
    ] {
        assert!(
            plan_github_clone(input, "widget").is_err(),
            "accepted unsafe SSH input: {input:?}"
        );
    }
}

#[test]
fn rejects_unsafe_windows_single_component_destinations() {
    for name in [
        "",
        ".",
        "..",
        "../widget",
        "nested\\widget",
        "nested/widget",
        "C:\\widget",
        "CON",
        "nul.txt",
        "COM1",
        "LPT9.log",
        "COM¹",
        "COM².txt",
        "COM³.log",
        "LPT¹",
        "LPT².txt",
        "LPT³.log",
        "CON .txt",
        "NUL .log",
        "widget.",
        "widget ",
        "widget?",
        "widget*",
        "widget:",
    ] {
        assert!(
            plan_github_clone("https://github.com/acme/widget", name).is_err(),
            "accepted unsafe destination name: {name:?}"
        );
    }
    assert_eq!(
        plan("https://github.com/acme/widget", "widget-2").destination_name,
        "widget-2"
    );
}

#[test]
fn destination_is_a_name_not_a_path_and_plan_has_no_parent_default() {
    let result = plan("https://github.com/acme/widget", "widget");

    assert_eq!(
        PathBuf::from(&result.destination_name).components().count(),
        1
    );
    // Parent-folder selection/default and filesystem conflict checks belong to
    // the later UI/worker slices, not this offline input-planning contract.
    assert_eq!(result.destination_name, "widget");
}
