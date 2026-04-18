use anyhow::{Context, Result};
use gstreamer as gst;
use gstreamer::prelude::*;
use std::sync::Arc;
use tokio::sync::broadcast;
use webrtc::api::APIBuilder;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_local::TrackLocal;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::media::Sample;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::data_channel::RTCDataChannel;
use std::time::Duration;
use crate::types::MediaSample;

pub async fn create_peer_connection(
    offer_sdp: RTCSessionDescription,
    mut rx_media: broadcast::Receiver<MediaSample>,
) -> Result<(Arc<RTCPeerConnection>, RTCSessionDescription, Arc<RTCDataChannel>)> {
    let mut m = MediaEngine::default();
    m.register_default_codecs()?;

    let mut registry = Registry::new();
    registry = register_default_interceptors(registry, &mut m)?;

    let api = APIBuilder::new()
        .with_media_engine(m)
        .with_interceptor_registry(registry)
        .build();

    let config = RTCConfiguration {
        ice_servers: vec![RTCIceServer {
            urls: vec!["stun:stun.l.google.com:19302".to_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };

    let pc = Arc::new(api.new_peer_connection(config).await?);

    // Create a video track
    let video_track = Arc::new(TrackLocalStaticSample::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_H264.to_owned(),
            ..Default::default()
        },
        "video".to_owned(),
        "webrtc-rs".to_owned(),
    ));

    pc.add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>).await?;

    // Create latency DataChannel
    let data_channel = pc.create_data_channel("latency-channel", None).await?;

    let pc_weak = Arc::downgrade(&pc);
    pc.on_ice_connection_state_change(Box::new(move |connection_state| {
        println!("ICE Connection State has changed: {}", connection_state);
        
        let pc_weak_clone = pc_weak.clone();
        Box::pin(async move {
            if connection_state == RTCIceConnectionState::Connected {
                if let Some(pc) = pc_weak_clone.upgrade() {
                    // Check ICE Candidate pair
                    let sctp = pc.sctp();
                    let transport = sctp.transport();
                    let ice_transport = transport.ice_transport();
                    if let Some(pair) = ice_transport.get_selected_candidate_pair().await {
                        println!("Connected via ICE pair: {:?}", pair);
                    }
                }
            }
        })
    }));

    // DataChannel sending task and Video encoding streaming
    let dc_clone = Arc::clone(&data_channel);
    tokio::spawn(async move {
        println!("Started broadcasting task for this PeerConnection");
        while let Ok(sample) = rx_media.recv().await {
            // Send timestamp over DataChannel
            if dc_clone.ready_state() == webrtc::data_channel::data_channel_state::RTCDataChannelState::Open {
                let timestamp_str = sample.timestamp_ms.to_string();
                let _ = dc_clone.send_text(timestamp_str).await;
            }

            // Send video frame
            let webrtc_sample = Sample {
                data: sample.data,
                duration: Duration::from_millis(30), // Roughly 30ms but GStreamer actually times it
                ..Default::default()
            };
            if let Err(err) = video_track.write_sample(&webrtc_sample).await {
                eprintln!("Error writing sample: {}", err);
                break;
            }
        }
        println!("Broadcasting task ended for this PeerConnection");
    });

    // Set remote description
    pc.set_remote_description(offer_sdp).await?;

    // Create answer
    let answer = pc.create_answer(None).await?;

    let mut gather_complete = pc.gathering_complete_promise().await;

    // Set local description
    pc.set_local_description(answer).await?;

    // Wait for ICE gathering to complete so we can return a single SDP with all candidates
    let _ = gather_complete.recv().await;

    let final_answer = pc.local_description().await.context("Failed to get local description")?;

    Ok((pc, final_answer, data_channel))
}

pub async fn start_adaptation_task(pc: Arc<RTCPeerConnection>, encoder: gst::Element) {
    tokio::spawn(async move {
        println!("Started bitrate adaptation task");
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        let mut previous_packets_lost: Option<u64> = None;

        loop {
            interval.tick().await;

            if pc.connection_state() == RTCPeerConnectionState::Closed || pc.connection_state() == RTCPeerConnectionState::Failed {
                println!("PC closed, terminating adaptation task");
                break;
            }

            let stats = pc.get_stats().await;
            
            // Try to parse RemoteInboundRtpStreamStats dynamically to avoid strict enum ties which differ lightly across webrtc-rs versions.
            for (_, stat) in stats.reports.iter() {
                let json_val = serde_json::to_value(stat).unwrap_or_default();
                let json_str = json_val.to_string();

                // Look for remote inbound RTP stats
                if json_str.contains("RemoteInboundRtp") || json_str.contains("remote-inbound-rtp") {
                    // Extract packets_lost field either as snake_case or camelCase
                    let packets_lost = json_val.get("packets_lost")
                        .or_else(|| json_val.get("packetsLost"))
                        .and_then(|v| v.as_u64());

                    if let Some(current_lost) = packets_lost {
                        if let Some(prev_lost) = previous_packets_lost {
                            let diff = current_lost.saturating_sub(prev_lost);
                            
                            // If lost packets increased significantly in the last 2 seconds
                            if diff > 10 {
                                println!("Detected high packet loss: {} new lost packets", diff);
                                // Read current bitrate. In x264enc, bitrate is in kbps
                                let current_bitrate: u32 = encoder.property("bitrate");
                                
                                // Decrease bitrate by 20%, min 256 kbps
                                let new_bitrate = std::cmp::max(256, (current_bitrate as f64 * 0.8) as u32);
                                println!("Adapting bitrate from {} to {} kbps", current_bitrate, new_bitrate);
                                encoder.set_property("bitrate", new_bitrate);
                            } else if diff == 0 {
                                // If stable, we can try to slowly probe higher bitrate (e.g., +5%)
                                let current_bitrate: u32 = encoder.property("bitrate");
                                if current_bitrate < 4096 { // Max 4 Mbps for example
                                    let new_bitrate = std::cmp::min(4096, (current_bitrate as f64 * 1.05) as u32);
                                    if new_bitrate != current_bitrate {
                                        println!("Network stable, probing higher bitrate: {} kbps", new_bitrate);
                                        encoder.set_property("bitrate", new_bitrate);
                                    }
                                }
                            }
                        }
                        previous_packets_lost = Some(current_lost);
                        break; // Found the stat we need
                    }
                }
            }
        }
    });
}