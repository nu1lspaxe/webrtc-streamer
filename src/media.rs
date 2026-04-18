use anyhow::{Context, Result};
use bytes::Bytes;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

use crate::types::MediaSample;

pub struct MediaEngine {
    /// Kept alive to maintain GStreamer pipeline lifetime
    #[allow(dead_code)]
    pub pipeline: gst::Pipeline,
    pub encoder: gst::Element,
}

pub fn start_pipeline(tx: broadcast::Sender<MediaSample>) -> Result<MediaEngine> {
    let pipeline_str = "d3d11screencapturesrc ! videoconvert ! x264enc name=enc tune=zerolatency speed-preset=ultrafast byte-stream=true bitrate=2048 ! appsink name=sink emit-signals=true sync=true max-buffers=1 drop=true";

    let pipeline = gst::parse::launch(pipeline_str)
        .context("Failed to parse pipeline")?
        .downcast::<gst::Pipeline>()
        .expect("Expected a pipeline");

    let encoder = pipeline
        .by_name("enc")
        .context("Could not find encoder element")?;

    let appsink = pipeline
        .by_name("sink")
        .context("Could not find appsink element")?
        .downcast::<gst_app::AppSink>()
        .expect("Expected appsink");

    // Set callback for new samples
    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |appsink| {
                let sample = match appsink.pull_sample() {
                    Ok(sample) => sample,
                    Err(_) => return Err(gst::FlowError::Eos),
                };

                let buffer = match sample.buffer() {
                    Some(buffer) => buffer,
                    None => return Ok(gst::FlowSuccess::Ok),
                };

                // Get current timestamp
                let timestamp_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;

                let map = match buffer.map_readable() {
                    Ok(map) => map,
                    Err(_) => return Err(gst::FlowError::Error),
                };

                // Keep the payload as bytes
                let data = Bytes::copy_from_slice(map.as_slice());

                let media_sample = MediaSample { data, timestamp_ms };

                // Broadcast to WebRTC peers
                let _ = tx.send(media_sample);

                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    pipeline
        .set_state(gst::State::Playing)
        .context("Unable to set the pipeline to the `Playing` state")?;

    Ok(MediaEngine { pipeline, encoder })
}
