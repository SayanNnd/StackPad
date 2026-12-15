use std::{
    mem::{offset_of, size_of},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpStream},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};

use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, WAIT_TIMEOUT},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
        MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
};

use super::{TcpOwnerRow, established_peer_pid, verify_peer};

pub(super) fn owner_from_table(
    bytes: &[u8],
    origin: SocketAddrV4,
    client: SocketAddrV4,
) -> Option<u32> {
    const ROW_SIZE: usize = 24;
    const _: () = assert!(size_of::<MIB_TCPROW_OWNER_PID>() == ROW_SIZE);

    let rows_offset = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let count_bytes = bytes.get(..size_of::<u32>())?;
    let count = u32::from_ne_bytes(count_bytes.try_into().ok()?) as usize;
    let end = rows_offset.checked_add(count.checked_mul(ROW_SIZE)?)?;
    let (rows, []) = bytes.get(rows_offset..end)?.as_chunks::<ROW_SIZE>() else {
        return None;
    };
    let rows = rows.iter().map(|row| {
        let bytes_at = |offset: usize| {
            [
                row[offset],
                row[offset + 1],
                row[offset + 2],
                row[offset + 3],
            ]
        };
        // Addresses and the first two bytes of each port DWORD are in network order.
        let port_at = |offset: usize| u16::from_be_bytes([row[offset], row[offset + 1]]);
        TcpOwnerRow {
            local: SocketAddrV4::new(Ipv4Addr::from(bytes_at(4)), port_at(8)),
            remote: SocketAddrV4::new(Ipv4Addr::from(bytes_at(12)), port_at(16)),
            state: u32::from_ne_bytes(bytes_at(0)),
            pid: u32::from_ne_bytes(bytes_at(20)),
        }
    });
    established_peer_pid(rows, origin, client)
}

pub(in crate::sharing) fn verify_connected_origin(
    stream: &TcpStream,
    origin: impl Into<SocketAddr>,
    belongs: &dyn Fn(u32) -> bool,
) -> Option<OwnedHandle> {
    let origin = origin.into();
    let owner: Box<dyn FnMut() -> Option<u32>> =
        match (origin, stream.peer_addr().ok()?, stream.local_addr().ok()?) {
            (SocketAddr::V4(origin), SocketAddr::V4(peer), SocketAddr::V4(client))
                if peer == origin
                    && origin.ip() == &Ipv4Addr::LOCALHOST
                    && client.ip().is_loopback() =>
            {
                Box::new(move || query_owner(origin, client))
            }
            (SocketAddr::V6(origin), SocketAddr::V6(peer), SocketAddr::V6(client))
                if origin.ip() == &Ipv6Addr::LOCALHOST
                    && origin.scope_id() == 0
                    && peer.ip() == origin.ip()
                    && peer.port() == origin.port()
                    && peer.scope_id() == origin.scope_id()
                    && client.ip().is_loopback() =>
            {
                Box::new(move || query_v6_owner(origin, client))
            }
            _ => return None,
        };
    verify_peer(
        owner,
        |pid| {
            // SAFETY: OpenProcess receives a nonzero PID and requests only query/synchronize access.
            let handle = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            if handle.is_null() {
                None
            } else {
                // SAFETY: successful OpenProcess returns a uniquely owned kernel handle.
                Some(unsafe { OwnedHandle::from_raw_handle(handle.cast()) })
            }
        },
        belongs,
        |handle| {
            // SAFETY: handle is a live handle returned by OpenProcess.
            unsafe { WaitForSingleObject(handle.as_raw_handle().cast(), 0) == WAIT_TIMEOUT }
        },
    )
}

fn query_owner(origin: SocketAddrV4, client: SocketAddrV4) -> Option<u32> {
    query_table(origin, client, AF_INET as u32, owner_from_table)
}

pub(super) fn owner_from_v6_table(
    bytes: &[u8],
    origin: SocketAddrV6,
    client: SocketAddrV6,
) -> Option<u32> {
    const ROW_SIZE: usize = 56;
    const _: () = assert!(size_of::<MIB_TCP6ROW_OWNER_PID>() == ROW_SIZE);
    let rows_offset = offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
    let count = u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let end = rows_offset.checked_add(count.checked_mul(ROW_SIZE)?)?;
    let (rows, []) = bytes.get(rows_offset..end)?.as_chunks::<ROW_SIZE>() else {
        return None;
    };
    let rows = rows.iter().map(|row| {
        let address = |offset| -> Option<Ipv6Addr> {
            Some(Ipv6Addr::from(
                <[u8; 16]>::try_from(&row[offset..offset + 16]).ok()?,
            ))
        };
        let scope = |offset| -> Option<u32> {
            Some(u32::from_be_bytes(row[offset..offset + 4].try_into().ok()?))
        };
        let port = |offset| u16::from_be_bytes([row[offset], row[offset + 1]]);
        Some(TcpOwnerRow {
            local: SocketAddrV6::new(address(0)?, port(20), 0, scope(16)?),
            remote: SocketAddrV6::new(address(24)?, port(44), 0, scope(40)?),
            state: u32::from_ne_bytes(row[48..52].try_into().ok()?),
            pid: u32::from_ne_bytes(row[52..56].try_into().ok()?),
        })
    });
    established_peer_pid(rows.collect::<Option<Vec<_>>>()?, origin, client)
}

fn query_v6_owner(origin: SocketAddrV6, client: SocketAddrV6) -> Option<u32> {
    query_table(origin, client, AF_INET6 as u32, owner_from_v6_table)
}

fn query_table<A>(
    origin: A,
    client: A,
    family: u32,
    parse: fn(&[u8], A, A) -> Option<u32>,
) -> Option<u32> {
    const MAX_TABLE_BYTES: usize = 8 * 1024 * 1024;
    let mut capacity = 4096usize;
    for _ in 0..3 {
        if capacity > MAX_TABLE_BYTES {
            return None;
        }
        let mut buffer = vec![0_u32; capacity.div_ceil(size_of::<u32>())];
        let buffer_bytes = buffer.len().checked_mul(size_of::<u32>())?;
        let mut size = u32::try_from(capacity).ok()?;
        // SAFETY: DWORD vector is aligned and writable; size is bounded by its allocation, and constants select the table.
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut size,
                0,
                family,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if status == 0 {
            if size as usize > capacity || size as usize > buffer_bytes {
                return None;
            }
            // SAFETY: u32 storage is initialized and the bounded length is within its allocation.
            let bytes =
                unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size as usize) };
            return parse(bytes, origin, client);
        }
        if status != ERROR_INSUFFICIENT_BUFFER || size as usize <= capacity {
            return None;
        }
        capacity = size as usize;
    }
    None
}

#[cfg(test)]
#[path = "../../../tests/support/share_windows_peer_cases.rs"]
mod tests;
