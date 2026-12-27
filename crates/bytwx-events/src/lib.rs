//! Event hub core for BytwX (Phase-4 M4.1).
//!
//! Topic-based validation for the cross-service event bus. The D-Bus daemon
//! (org.bytwx.Events.v1) publishes signals per topic; this module owns topic
//! naming and validation so no service can invent untracked topics.

/// Known event topics (namespace.method). Extending this list is a
/// Platform-Core PR decision, keeping the bus surface auditable.
pub const TOPICS: &[&str] = &[
    "session.state",
    "network.state",
    "network.connections",
    "audio.devices",
    "audio.volume",
    "power.battery",
    "power.profile",
    "display.configuration",
    "storage.devices",
    "storage.mounts",
    "devices.added",
    "devices.removed",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicError(pub String);

impl std::fmt::Display for TopicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unknown topic: {}", self.0)
    }
}

impl std::error::Error for TopicError {}

/// Validate a topic name against the known list.
pub fn validate_topic(topic: &str) -> Result<(), TopicError> {
    if TOPICS.contains(&topic) {
        Ok(())
    } else {
        Err(TopicError(topic.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_topics_pass() {
        assert!(validate_topic("network.state").is_ok());
        assert!(validate_topic("session.state").is_ok());
    }

    #[test]
    fn unknown_topics_fail() {
        assert!(validate_topic("made.up").is_err());
        assert!(validate_topic("").is_err());
        assert!(validate_topic("network.state.extra").is_err());
    }
}
