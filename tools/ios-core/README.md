# The Rust core on the phone

`build.sh` (run on a Mac with Xcode and rustup's iOS targets) builds what the iPhone app
needs from `rust/`:

| Output | Used by |
| --- | --- |
| `rust/ios/libs/sim/libmusic_ffi.a` | the simulator's Music target |
| `rust/ios/libs/aarch64-apple-ios/libmusic_ffi.a` | the phone's Music target |
| `App/Generated/MusicFFI/music_ffi.swift` | the bindings; compiled with the app |
| `App/Generated/MusicFFI/music_ffiFFI.h` + `.modulemap` | the bindings' C side |

```sh
tools/ios-core/build.sh                       # simulator (arm64 + x86_64) and phone
MUSIC_IOS_TARGETS=device tools/ios-core/build.sh   # the phone's alone
MUSIC_IOS_TARGETS=sim tools/ios-core/build.sh      # the simulator's, both architectures
MUSIC_IOS_TARGETS=sim-x86 tools/ios-core/build.sh  # an Intel Mac's simulator alone
MUSIC_IOS_TARGETS=sim-arm tools/ios-core/build.sh  # an Apple silicon Mac's simulator alone
MUSIC_IOS_PROFILE=debug tools/ios-core/build.sh    # a debug core (default: release)
```

`CARGO_TARGET_DIR` is honoured, so CI keeps one build folder between runs and compiles
only what changed. The bindings are read from the library just built
(`crates/uniffi-bindgen`, a crate of its own), so the core is never compiled a second time
for the build machine.

The static libraries are gitignored (build products); the three generated files are
committed, so the app builds without running this first.

## The Xcode project

`App/` is a filesystem-synchronized group, so the files in `App/Generated/MusicFFI/` need no
project-file edit. The **Music** target, and **MusicTests** whose sources it hosts, have:

1. `SWIFT_INCLUDE_PATHS` with `App/Generated/MusicFFI`, and `OTHER_SWIFT_FLAGS` with
   `-Xcc -fmodule-map-file=$(SRCROOT)/App/Generated/MusicFFI/music_ffiFFI.modulemap`: the
   bindings `import music_ffiFFI`, and the include path alone does not make the Clang module
   discoverable ("cannot find type 'RustBuffer'").
2. On Music, the matching `libmusic_ffi.a`: SDK-conditional `LIBRARY_SEARCH_PATHS`
   (simulator -> `rust/ios/libs/sim`, device -> `rust/ios/libs/aarch64-apple-ios`) and
   `OTHER_LDFLAGS` with `-lmusic_ffi -lc++` (the stretch wrapper is C++).

## Gates

- **The `-sim` triple**: rust's `aarch64-apple-ios-sim` is rejected by signalsmith-stretch's
  bindgen (clang knows `ios-simulator`, not `ios-sim`), so `build.sh` passes
  `BINDGEN_EXTRA_CLANG_ARGS="--target=arm64-apple-ios-simulator"`.
- **Bindings vs exports**: regenerate after any `#[uniffi::export]` change. The checksums in
  `uniffiEnsureMusicFfiInitialized` fail the app's launch, not the build, on a mismatch.
- **A stale module cache**: after a crash the precompiled modules can go stale ("malformed or
  corrupted precompiled file"); clear `ModuleCache.noindex` and
  `Build/Intermediates.noindex/SwiftExplicitPrecompiledModules` and build again.
