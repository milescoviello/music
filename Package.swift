// swift-tools-version: 6.0
import Foundation
import PackageDescription

// The pure logic of the iPhone app, tested with `swift test` on macOS: no simulator, no
// second Xcode target, and no risk of a bad project-file edit breaking the app build. It
// compiles the *same* files the app compiles, listed explicitly rather than by directory:
// every file here must be Foundation-only, and naming them keeps a future UIKit import from
// silently breaking the test job. The app itself is built by Music.xcodeproj.

func logicPackage() -> Package {
    Package(
        name: "MusicLogic",
        platforms: [.macOS(.v15)],
        targets: [
            .target(
                name: "MusicLogic",
                path: "App/Core",
                sources: [
                    "Models.swift",
                    "Paths.swift",
                    "PlaybackQueue.swift",
                    "PlayTracker.swift",
                    "DownloadCatalog.swift",
                    "DownloadFolders.swift",
                    "LyricMatch.swift",
                    "MixEngine.swift",
                    "DSP.swift",
                    "StreamCacheIndex.swift",
                    "StreamingPolicy.swift",
                    "TrackShape.swift",
                    "SeekbarLevels.swift",
                    "Autoplay.swift",
                    "GuestDJ.swift",
                    "Stations.swift",
                    "LibraryFacets.swift",
                    "Charts.swift",
                    "HomeLayout.swift",
                    "HomeModel.swift",
                    "HomeSource.swift",
                    "ForgottenFavourites.swift",
                    "SearchRanking.swift",
                    "PlayCounts.swift",
                    "AlbumEdition.swift",
                    "NameOrder.swift",
                    "SearchVocabulary.swift",
                    "SleepTimer.swift",
                    "PlaylistArrangement.swift",
                    "PlaylistMembership.swift",
                    "PlaylistHolding.swift",
                    "FetchRetry.swift",
                    "SettingsLog.swift",
                    "SkipMemory.swift",
                    "SmartShuffle.swift",
                    "SpotlightContents.swift",
                    "Recap.swift",
                    "RecapStories.swift",
                    "Usage.swift",
                    "ServerRoute.swift",
                    "EqualizerProfiles.swift",
                    "ListeningShape.swift",
                    "ListeningInsights.swift",
                    "ListeningCalendar.swift",
                    "MostPlayed.swift",
                    "SkipStats.swift",
                    "CoverPlaceholder.swift",
                    "LibraryScope.swift",
                    "LibraryFilter.swift",
                    "RecentPlays.swift",
                    "SonicClient.swift",
                    "SonicClient+Taste.swift",
                    "SonicClient+Words.swift",
                    "SyncSpacing.swift",
                    "SeekbarShape.swift",
                    "RadarCovers.swift",
                    "SongAbout.swift",
                    "HTTPFetch.swift",
                    "RemoteHTTPServer.swift",
                    "LogReport.swift",
                    "Diagnostics.swift",
                    "LogMark.swift",
                    "BeatMatch.swift",
                    "RhythmStore.swift",
                    "VisualizerHost.swift",
                    "VisualizerPalette.swift",
                    "Romanizer.swift",
                    "LyricsLanguage.swift",
                    "LyricsTiming.swift",
                    "SigningInfo.swift",
                    "MainGenre.swift",
                    "PlayMerge.swift",
                    "WordTiming.swift",
                    "WordTimingSession.swift",
                    "LyricsStore.swift",
                    "LyricsCleanup.swift",
                    "LyricTranslationStore.swift",
                    "DownloadLyrics.swift",
                    "OvernightWindow.swift",
                    "RemoteControl.swift",
                    "RemoteSignalPath.swift",
                    "RemoteCar.swift",
                    "RemoteCarNav.swift",
                    "QRCode.swift",
                    "RecordingMatch.swift",
                    "VideoClient.swift",
                    "GrabClient.swift",
                    "Opinions.swift",
                    "OpinionClient.swift",
                    "GrabItems.swift",
                    "SlskdMonitor.swift",
                    "PlayerDetails.swift",
                    "TrackAnalysis.swift",
                ]
            ),
            .target(
                name: "SharedLogic",
                path: "Shared",
                sources: ["AppGroup.swift"]
            ),
            .testTarget(
                name: "MusicLogicTests",
                dependencies: ["MusicLogic", "SharedLogic"],
                path: "Tests/MusicLogicTests"
            ),
        ]
    )
}

let package = logicPackage()
