use super::{IpAddr, MAX_ADDRESS_RECORDS, TunnelFailure, verify_public_addresses};
use crate::sharing::public_preview_url;
use std::{
    mem::size_of,
    net::{Ipv4Addr, Ipv6Addr},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{DNS_ERROR_RCODE_NAME_ERROR, DNS_INFO_NO_RECORDS, ERROR_SUCCESS},
    NetworkManagement::{
        Dns::{
            DNS_A_DATA, DNS_AAAA_DATA, DNS_QUERY_NO_HOSTS_FILE, DNS_QUERY_NO_LOCAL_NAME,
            DNS_QUERY_NO_MULTICAST, DNS_QUERY_NO_NETBT, DNS_QUERY_TREAT_AS_FQDN,
            DNS_QUERY_WIRE_ONLY, DNS_RECORDA, DNS_RECORDW, DNS_TYPE_A, DNS_TYPE_AAAA, DnsFree,
            DnsFreeRecordList, DnsQuery_W, DnsSectionAnswer,
        },
        IpHelper::{
            FreeMibTable, GetUnicastIpAddressTable, MIB_UNICASTIPADDRESS_ROW,
            MIB_UNICASTIPADDRESS_TABLE,
        },
    },
    Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC},
};

const QUERY_FLAGS: u32 = DNS_QUERY_WIRE_ONLY
    | DNS_QUERY_TREAT_AS_FQDN
    | DNS_QUERY_NO_LOCAL_NAME
    | DNS_QUERY_NO_HOSTS_FILE
    | DNS_QUERY_NO_NETBT
    | DNS_QUERY_NO_MULTICAST;
const MAX_DNS_RECORDS: usize = 128;
const MAX_LOCAL_ADDRESSES: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum WireOutcome {
    NameNotFound,
    Addresses(Vec<IpAddr>),
}

pub(in crate::sharing::provider) fn resolve(
    host: &str,
) -> Result<super::super::lookup::LookupProof, TunnelFailure> {
    resolve_wire_with(host, query, local_addresses)
}

#[cfg(test)]
pub(super) fn resolve_with(
    host: &str,
    mut query: impl FnMut(&str, u16, u32) -> Result<Vec<IpAddr>, TunnelFailure>,
    local_addresses: impl FnOnce() -> Result<Vec<IpAddr>, TunnelFailure>,
) -> Result<(), TunnelFailure> {
    resolve_wire_with(
        host,
        |host, kind, flags| query(host, kind, flags).map(WireOutcome::Addresses),
        local_addresses,
    )
    .and_then(|proof| match proof {
        super::super::lookup::LookupProof::Verified => Ok(()),
        super::super::lookup::LookupProof::NameNotFound => Err(TunnelFailure::InvalidEndpoint),
    })
}

pub(super) fn resolve_wire_with(
    host: &str,
    mut query: impl FnMut(&str, u16, u32) -> Result<WireOutcome, TunnelFailure>,
    local_addresses: impl FnOnce() -> Result<Vec<IpAddr>, TunnelFailure>,
) -> Result<super::super::lookup::LookupProof, TunnelFailure> {
    // The URL validator allows a trailing slash; the resolver takes only a hostname.
    if host.ends_with('/') || public_preview_url(&format!("https://{host}")).is_err() {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    let rooted_host = format!("{host}.");
    let ipv4 = query(&rooted_host, DNS_TYPE_A, QUERY_FLAGS);
    let ipv6 = query(&rooted_host, DNS_TYPE_AAAA, QUERY_FLAGS);
    let (ipv4, ipv6, mixed_nxdomain) = match (ipv4, ipv6) {
        (Ok(WireOutcome::NameNotFound), Ok(WireOutcome::NameNotFound)) => {
            return Ok(super::super::lookup::LookupProof::NameNotFound);
        }
        (Ok(WireOutcome::Addresses(ipv4)), Ok(WireOutcome::Addresses(ipv6))) => (ipv4, ipv6, false),
        (Ok(WireOutcome::NameNotFound), Ok(WireOutcome::Addresses(ipv6))) if !ipv6.is_empty() => {
            (Vec::new(), ipv6, true)
        }
        (Ok(WireOutcome::Addresses(ipv4)), Ok(WireOutcome::NameNotFound)) if !ipv4.is_empty() => {
            (ipv4, Vec::new(), true)
        }
        _ => return Err(TunnelFailure::InvalidEndpoint),
    };
    if ipv4.iter().any(|address| !address.is_ipv4())
        || ipv6.iter().any(|address| !address.is_ipv6())
    {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    verify_public_addresses(ipv4.iter().chain(&ipv6).copied())?;

    let local = local_addresses().map_err(|_| TunnelFailure::InvalidEndpoint)?;
    if local
        .into_iter()
        .map(|address| address.to_canonical())
        .any(|address| ipv4.contains(&address) || ipv6.contains(&address))
    {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    Ok(if mixed_nxdomain {
        super::super::lookup::LookupProof::NameNotFound
    } else {
        super::super::lookup::LookupProof::Verified
    })
}

struct DnsRecords(*mut DNS_RECORDA);

impl Drop for DnsRecords {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: This list was allocated by DnsQuery_W and the guard owns it.
            unsafe { DnsFree(self.0.cast(), DnsFreeRecordList) };
        }
    }
}

fn query(host: &str, record_type: u16, flags: u32) -> Result<WireOutcome, TunnelFailure> {
    const SECTION_MASK: u32 = 0b11; // DNS_RECORD_FLAGS.Section is the low two bits.
    let name: Vec<_> = host.encode_utf16().chain([0]).collect();
    let mut records = DnsRecords(ptr::null_mut());
    // SAFETY: The validated name is NUL-terminated UTF-16, the output slot is
    // writable, and both reserved arguments are null.
    let status = unsafe {
        DnsQuery_W(
            name.as_ptr(),
            record_type,
            flags,
            ptr::null_mut(),
            &mut records.0,
            ptr::null_mut(),
        )
    };
    if status == DNS_ERROR_RCODE_NAME_ERROR {
        return Ok(WireOutcome::NameNotFound);
    }
    if status == DNS_INFO_NO_RECORDS as u32 {
        return Ok(WireOutcome::Addresses(Vec::new()));
    }
    if status != ERROR_SUCCESS {
        return Err(TunnelFailure::InvalidEndpoint);
    }

    let mut answers = Vec::new();
    // DnsQuery_W returns the wide layout despite using DNS_RECORDA in the binding.
    let mut record = records.0.cast::<DNS_RECORDW>();
    for _ in 0..MAX_DNS_RECORDS {
        if record.is_null() {
            break;
        }
        if !record.is_aligned() {
            return Err(TunnelFailure::InvalidEndpoint);
        }
        // SAFETY: The owned DNS list supplies each linked record header. Read
        // fields directly: a variable-size payload need not fill the full union.
        let (next, kind, bytes, section) = unsafe {
            (
                (*record).pNext,
                (*record).wType,
                (*record).wDataLength,
                (*record).Flags.DW & SECTION_MASK,
            )
        };
        if section == DnsSectionAnswer as u32 && matches!(kind, DNS_TYPE_A | DNS_TYPE_AAAA) {
            if kind != record_type || answers.len() == MAX_ADDRESS_RECORDS {
                return Err(TunnelFailure::InvalidEndpoint);
            }
            let address = match kind {
                DNS_TYPE_A if usize::from(bytes) == size_of::<DNS_A_DATA>() => {
                    // SAFETY: The answer tag and length select the initialized A payload.
                    let octets = unsafe { (*record).Data.A.IpAddress.to_ne_bytes() };
                    Ipv4Addr::from(octets).into()
                }
                DNS_TYPE_AAAA if usize::from(bytes) == size_of::<DNS_AAAA_DATA>() => {
                    // SAFETY: The answer tag and length select the initialized AAAA payload.
                    let octets = unsafe { (*record).Data.AAAA.Ip6Address.IP6Byte };
                    Ipv6Addr::from(octets).into()
                }
                _ => return Err(TunnelFailure::InvalidEndpoint),
            };
            answers.push(address);
        }
        record = next;
    }
    if !record.is_null() || answers.is_empty() {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    Ok(WireOutcome::Addresses(answers))
}

struct LocalTable(*mut MIB_UNICASTIPADDRESS_TABLE);

impl Drop for LocalTable {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: This table was allocated by GetUnicastIpAddressTable and the guard owns it.
            unsafe { FreeMibTable(self.0.cast()) };
        }
    }
}

fn local_addresses() -> Result<Vec<IpAddr>, TunnelFailure> {
    let mut table = LocalTable(ptr::null_mut());
    // SAFETY: AF_UNSPEC requests both families and the output slot is writable.
    let status = unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut table.0) };
    if status != ERROR_SUCCESS || table.0.is_null() || !table.0.is_aligned() {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    // SAFETY: The live table has an initialized count and a C trailing array.
    // Use the generated field offset to account for padding before the rows.
    let (count, rows) = unsafe {
        (
            (*table.0).NumEntries as usize,
            (&raw const (*table.0).Table).cast::<MIB_UNICASTIPADDRESS_ROW>(),
        )
    };
    if count > MAX_LOCAL_ADDRESSES {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    let mut addresses = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: The successful call supplies count rows with repr(C) stride.
        // The family selects the initialized member of the socket address union.
        let address = unsafe {
            let address = &raw const (*rows.add(index)).Address;
            match (*address).si_family {
                AF_INET => {
                    Ipv4Addr::from((*address).Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()).into()
                }
                AF_INET6 => Ipv6Addr::from((*address).Ipv6.sin6_addr.u.Byte).into(),
                _ => return Err(TunnelFailure::InvalidEndpoint),
            }
        };
        addresses.push(address);
    }
    Ok(addresses)
}

#[cfg(test)]
#[path = "../../../../tests/support/share_windows_dns_cases.rs"]
mod tests;
