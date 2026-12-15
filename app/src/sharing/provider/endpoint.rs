use super::super::TunnelFailure;
use std::net::IpAddr;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::resolve;

const MAX_ADDRESS_RECORDS: usize = 32;

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn verify_public_addresses(
    answers: impl IntoIterator<Item = IpAddr>,
) -> Result<(), TunnelFailure> {
    let mut count = 0;
    for address in answers {
        count += 1;
        if count > MAX_ADDRESS_RECORDS || !is_public_unicast_candidate(address) {
            return Err(TunnelFailure::InvalidEndpoint);
        }
    }
    if count == 0 {
        return Err(TunnelFailure::InvalidEndpoint);
    }
    Ok(())
}

// Address class alone does not establish reachability or ownership.
fn is_public_unicast_candidate(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            !address.is_private()
                && !address.is_loopback()
                && !address.is_link_local()
                && !address.is_documentation()
                && !address.is_multicast()
                && !matches!(
                    address.octets(),
                    [0, ..]                     // This network
                    | [100, 64..=127, ..]       // Carrier-grade NAT
                    | [192, 0, 0, _]           // IETF protocol assignments
                    | [192, 88, 99, _]         // Deprecated 6to4 relay
                    | [198, 18..=19, ..]       // Benchmarking
                    | [240..=255, ..] // Reserved, including limited broadcast
                )
        }
        IpAddr::V6(address) => {
            let [first, second, ..] = address.segments();
            let reserved = matches!(
                (first, second),
                (0x2001, 0..=0x01ff)        // IETF protocol assignments
                | (0x2001, 0x0db8)          // Documentation
                | (0x2002, _)               // 6to4
                | (0x3fff, 0..=0x0fff) // Documentation
            );
            (0x2000..=0x3fff).contains(&first) && !reserved
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/support/share_endpoint_cases.rs"]
mod tests;
