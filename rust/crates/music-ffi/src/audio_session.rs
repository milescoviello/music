use std::sync::Arc;

#[uniffi::export(with_foreign)]
pub trait AudioSessionStarter: Send + Sync {
    fn activate(&self) -> bool;
}

#[uniffi::export]
pub fn register_audio_session_starter(starter: Arc<dyn AudioSessionStarter>) {
    #[cfg(target_vendor = "apple")]
    music_player::backend::apple::set_session_starter(Box::new(move || starter.activate()));
    #[cfg(not(target_vendor = "apple"))]
    drop(starter);
}
