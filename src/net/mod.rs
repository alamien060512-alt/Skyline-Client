//! Networking. NetherNet is the only game transport.
pub mod session;
pub mod service;

use std::sync::LazyLock;
use tokio::runtime::Runtime;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    // Two TLS providers are linked, so the process default has to be chosen explicitly.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("net").enable_all().build().expect("tokio runtime")
});

/// The one background runtime for every network task.
pub fn runtime() -> &'static Runtime {
    &RUNTIME
}

/// Shared HTTP client. Sends a generic client name only.
pub fn http() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        LazyLock::force(&RUNTIME);
        reqwest::Client::builder()
            .user_agent("RustBedrock")
            .connect_timeout(std::time::Duration::from_secs(15))
            .read_timeout(std::time::Duration::from_secs(60))
            .https_only(true)
            .build()
            .expect("HTTP client")
    });
    &CLIENT
}
