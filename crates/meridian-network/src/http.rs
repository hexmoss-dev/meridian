use std::{io, sync::Arc, time::Duration};

/// What the http or https address `url` holds, its certificate checked
/// against the system's: none past `largest` bytes, once nothing more
/// comes for `stalled`, or on an answer other than success. It blocks, so
/// it is run off the main loop.
///
/// # Errors
/// When the address cannot be reached or does not answer in time, or what
/// it holds is too large.
pub fn fetch(url: &str, largest: u64, stalled: Duration) -> io::Result<Vec<u8>> {
    let agent = agent(url, stalled);
    let mut answer = agent.get(url).call().map_err(ureq::Error::into_io)?;
    answer
        .body_mut()
        .with_config()
        .limit(largest)
        .read_to_vec()
        .map_err(ureq::Error::into_io)
}

/// TLS settings for a `ureq` agent that checks certificates against the
/// system's.
pub fn tls_config() -> ureq::tls::TlsConfig {
    #[expect(
        deprecated,
        reason = "ring avoids pulling aws-lc-rs and is already linked by snow"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(provider)
        .build()
}

fn agent(url: &str, stalled: Duration) -> ureq::Agent {
    let https_only = url
        .trim_start()
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"));
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_resolve(Some(stalled))
        .timeout_connect(Some(stalled))
        .timeout_per_read(Some(stalled))
        .timeout_per_write(Some(stalled))
        .tls_config(tls_config())
        .build()
        .into()
}

#[cfg(test)]
mod tests;
