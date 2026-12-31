//! bytwx-audiod — D-Bus daemon for org.bytwx.Audio.v1 (Phase-4 M4.7).
//! Interim pactl backend (see lib docs); interface stays stable for the
//! native PipeWire swap.

use bytwx_audio as audio;
use bytwx_log::init as init_logging;
use zbus::{connection, interface};

const BUS_NAME: &str = "org.bytwx.Audio";
const OBJECT_PATH: &str = "/org/bytwx/Audio";

struct AudioIface;

fn to_fdo(e: audio::AudioError) -> zbus::fdo::Error {
    zbus::fdo::Error::IOError(e.to_string())
}

#[interface(name = "org.bytwx.Audio.v1")]
impl AudioIface {
    async fn volume(&self) -> Result<u32, zbus::fdo::Error> {
        audio::default_sink_volume().map_err(to_fdo)
    }

    async fn set_volume(&self, percent: u32) -> Result<(), zbus::fdo::Error> {
        audio::set_default_sink_volume(percent).map_err(to_fdo)?;
        tracing::info!(percent, "volume set");
        Ok(())
    }

    async fn muted(&self) -> Result<bool, zbus::fdo::Error> {
        audio::default_sink_muted().map_err(to_fdo)
    }

    async fn set_muted(&self, muted: bool) -> Result<(), zbus::fdo::Error> {
        audio::set_default_sink_muted(muted).map_err(to_fdo)?;
        tracing::info!(muted, "mute set");
        Ok(())
    }

    async fn default_sink(&self) -> Result<String, zbus::fdo::Error> {
        audio::default_sink_name().map_err(to_fdo)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();
    tracing::info!("audio daemon starting (pactl interim backend)");

    let _conn = connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, AudioIface)?
        .build()
        .await?;

    futures_util::future::pending::<()>().await;
    Ok(())
}
