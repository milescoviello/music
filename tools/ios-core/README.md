# The Rust core on the phone

`build.sh` (run on the Mac build VM, .17) produces everything the iPhone app needs
from `rust/`:

| Output | Used by |
| --- | --- |
| `rust/ios/libs/aarch64-apple-ios-sim/libmusic_ffi.a` | the simulator's Music target |
| `rust/ios/libs/aarch64-apple-ios/libmusic_ffi.a` | the phone's Music target |
| `App/Generated/MusicFFI/music_ffi.swift` | the bindings; compiled with the app |
| `App/Generated/MusicFFI/music_ffiFFI.h` + `.modulemap` | the bindings' C side |

The static libraries are gitignored (build products); the three generated files
are committed, so the app builds even where the VM has not run recently.

## Wiring the Xcode project (once, by hand)

`App/` is a filesystem-synchronized group, so dropping the three files in
`App/Generated/MusicFFI/` is enough for the Swift compiler -- no project-file edit
for the sources. Two build settings of the **Music** target are needed:

1. `SWIFT_INCLUDE_PATHS` must include `App/Generated/MusicFFI`, and
   `OTHER_SWIFT_FLAGS` must carry
   `-Xcc -fmodule-map-file=$(SRCROOT)/App/Generated/MusicFFI/music_ffiFFI.modulemap`:
   the bindings do `import music_ffiFFI`, and the include path alone does not make
   the Clang module discoverable (the build fails with "cannot find type
   'RustBuffer'" until the modulemap is loaded explicitly).
2. The matching `libmusic_ffi.a` must be linked: SDK-conditional
   `LIBRARY_SEARCH_PATHS` (simulator -> `aarch64-apple-ios-sim`, device ->
   `aarch64-apple-ios`) and `OTHER_LDFLAGS` with `-lmusic_ffi -lc++` -- the
   stretch wrapper is C++, and without `-lc++` the link fails on
   `std::length_error` / `std::logic_error`.

Then the Swift layer calls the exports directly:

```swift
startEngine(dataDir: Paths.root.path, cacheDir: Paths.caches.path,
            settings: UserDefaultsSettingsBridge(.standard))
                                   // the queue restored, paused; the engine's roots are
                                   // Swift's roots exactly, and its settings are the
                                   // phone's defaults (nil takes the platform's own)
play() / pause() / togglePlayPause() / nextTrack() / previousTrack()
seek(seconds:) / setSpeed(_:) / toggleShuffle() / cycleRepeat()
setVolume(level:) / getVolume()
playSongs(songsJson: ... )         // Song JSON, camelCase; only id+title required
adopt(songsJson:currentId:index:positionSeconds:source:stationJson:uploading:)
registerPlaybackListener(myListener) // onPlayback(snapshotJson:)
spectrumSnapshot() / spectrumSampleRate() / spectrumReceiving() / spectrumMediaTime()
                                   // the visualiser's ring, read once a frame
```

## Gates

- **Device-only**: nothing in the core needs a real device; the simulator covers
  every export. AVAudioSession setup stays on the Swift side, as it is.
- **The `-sim` triple**: rust's `aarch64-apple-ios-sim` is rejected by
  signalsmith-stretch's bindgen (the VM's clang knows `ios-simulator`, not
  `ios-sim`). `build.sh` builds the sim target with
  `BINDGEN_EXTRA_CLANG_ARGS="--target=arm64-apple-ios-simulator"`; the device
  targets need no override.
- **Bindings vs exports**: regenerate after any `#[uniffi::export]` change --
  the checksums in `uniffiEnsureMusicFfiInitialized` fail the app's launch, not
  the build, on a mismatch.
- **The x86_64 simulator slice** (12-08): the Release configuration builds every
  simulator slice, but the core ships only an `aarch64-apple-ios-sim` library, so
  the x86_64 slice links against nothing ("Undefined symbols for architecture
  x86_64"). Pass `EXCLUDED_ARCHS=x86_64` -- unconditional, since the conditional
  `EXCLUDED_ARCHS[sdk=iphonesimulator*]=x86_64` is mangled by the remote zsh.
- **A stale module cache**: after an OOM/VM restart the precompiled modules can go
  stale ("malformed or corrupted precompiled file ... could not find file
  ...AVAnimation.h"); clear `ModuleCache.noindex` and
  `Build/Intermediates.noindex/SwiftExplicitPrecompiledModules` and rebuild.
- **The simulator's registration** (12-08): the 27.2 device's `lsd` spins on every
  app registration under a2x -- the service is wedged, not the build (a minimal test
  app times out the same way). The documented remedies are in `the server:~/duo-sim/MUSIC-DEV.md`
  (the CoreSimulatorService bootout, the VM restart); on-simulator testing waits on them.
  The branch's gate stays the Release xcodebuild green + the Rust tests.