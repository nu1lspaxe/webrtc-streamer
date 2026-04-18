use anyhow::Result;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
    routing::{get},
    Router,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tower_http::services::ServeDir;
use tower_http::cors::CorsLayer;
use ::webrtc::peer_connection::sdp::session_description::RTCSessionDescription;

use gstreamer as gst;
use crate::types::MediaSample;
use crate::webrtc as local_webrtc;

#[derive(Clone)]
pub struct AppState {
    pub tx: broadcast::Sender<MediaSample>,
    pub encoder: gst::Element,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type")]
pub enum SignalMessage {
    #[serde(rename = "offer")]
    Offer { sdp: String },
    #[serde(rename = "answer")]
    Answer { sdp: String },
}

pub async fn start_server(tx: broadcast::Sender<MediaSample>, encoder: gst::Element) -> Result<()> {
    let state = AppState { tx, encoder };

    // Serve static files from "static" directory for the HTML client
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .nest_service("/", ServeDir::new("static"))
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr = "0.0.0.0:8080";
    println!("Signaling server running on ws://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

async fn ws_handler(
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    ws.on_upgrade(|socket| async move { handle_socket(socket, state).await })
}

async fn handle_socket(mut socket: WebSocket, state: AppState) {
    println!("Client connected to WebSocket");

    if let Some(msg) = socket.recv().await {
        if let Ok(Message::Text(text)) = msg {
            // Parse client signaling
            if let Ok(SignalMessage::Offer { sdp }) = serde_json::from_str(&text) {
                println!("Received Offer SDP from client");

                let mut offer = RTCSessionDescription::default();
                offer.sdp = sdp;
                offer.sdp_type = ::webrtc::peer_connection::sdp::sdp_type::RTCSdpType::Offer;

                // Create Peer Connection
                match local_webrtc::create_peer_connection(offer, state.tx.subscribe()).await {
                    Ok((pc, answer, _dc)) => {
                        println!("Created Answer SDP");
                        
                        // Send Answer back
                        let response = SignalMessage::Answer {
                            sdp: answer.sdp,
                        };
                        
                        if let Ok(response_json) = serde_json::to_string(&response) {
                            if let Err(e) = socket.send(Message::Text(response_json)).await {
                                eprintln!("Failed to send Answer WebSocket message: {}", e);
                            }
                        }

                        // We need to keep the PC alive and run the bitrate adaptation Task
                        // It can be spawned here
                        local_webrtc::start_adaptation_task(pc, state.encoder.clone()).await;

                    }
                    Err(e) => {
                        eprintln!("Failed to create PeerConnection: {}", e);
                    }
                }
            }
        }
    }

    println!("WebSocket handler exited for client");
}
