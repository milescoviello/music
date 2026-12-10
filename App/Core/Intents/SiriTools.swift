import AppIntents
import Foundation

// The intents Siri can call as tools on iOS 27.3 and later (Siri AI). Siri picks one from what
// was said by its title and description, and fills its parameters by theirs, with no set phrase
// and without opening the app. Once an app has any tool, Siri no longer uses its App Shortcuts
// (`MusicShortcuts`; they stay for Spotlight and the Action button), so every intent they offer
// is a tool here too. Siri's tools find music only in Spotlight, which `SpotlightLibrary` fills.
// Only the conformance needs 27.3: on earlier versions the intents are Shortcuts actions as before.

@available(iOS 27.3, *) extension PlayLibraryItemIntent: ToolIntent {}
@available(iOS 27.3, *) extension ShuffleLibraryItemIntent: ToolIntent {}
@available(iOS 27.3, *) extension QueueLibraryItemIntent: ToolIntent {}
@available(iOS 27.3, *) extension PlayOnDeviceIntent: ToolIntent {}
@available(iOS 27.3, *) extension PlayHeavyRotationIntent: ToolIntent {}
@available(iOS 27.3, *) extension PlayMadeForYouIntent: ToolIntent {}
@available(iOS 27.3, *) extension PlayFavouritesIntent: ToolIntent {}
@available(iOS 27.3, *) extension ShuffleMostPlayedIntent: ToolIntent {}
@available(iOS 27.3, *) extension ShuffleLibraryIntent: ToolIntent {}
@available(iOS 27.3, *) extension ResumeMusicIntent: ToolIntent {}
@available(iOS 27.3, *) extension ControlPlaybackIntent: ToolIntent {}
@available(iOS 27.3, *) extension SongActionIntent: ToolIntent {}
@available(iOS 27.3, *) extension RateSongIntent: ToolIntent {}
@available(iOS 27.3, *) extension SleepTimerIntent: ToolIntent {}
@available(iOS 27.3, *) extension AskMusicIntent: ToolIntent {}
@available(iOS 27.3, *) extension GetMusicIntent: ToolIntent {}
@available(iOS 27.3, *) extension MostPlayedSongsIntent: ToolIntent {}
@available(iOS 27.3, *) extension CreatePlaylistIntent: ToolIntent {}
