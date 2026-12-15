use std::net::SocketAddrV4;

#[cfg(windows)]
pub(super) mod windows;

const TCP_STATE_ESTABLISHED: u32 = 5;

pub(crate) struct TcpOwnerRow<A = SocketAddrV4> {
    /// Already-decoded local address.
    pub(crate) local: A,
    /// Already-decoded remote address.
    pub(crate) remote: A,
    pub(crate) state: u32,
    pub(crate) pid: u32,
}

#[cfg(test)]
#[path = "../../tests/support/share_peer_cases.rs"]
mod tests;

pub(crate) fn established_peer_pid<A: Eq>(
    rows: impl IntoIterator<Item = TcpOwnerRow<A>>,
    origin: A,
    relay_local: A,
) -> Option<u32> {
    let mut matches = rows
        .into_iter()
        .filter(|row| row.local == origin && row.remote == relay_local);
    let row = matches.next()?;
    if row.state != TCP_STATE_ESTABLISHED || row.pid == 0 || matches.next().is_some() {
        return None;
    }
    Some(row.pid)
}

/// Pins the verified peer, or fails closed.
pub(crate) fn verify_peer<T>(
    mut owner: impl FnMut() -> Option<u32>,
    pin: impl FnOnce(u32) -> Option<T>,
    belongs: impl FnOnce(u32) -> bool,
    alive: impl FnOnce(&T) -> bool,
) -> Option<T> {
    let pid = owner()?;
    if pid == 0 {
        return None;
    }
    let pinned = pin(pid)?;
    let member = belongs(pid);
    if !member {
        return None;
    }
    let current_owner = owner();
    if current_owner != Some(pid) || !alive(&pinned) {
        return None;
    }
    Some(pinned)
}
