use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};

use super::{owner_from_table, owner_from_v6_table};

const ROW_SIZE: usize = 24;
const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;

fn socket(ip: [u8; 4], port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::from(ip), port)
}

fn row(state: u32, local: SocketAddrV4, remote: SocketAddrV4, pid: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(ROW_SIZE);
    bytes.extend_from_slice(&state.to_ne_bytes());
    bytes.extend_from_slice(&u32::from(*local.ip()).to_be_bytes());
    bytes.extend_from_slice(&local.port().to_be_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&u32::from(*remote.ip()).to_be_bytes());
    bytes.extend_from_slice(&remote.port().to_be_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&pid.to_ne_bytes());
    bytes
}

fn table(rows: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = (rows.len() as u32).to_ne_bytes().to_vec();
    for row in rows {
        bytes.extend_from_slice(row);
    }
    bytes
}

#[test]
fn finds_exact_server_row_using_reversed_client_tuple() {
    let origin = socket([127, 0, 0, 1], 3000);
    let client = socket([127, 0, 0, 1], 49152);
    let bytes = table(&[
        row(ESTABLISHED, socket([10, 0, 0, 2], 4000), client, 31),
        row(ESTABLISHED, origin, client, 42),
        row(LISTEN, origin, socket([0, 0, 0, 0], 0), 43),
    ]);
    assert_eq!(&bytes[36..40], &[0x0b, 0xb8, 0, 0]);
    assert_eq!(owner_from_table(&bytes, origin, client), Some(42));
}

#[test]
fn rejects_client_only_tuple() {
    let origin = socket([127, 0, 0, 1], 3000);
    let client = socket([127, 0, 0, 1], 49152);
    let bytes = table(&[row(ESTABLISHED, client, origin, 42)]);
    assert_eq!(owner_from_table(&bytes, origin, client), None);
}

#[test]
fn rejects_zero_or_contradictory_pid() {
    let origin = socket([127, 0, 0, 1], 3000);
    let client = socket([127, 0, 0, 1], 49152);
    assert_eq!(
        owner_from_table(
            &table(&[row(ESTABLISHED, origin, client, 0)]),
            origin,
            client
        ),
        None
    );
    let bytes = table(&[
        row(ESTABLISHED, origin, client, 42),
        row(ESTABLISHED, origin, client, 43),
    ]);
    assert_eq!(owner_from_table(&bytes, origin, client), None);
}

#[test]
fn rejects_truncated_header_and_table() {
    let origin = socket([127, 0, 0, 1], 3000);
    let client = socket([127, 0, 0, 1], 49152);
    assert_eq!(owner_from_table(&[1, 0, 0], origin, client), None);
    let mut bytes = 1_u32.to_ne_bytes().to_vec();
    bytes.extend_from_slice(&row(ESTABLISHED, origin, client, 42)[..ROW_SIZE - 1]);
    assert_eq!(owner_from_table(&bytes, origin, client), None);
}

#[test]
fn rejects_forged_count_without_allocating() {
    let origin = socket([127, 0, 0, 1], 3000);
    let client = socket([127, 0, 0, 1], 49152);
    assert_eq!(
        owner_from_table(&u32::MAX.to_ne_bytes(), origin, client),
        None
    );
}

#[test]
fn decodes_network_order_v6_scopes_for_exact_tuple_matching() {
    const ROW_SIZE: usize = 56;
    let origin = SocketAddrV6::new(Ipv6Addr::LOCALHOST, 3000, 0, 0x0102_0304);
    let client = SocketAddrV6::new(Ipv6Addr::LOCALHOST, 49152, 0, 0x0506_0708);
    let mut row = Vec::with_capacity(ROW_SIZE);
    row.extend_from_slice(&origin.ip().octets());
    row.extend_from_slice(&origin.scope_id().to_be_bytes());
    row.extend_from_slice(&origin.port().to_be_bytes());
    row.extend_from_slice(&[0, 0]);
    row.extend_from_slice(&client.ip().octets());
    row.extend_from_slice(&client.scope_id().to_be_bytes());
    row.extend_from_slice(&client.port().to_be_bytes());
    row.extend_from_slice(&[0, 0]);
    row.extend_from_slice(&ESTABLISHED.to_ne_bytes());
    row.extend_from_slice(&42_u32.to_ne_bytes());
    assert_eq!(row.len(), ROW_SIZE);

    let mut bytes = 1_u32.to_ne_bytes().to_vec();
    bytes.extend_from_slice(&row);
    assert_eq!(owner_from_v6_table(&bytes, origin, client), Some(42));

    let mismatched_origin = SocketAddrV6::new(*origin.ip(), origin.port(), 0, 0x0403_0201);
    assert_eq!(owner_from_v6_table(&bytes, mismatched_origin, client), None);
}
