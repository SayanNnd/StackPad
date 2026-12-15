use super::super::{TunnelFailure, startup::StartupOutput};

const MAX_LINES_PER_POLL: usize = 16;
const RATE_LIMIT_LINE: &[u8] = b"quick tunnel provisioning failed with status 429";

fn is_provider_rate_limit(line: &[u8]) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.contains(&b'\n') || line.contains(&b'\r') || !line.starts_with(RATE_LIMIT_LINE) {
        return false;
    }
    match &line[RATE_LIMIT_LINE.len()..] {
        [] => true,
        suffix => suffix.starts_with(b": "),
    }
}

#[derive(Default)]
pub(super) struct ProviderReadiness {
    output: StartupOutput,
    pending_url: Option<String>,
}

impl ProviderReadiness {
    pub(super) fn poll_proof(
        &mut self,
        mut read_line: impl FnMut() -> Result<Option<Vec<u8>>, TunnelFailure>,
        has_partial_line: impl FnOnce() -> bool,
        mut is_running: impl FnMut() -> Result<bool, TunnelFailure>,
        check_proof: impl FnOnce(&str) -> Result<bool, TunnelFailure>,
    ) -> Result<Option<String>, TunnelFailure> {
        let mut pending_url = self.pending_url.take();
        if !is_running()? {
            // A child can exit after writing its final diagnostic. Consume buffered
            // output, but never treat a dead child's announcement as endpoint proof.
            for line_index in 0..MAX_LINES_PER_POLL {
                let Some(line) = read_line()? else {
                    if has_partial_line() {
                        return Ok(None);
                    }
                    return Err(TunnelFailure::StartupFailed);
                };
                if is_provider_rate_limit(&line) {
                    return Err(TunnelFailure::ProviderRateLimited);
                }
                if line_index + 1 == MAX_LINES_PER_POLL {
                    return Ok(None);
                }
            }
        }

        for _ in 0..MAX_LINES_PER_POLL {
            let Some(line) = read_line()? else {
                if has_partial_line() {
                    self.pending_url = pending_url;
                    return Ok(None);
                }
                let Some(url) = pending_url else {
                    return Ok(None);
                };
                if !check_proof(&url)? {
                    self.pending_url = Some(url);
                    return Ok(None);
                }
                if !is_running()? {
                    return Err(TunnelFailure::StartupFailed);
                }
                return Ok(Some(url));
            };
            if is_provider_rate_limit(&line) {
                return Err(TunnelFailure::ProviderRateLimited);
            }
            if let Some(url) = self
                .output
                .observe(&line)
                .map_err(|_| TunnelFailure::InvalidEndpoint)?
            {
                pending_url = Some(url.to_owned());
            }
        }

        // Reaching the cap does not prove that the output buffer is drained.
        self.pending_url = pending_url;
        Ok(None)
    }

    #[cfg(test)]
    fn poll(
        &mut self,
        read_line: impl FnMut() -> Result<Option<Vec<u8>>, TunnelFailure>,
        is_running: impl FnMut() -> Result<bool, TunnelFailure>,
        check_endpoint: impl FnOnce(&str) -> Result<bool, TunnelFailure>,
        verify_origin: impl FnOnce() -> bool,
    ) -> Result<Option<String>, TunnelFailure> {
        self.poll_proof(
            read_line,
            || false,
            is_running,
            |url| {
                if !check_endpoint(url)? {
                    return Ok(false);
                }
                if !verify_origin() {
                    return Err(TunnelFailure::StartupFailed);
                }
                Ok(true)
            },
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/support/share_provider_readiness_cases.rs"]
mod tests;
