# WebRTC Screen Streamer

A low-latency screen streaming server built with **Rust**, **GStreamer**, and **WebRTC (`webrtc-rs`)**. 

This project captures your screen utilizing hardware-accelerated encoding (H.264), streams it directly to a browser via WebRTC, and uses a WebSocket signaling server to exchange session descriptions. It includes real-time bitrate adaptation based on network packet loss and a custom DataChannel implementation to track end-to-end latency.

## Context & Relationship with `screen_catcher`
This project is an evolution and companion to the [`screen_catcher`](https://github.com/nu1lspaxe/screen-catcher).
While `screen_catcher` focuses on robust local screen recording (saving to disk) and previewing with basic keyboard controls, `webrtc_streamer` extracts the core media acquisition layer (via GStreamer `appsink`) and redirects the exact same ultra-low latency H.264 stream outwards over the network. Together, they form a complete "live stream mirror" stack—one can be used for local archiving/display, while this module broadcasts the experience globally in real time via WebRTC.

## Architecture & Features

* **Media Pipeline (GStreamer)**: Uses `d3d11screencapturesrc` for zero-copy D3D11 capture and `x264enc` (tune=zerolatency) for H.264 encoding. The encoded NAL units are extracted via `appsink`.
* **Transport (WebRTC)**: Uses `webrtc-rs` to create a `PeerConnection` handling ICE negotiation, RTP packetization, and DTLS/SRTP encryption.
* **Signaling Server (Axum/Tokio)**: A lightweight WebSocket server (`ws://0.0.0.0:8080/ws`) that negotiates SDP offers and answers with the connected client.
* **Bitrate Adaptation**: A dedicated Tokio background task monitors the WebRTC `RemoteInboundRtp` statistics. If UDP packet loss increases, it dynamically adjusts the GStreamer encoder's `bitrate` property on the fly.
* **Latency Channel**: A WebRTC `RTCDataChannel` runs alongside the video track, transmitting timestamp packets to the frontend. The web client calculates and displays the exact end-to-end latency in milliseconds.

## Prerequisites

1. **Rust**: Standard Rust toolchain (Cargo, rustc).
2. **GStreamer (MSVC x86_64)**: You must have the [GStreamer MSVC Development and Runtime MSI installers](https://gstreamer.freedesktop.org/download/) installed.

### Environment Variable Setup
Ensure you configure Cargo to find the GStreamer `pkg-config` files. Your `.cargo/config.toml` should look like this:

```toml
[env]
PKG_CONFIG_PATH = "D:/Programs/gstreamer/1.0/msvc_x86_64/lib/pkgconfig" # Update this to your local GStreamer pkgconfig path

[target.x86_64-pc-windows-msvc]
runner = "cmd /c run.bat"
rustflags = [
    "-C", "link-arg=/LIBPATH:D:\\Programs\\gstreamer\\1.0\\msvc_x86_64\\lib"
]
```

> **Note on DLL Hell (Windows)**:
> If you have other software (like Graphviz, MSYS2, or Anaconda) that bundles older `glib` or `gobject` DLLs, Windows might mistakenly load those and crash with `0xc0000139 STATUS_ENTRYPOINT_NOT_FOUND`. 
> 
> To permanently solve this, this repository includes a `run.bat` script that safely prepends the correct GStreamer `bin` folder to your `PATH` right before execution. The `.cargo/config.toml` is already configured to use this `runner` automatically!

## How to Run

1. Clone the repository and navigate to the `webrtc_streamer` folder.
2. Run the project (Cargo will seamlessly use the `run.bat` wrapper):
   ```bash
   cargo run
   ```
3. Open your browser and navigate to:
   ```
   http://localhost:8080
   ```
4. The client will automatically connect via WebRTC and your screen stream will appear, overlaying the live latency metrics!

## Customizing

- **Screen Source**: If you prefer software capture or Linux/Mac compatibility, you can modify `src/media.rs` and change `d3d11screencapturesrc` to `ximagesrc`, `dxgiscreencapsrc`, or `avfvideosrc`.
- **Encoder**: You can swap `x264enc` with a hardware encoder like `nvh264enc` (NVIDIA) or `qsvh264enc` (Intel). Ensure to adjust the pipeline string accordingly.
