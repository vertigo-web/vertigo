use awc::http::Version;
use std::sync::Once;

/// Client for SSR fetches and the proxy, with awc's timeout: 5 s for the whole of a request.
///
/// awc builds its rustls config with the process-level crypto provider, which rustls can't pick
/// by itself when the app has none or both of its `ring` and `aws-lc-rs` features enabled.
/// Installs `aws-lc-rs`, rustls's default, with post-quantum key exchange - `ring` has none, and
/// rustls 0.23.48 deprecates it - unless the app installed a provider already.
///
/// HTTP/1.1 only: awc's HTTP/2 runs on h2 0.3, which has no fix for RUSTSEC-2026-0258.
pub fn http_client() -> awc::Client {
    client(true)
}

/// [`http_client`] without the timeout, for a request that lasts as long as the browser takes to
/// send its body: the proxy sends a body on as it comes.
pub fn http_client_without_timeout() -> awc::Client {
    client(false)
}

fn client(timeout: bool) -> awc::Client {
    static PROVIDER: Once = Once::new();
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
    let builder = awc::Client::builder().max_http_version(Version::HTTP_11);
    if timeout {
        builder.finish()
    } else {
        builder.disable_timeout().finish()
    }
}
