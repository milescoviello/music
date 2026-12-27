use std::sync::Arc;
use std::time::{Duration, Instant};

use music_player::fft::Fft;
use music_player::sound_frame::SoundFrame;
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

use super::events;
use super::server::Player;

pub const EVENT: &str = "sound";
const EVERY: Duration = Duration::from_millis(33);
const PING_EVERY: Duration = Duration::from_secs(5);

/// Until the follower is gone. One too slow to take a frame misses it, and sees the next: late ones are of
/// no use to a visualizer.
pub async fn send(player: Arc<dyn Player>, follower: Sender<String>) {
    let mut fft = Fft::new();
    let mut said_at = Instant::now();
    loop {
        tokio::time::sleep(EVERY).await;
        let source = player.clone();
        let sound = tokio::task::spawn_blocking(move || source.is_playing().then(|| source.sound()).flatten());
        let frame = sound.await.ok().flatten().map(|sound| {
            let sound = sound.lock().unwrap();
            SoundFrame::of(&sound, &mut fft)
        });
        let event = match frame {
            Some(frame) => events::frame(EVENT, &frame.to_hex()),
            None if said_at.elapsed() >= PING_EVERY => events::PING.to_string(),
            None if follower.is_closed() => return,
            None => continue,
        };
        said_at = Instant::now();
        if let Err(TrySendError::Closed(_)) = follower.try_send(event) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use music_player::sample_buffer::{CAPACITY, SampleBuffer};

    use super::*;
    use crate::remote::server::tests::Recorder;

    fn ringing() -> Arc<Mutex<SampleBuffer>> {
        let mut ring = SampleBuffer::new();
        let tone: Vec<f32> = (0..CAPACITY).map(|n| (n as f32 * 0.13).sin() * 0.5).collect();
        ring.write_stereo(&tone, &tone);
        Arc::new(Mutex::new(ring))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sound_is_sent_while_it_plays_and_ends_with_its_follower() {
        let is_playing = Arc::new(AtomicBool::new(true));
        let player = Arc::new(Recorder::sounding(ringing(), is_playing.clone()));
        let (follower, mut frames) = tokio::sync::mpsc::channel(2);
        let sending = tokio::spawn(send(player, follower));
        let first = frames.recv().await.unwrap();
        let data = first.split("data: ").nth(1).unwrap().trim();
        let frame = SoundFrame::from_hex(data).unwrap();
        assert!(first.starts_with("event: sound\n") && frame.bands.iter().any(|band| *band > 0.1));
        is_playing.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(150)).await;
        while frames.try_recv().is_ok() {}
        let quiet = tokio::time::timeout(Duration::from_millis(300), frames.recv()).await;
        assert!(quiet.is_err());
        drop(frames);
        let ended = tokio::time::timeout(Duration::from_secs(2), sending).await;
        assert!(ended.is_ok());
    }
}
