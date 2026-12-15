use super::{SetupError, launch_args, launch_environment};
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

#[cfg(windows)]
const CONFIG: &str = r"C:\StackPad Share\cloudflared.yml";
#[cfg(not(windows))]
const CONFIG: &str = "/StackPad Share/cloudflared.yml";
#[cfg(windows)]
const SYSTEM_ROOT: &str = r"C:\Test Windows";
#[cfg(not(windows))]
const SYSTEM_ROOT: &str = "/Test Windows";
#[cfg(windows)]
const WORKSPACE: &str = r"D:\StackPad Share";
#[cfg(not(windows))]
const WORKSPACE: &str = "/StackPad Share";

const ORIGIN: &str = "127.0.0.1:5173";
const RELAY: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 49152);

#[test]
fn launch_args_pins_config_relay_metrics_and_origin_host() {
    assert_eq!(
        launch_args(Path::new(CONFIG), ORIGIN, RELAY).expect("valid launch inputs"),
        [
            "tunnel",
            "--config",
            CONFIG,
            "--url",
            "http://127.0.0.1:49152",
            "--metrics",
            "127.0.0.1:0",
            "--no-autoupdate",
            "--http-host-header",
            ORIGIN,
        ]
    );
}

#[test]
fn launch_args_rejects_relative_and_nul_config_paths() {
    for config in [
        Path::new(""),
        Path::new("cloudflared.yml"),
        Path::new(&format!("{CONFIG}\0")),
    ] {
        assert_eq!(
            launch_args(config, ORIGIN, RELAY),
            Err(SetupError::InvalidConfig)
        );
    }
}

#[test]
fn launch_args_requires_distinct_literal_ipv4_loopback_endpoints_with_nonzero_ports() {
    for (origin, relay) in [
        ("127.0.0.2:3000", RELAY),
        (ORIGIN, SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 2), 3000)),
        ("192.0.2.1:3000", RELAY),
        (ORIGIN, SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 3000)),
        ("0.0.0.0:3000", RELAY),
        (ORIGIN, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 3000)),
        ("127.0.0.1:0", RELAY),
        (ORIGIN, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
        (ORIGIN, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 5173)),
    ] {
        assert_eq!(
            launch_args(Path::new(CONFIG), origin, relay),
            Err(SetupError::InvalidOrigin),
            "origin={origin}, relay={relay}"
        );
    }
}

#[test]
fn launch_environment_contains_only_explicit_system_root_and_workspace_entries() {
    let expected = BTreeMap::from([
        ("SystemRoot".to_owned(), SYSTEM_ROOT.to_owned()),
        ("WINDIR".to_owned(), SYSTEM_ROOT.to_owned()),
        ("HOME".to_owned(), WORKSPACE.to_owned()),
        ("USERPROFILE".to_owned(), WORKSPACE.to_owned()),
        ("APPDATA".to_owned(), WORKSPACE.to_owned()),
        ("LOCALAPPDATA".to_owned(), WORKSPACE.to_owned()),
        ("TEMP".to_owned(), WORKSPACE.to_owned()),
        ("TMP".to_owned(), WORKSPACE.to_owned()),
    ]);
    assert_eq!(
        launch_environment(Path::new(SYSTEM_ROOT), Path::new(WORKSPACE)),
        Ok(expected)
    );
}

#[test]
fn launch_environment_rejects_relative_and_nul_paths_in_either_input() {
    for (system_root, workspace) in [
        ("Windows".to_owned(), WORKSPACE.to_owned()),
        (SYSTEM_ROOT.to_owned(), "StackPad Share".to_owned()),
        (format!("{SYSTEM_ROOT}\0"), WORKSPACE.to_owned()),
        (SYSTEM_ROOT.to_owned(), format!("{WORKSPACE}\0")),
    ] {
        assert_eq!(
            launch_environment(Path::new(&system_root), Path::new(&workspace)),
            Err(SetupError::InvalidConfig)
        );
    }
}
