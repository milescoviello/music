// From a file-scope function the unqualified name resolves to the generated global; from
// inside `RustPlaybackController`, whose methods carry the same names, it would recurse.

/// Module-qualified: POSIX `pause()` (unistd.h, via Foundation's Darwin module) is
/// otherwise an equally good match for the bare name.
func transportPause() { Music.pause() }
func setVideoModeEngine(_ on: Bool) { setVideoMode(on: on) }
func registerPhoneHooksEngine(_ hooks: PhoneHooksBridge) { registerPhoneHooks(hooks: hooks) }
func setSleepAtTrackEndEngine(_ mode: String, albumID: String?) { setSleepAtTrackEnd(mode: mode, albumId: albumID) }
func registerVideoFollowerEngine(_ follower: VideoFollowerBridge) { registerVideoFollower(follower: follower) }
func useEngineCredentials(baseUrl: String?, username: String, password: String) {
    Music.useCredentials(baseUrl: baseUrl, username: username, password: password)
}
func transportResume() { play() }
func togglePlayPauseEngine() { togglePlayPause() }
func startOverEngine() { startOver() }
func clearQueueEngine() { clearQueue() }
func toggleShuffleEngine() { toggleShuffle() }
func cycleRepeatEngine() { cycleRepeat() }
func setNetworkEngine(_ network: String) { setNetwork(network: network) }
func streamingSettingsChangedEngine() { streamingSettingsChanged() }
func transitionSettingsChangedEngine() { transitionSettingsChanged() }
func serverWentSilentEngine() { serverWentSilent() }
func endFollowingEngine() { endFollowing() }
func persistNowEngine(uploading: Bool) { persistNow(uploading: uploading) }
func controlLocallyEngine() { controlLocally() }
func endVideoEngine(resumingAt: Double?, play: Bool) { endVideo(resumingAt: resumingAt, play: play) }
func videoFinishedEngine() { videoFinished() }
func mirrorVideoEngine(elapsed: Double, duration: Double, playing: Bool, buffering: Bool) {
    mirrorVideo(elapsed: elapsed, duration: duration, playing: playing, buffering: buffering)
}
func skipEngine(seconds: Double) { skip(seconds: seconds) }
func jumpEngine(index: Int64) { jump(index: index) }
func removeFromQueueEngine(index: Int64) { removeFromQueue(index: index) }
func moveInQueueEngine(source: Int64, destination: Int64) { moveInQueue(source: source, destination: destination) }
func moveToEndEngine(index: Int64) { moveToEnd(index: index) }
func dismissTroubleEngine(songId: String, title: String, step: String) {
    dismissTrouble(songId: songId, title: title, step: step)
}
func seekEngine(seconds: Double) { seek(seconds: seconds) }
func setSpeedEngine(speed: Float) { setSpeed(speed: speed) }
func sourceChangedEngine(songId: String) { sourceChanged(songId: songId) }
func fadeOutAndPauseEngine(seconds: Double) { fadeOutAndPause(seconds: seconds) }
func notePressStepEngine(step: String) { notePressStep(step: step) }
func releaseEngine(device: String?) { release(device: device) }
func followEngine(index: Int64, seconds: Double) { follow(index: index, seconds: seconds) }
func showFollowedEngine(seconds: Double, playing: Bool) { showFollowed(seconds: seconds, playing: playing) }
func adoptEngine(songsJson: String, currentId: String?, index: Int64, positionSeconds: Double, source: String, stationJson: String?, uploading: Bool) {
    adopt(songsJson: songsJson, currentId: currentId, index: index, positionSeconds: positionSeconds, source: source, stationJson: stationJson, uploading: uploading)
}
func controlEngine(link: RemoteLinkBridge) { control(link: link) }
func mirrorEngine(queueJson: String, isPlaying: Bool, isBuffering: Bool, canAddToUpNext: Bool, duration: Double, speed: Float, elapsed: Double) {
    mirror(queueJson: queueJson, isPlaying: isPlaying, isBuffering: isBuffering, canAddToUpNext: canAddToUpNext, duration: duration, speed: speed, elapsed: elapsed)
}
func beginVideoEngine(standIn: VideoStandInBridge, showingJson: String?) {
    beginVideo(standIn: standIn, showingJson: showingJson)
}
func insertPicksEngine(songsJson: String, afterOrderIndex: Int64) {
    insertPicks(songsJson: songsJson, afterOrderIndex: afterOrderIndex)
}
func removeUpcomingEngine(ids: [String]) { removeUpcoming(ids: ids) }
