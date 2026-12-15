//! Whether the phone may analyse the song playing itself when the server has not analysed it
//! yet (`music_engine::local_analysis`).

/// Allowed while the phone is cool and not in Low Power Mode. The phone analyses only a copy it
/// holds (a download or the stream cache), never a stream: that would download the song again.
#[uniffi::export]
pub fn set_local_analysis(allowed: bool) {
    music_engine::local_analysis::set_allowed(allowed, false);
}
