//! bytwx-eventsd — D-Bus event hub (Phase-4 M4.1, org.bytwx.Events.v1).
//!
//! Services publish validated events; consumers subscribe via the session bus.

use bytwx_events::validate_topic;
use bytwx_log::init as init_logging;
use zbus::object_server::SignalEmitter;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.Events";
const OBJECT_PATH: &str = "/org/bytwx/Events";

struct EventsIface;

#[interface(name = "org.bytwx.Events.v1")]
impl EventsIface {
    /// Publish an event on a topic. Unknown topics are rejected so the bus
    /// surface stays auditable (MODULES.md §1).
    async fn publish(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        topic: String,
        payload: String,
    ) -> Result<(), zbus::fdo::Error> {
        validate_topic(&topic).map_err(|e| zbus::fdo::Error::InvalidArgs(e.to_string()))?;
        emitter
            .event(&topic, &payload)
            .await
            .map_err(zbus::fdo::Error::ZBus)?;
        tracing::debug!(%topic, "event published");
        Ok(())
    }

    #[zbus(signal)]
    async fn event(signal_ctxt: &SignalEmitter<'_>, topic: &str, payload: &str)
        -> zbus::Result<()>;

    /// List valid topics (for diagnostics and client capability checks).
    fn topics(&self) -> Vec<String> {
        bytwx_events::TOPICS.iter().map(|s| s.to_string()).collect()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("events daemon starting");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, EventsIface)?
        .build()
        .await?;

    std::thread::sleep(std::time::Duration::MAX);
    Ok(())
}
