TASK: You are rs-player. Build the ONE Rust player both apps will use, in `rust/crates/music-player`, replacing the
iPhone's AVFoundation player and the Linux FFmpeg/Rubber Band/PulseAudio player with the same behaviour.
Your Swift sources: App/Core/{AudioOutput, QueuePlayerOutput, AudioSampleBuffer, AudioTap, AudioSettings, DSP,
EqualizerProfiles, SeekbarLevels, BeatMatch, RhythmStore, VisualizerHost, VisualizerPalette, VisualizerProgram}.swift
(the analysis/data side; drawing stays in each UI), and Linux/Sources/MusicLogic/Audio/{Decoder, Mixer, PulseOutput,
Stretcher, TrackSource}.swift, Linux/Sources/MusicLogic/Platform/{QueuePlayerOutput, TrackAnalyzer}.swift.
What it must do (read the Swift to get every detail): play local files, cached files and HTTP streams (Subsonic
`stream.view?format=raw` answers 206 with ranges; `download.view` returns original bytes) with seeking; FLAC, MP3,
AAC/ALAC in M4A, Ogg Vorbis, WAV; true gapless between tracks (encoder delay/padding honoured); crossfade as the
Swift settings define it; EQ and the other DSP; volume/ReplayGain; time stretch where BeatMatch uses it; buffering
and failure states exactly as `AudioOutput` reports them (elapsed, duration, isBuffering, waitingReason, holdsCurrent,
unopened, ...); sample taps for visualizers and seek-bar levels. Outputs: PulseAudio on Linux (like PulseOutput.swift;
honours PULSE_SINK), CoreAudio on iOS (must keep playing in the background with AVAudioSession set up by the Swift
side), and a null/WAV output for tests.
FIRST: port the `AudioOutput` protocol to a Rust trait and commit it early; tell rs-engine (wsx agent send
--workspace music/rs-engine primary "...") so PlaybackController can be built on it.
TESTING: generate your own fixtures (ffmpeg/sox are installed: tones, silence, clicks at known sample offsets, one
album split into tracks) and PROVE gapless (sample-exact joins), crossfade curves, seeking, EQ response and stalls
with tests on the WAV/null output. Your shell's sound goes to the null sink `rustport` (PULSE_SINK); never play out
loud. Check it builds for iOS on the Mac VM (`rsync` rust/ to `milescoviello@192.168.0.17:~/rust-port-check/rs-player/`,
`~/.cargo/bin/cargo build -p music-player --target aarch64-apple-ios`).
START: read AudioOutput.swift, QueuePlayerOutput.swift (iOS) and Linux/Sources/MusicLogic/Audio/*.swift.
