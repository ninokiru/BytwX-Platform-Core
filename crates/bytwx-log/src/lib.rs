//! Structured logging for BytwX platform services (Phase-4 M4.1).
//!
//! Security-relevant events must use [`security_event`] so they are tagged for
//! audit filtering (SECURITY.md §4). Secret values are never logged.

use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

/// Initialize logging with RUST_LOG-style filtering (defaults to `info`).
pub fn init() {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init()
        .ok(); // ignore double-init (safe in tests)
}

/// Record a security-relevant event. Never include secret values in `detail`.
pub fn security_event(detail: &str) {
    tracing::warn!(target: "bytwx::security", "{detail}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn security_event_does_not_panic() {
        super::security_event("polkit denial: org.bytwx.Storage.Mount");
    }
}
