mod media;
mod signaling;
mod webrtc;
mod types;

use anyhow::Result;
use gstreamer as gst;
use tokio::sync::broadcast;

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize GStreamer
    gst::init()?;

    // Create a broadcast channel for H.264 NAL units + timestamp
    let (tx, _) = broadcast::channel::<types::MediaSample>(100);

    // Start media pipeline
    let media_engine = media::start_pipeline(tx.clone())?;

    println!("GStreamer pipeline started.");

    // Start signaling server
    signaling::start_server(tx, media_engine.encoder).await?;

    Ok(())
}
