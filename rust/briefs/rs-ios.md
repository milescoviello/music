TASK: You are rs-ios. Put the iPhone app on the Rust core: build `rust/crates/music-ffi` (UniFFI) and rewire the
iPhone app so its SwiftUI screens run on music-core, music-engine and music-player, looking and acting exactly as
today. The screens in App/Features, the widgets (Widgets/, Shared/) and Siri/App Intents stay Swift and should change
as little as possible: replace the Swift LOGIC in App/Core with thin Swift classes that keep the names and the API the
views use (same @Observable properties and methods) and delegate to Rust. Apple-only pieces stay Swift and plug into
Rust's platform traits: AppDelegate, AudioSessionCoordinator (AVAudioSession: playback category, interruptions,
route changes such as headphones out = pause), NowPlayingCenter (lock screen, Control Center, AirPods commands),
MusicIntents (+ the Siri "play <playlist>" bug: find it and fix it), Keychain, Reachability, ScreenAwake, ArtworkStore,
PlaylistArtwork, VideoEngine (AVKit), Navigator, VerticalBar, Bonjour (App/Features/Remote), UserDefaults-backed
settings, background URLSession downloads if the core's download trait wants them. The player is the Rust one
(CoreAudio output) for every song: it must keep playing in the background and on the lock screen.
The Apple Watch app is already deleted (commit on rust-port); keep it gone.
BUILD (Mac VM, `ssh milescoviello@192.168.0.17`, Xcode via `~/src/build/xb27`, SDK iphoneos27.2): rustup there has
aarch64-apple-ios (phone) and x86_64-apple-ios (the Intel VM's simulator, where the Duo sim runs). Proven 12-07 with
UniFFI 0.33 in ~/rust-port-check/ffi-spike: static libs build for both targets; Swift bindings come from
`cargo run --bin uniffi-bindgen -- generate --library <lib>.a --language swift --out-dir out` run for the HOST
(building the bindgen binary for an iOS target fails to link, as expected). Music.xcodeproj uses synchronized folders
(any .swift under App/ compiles into Music); add the static lib, header and modulemap through build settings (or an
xcframework). Update .github/workflows/ios.yml (it runs on that same VM: self-hosted runner `music-vm`) so the Rust
build happens before xcodebuild in the `test` and `build` jobs, and the test job runs `cargo test` for the crates.
Copy your tree to the VM with rsync (e.g. ~/rust-port-check/rs-ios/); don't disturb ~/src/build/ci-* (CI's caches).
SIMULATOR: the iPhone Duo simulator on the VM is how you see and drive the app: `the server:~/duo-sim/MUSIC-DEV.md`,
`~/src/build/duo-music-install`, `musiclaunch.sh`, `duo-look`, `duo-stats`, `~/src/fgsim/validate.sh` (read the doc
first). Compare every screen and behaviour with the current Swift build in the same simulator, same data.
NEVER: touch The owner's phone, publish to Feather, push, or run GitHub-hosted runners. Claude merges and pushes.
START: read rust/PORT.md, then the facade candidates: App/Core/AppState.swift, PlaybackController.swift (the views'
biggest dependency), and what the current music-core/music-engine/music-player crates export (git merge rust-port).
