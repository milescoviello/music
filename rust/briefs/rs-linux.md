TASK: You are rs-linux. Port the Linux desktop app's UI and platform layer to `rust/apps/music-linux`
(gtk4-rs + libadwaita), binary `music`, so it looks and acts EXACTLY like today's Swift desktop app.
Your Swift sources: Linux/Sources/MusicLogic/UI/** (every page, pane, component, visualizer canvas, video views,
settings pages), Linux/Sources/MusicLogic/GTK/** (the hand-written GTK layer: style, lists, menus, drag and drop,
drawing, observation), Linux/Sources/MusicLogic/Platform/{AppDelegate, ArtworkStore, PlaylistArtwork, Navigator,
NowPlayingCenter (MPRIS), Keychain, Reachability, ScreenAwake, Texture, Updater, VideoEngine,
AudioSessionCoordinator, MusicIntents, FoundationGaps}.swift, Linux/Sources/music/main.swift, and the resources in
Linux/Resources (CSS, icons, fonts, the .desktop file: use them from there, don't fork them).
Behaviour to keep: single instance (starting `music` again opens the window in the running process), `music
--headless`, the engine file, test-copy switches, every page and menu, keyboard shortcuts, drag and drop, visualizers
(GL shaders as today), lyrics pane, video, settings, remote/devices pages, the question dialog for handoff.
WHY: the owner likes the Linux app's look ("i like the original more"): it must not change at all.
HOW TO COMPARE: run the reference Swift app (a COPY of ~/.local/bin/music in your own folder, still named `music`)
and your Rust build side by side in nested KWin sessions (PORT.md "Seeing the apps"), with the same test-copy data,
and compare screenshots screen by screen at the same window size. Keep a checklist of every screen in your progress
file with its status.
DEPENDENCIES: rs-core (models, clients, stores) and rs-engine (playback controller, queue, remote) build the logic
you display. Start with the app shell, the style layer, the reusable components and the page layouts on sample
data; merge qwen/rs-core / qwen/rs-engine as their APIs land (they will message you) and wire pages to the real
services. Ask them for what you need (wsx agent send --workspace music/<slug> primary "...").
START: read Linux/Sources/MusicLogic/UI/App/{MusicApplication,Shell,Navigation}.swift, GTK/{Style,Widget,Lists}.swift,
and Linux/Resources; get a window with the real CSS showing in a nested KWin.
