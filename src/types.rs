use bytes::Bytes;

#[derive(Clone, Debug)]
pub struct MediaSample {
    pub data: Bytes,
    pub timestamp_ms: u64,
}
