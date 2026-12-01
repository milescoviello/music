import Foundation

enum RepeatMode: String, Codable, Sendable, CaseIterable {
    case off, all, one

    var symbol: String {
        switch self {
        case .off, .all: return "repeat"
        case .one: return "repeat.1"
        }
    }

    var next: RepeatMode {
        switch self {
        case .off: return .all
        case .all: return .one
        case .one: return .off
        }
    }
}

/// The logical queue, independent of AVFoundation.
///
/// Shuffle is stored as a **permutation** rather than a shuffled copy of the array.
/// That makes un-shuffling exact, keeps "Up Next" stable across toggles, and keeps
/// the snapshot small.
struct PlaybackQueue: Codable, Sendable {
    /// Always the original, unshuffled order.
    var tracks: [Song] = [] { didSet { listID = UUID() } }
    /// A permutation of indices into `tracks`; the identity when unshuffled.
    var order: [Int] = [] { didSet { listID = UUID() } }
    /// Index into `order`, not into `tracks`.
    var position: Int = 0
    var repeatMode: RepeatMode = .off
    var isShuffled: Bool = false { didSet { listID = UUID() } }
    /// "Glass Harbor", "Road Trip" -- shown in the player as the source of the queue.
    var sourceDescription: String = "" { didSet { listID = UUID() } }
    /// Index into `tracks` of the last song put in with Play Next or Add to Up Next:
    /// where the next Add to Up Next goes. Optional so a queue saved before it existed
    /// still decodes.
    var lastAddedTrackIndex: Int? { didSet { listID = UUID() } }
    /// Set when the queue is a station, which tops itself up as it plays.
    var station: Station? { didSet { listID = UUID() } }
    /// How many of `tracks` the queue was started with: the album or playlist itself.
    /// Those at this index and above were added after -- Play Next, Add to Up Next, Add
    /// to Queue, picks -- which is what lets shuffling leave them where they were put.
    /// Optional so a queue saved before it still decodes, read as "nothing added".
    var baseCount: Int?

    /// Changes whenever the list does: the tracks, their order, or anything kept with
    /// them. Never for `position` or `repeatMode`, which change every track and with a
    /// tap. It is how the store knows whether the long part of the queue, which can be
    /// tens of thousands of songs, has to be written again, and how sync knows whether
    /// to upload it. Not saved in the queue's own coding: the store keeps it beside it.
    var listID = UUID()

    private enum CodingKeys: String, CodingKey {
        case tracks, order, position, repeatMode, isShuffled, sourceDescription, lastAddedTrackIndex, station
        case baseCount
    }

    var isEmpty: Bool { tracks.isEmpty }

    var current: Song? {
        guard order.indices.contains(position) else { return nil }
        let index = order[position]
        return tracks.indices.contains(index) ? tracks[index] : nil
    }

    func upcoming(_ count: Int) -> [Song] {
        guard !order.isEmpty else { return [] }
        let start = position + 1
        guard start < order.count else { return [] }
        return order[start..<min(start + count, order.count)].map { tracks[$0] }
    }

    /// How many tracks follow the current one — without building them, which for a
    /// 28,000-track queue is what made checking it four times a second expensive.
    var upNextCount: Int { max(order.count - position - 1, 0) }
    var hasUpNext: Bool { upNextCount > 0 }

    /// Everything after the current track, for the queue view.
    var upNext: [Song] {
        upcoming(max(order.count - position - 1, 0))
    }

    /// What already played, oldest first: the queue view's Earlier tab.
    var earlier: [Song] {
        guard position > 0, position <= order.count else { return [] }
        return order[0..<position].compactMap { tracks.indices.contains($0) ? tracks[$0] : nil }
    }

    /// Plexamp offers Add to Up Next only once something has been added and is still to
    /// come: before that, "after the last thing you added" means nothing.
    var canAddToUpNext: Bool {
        upNextInsertionPoint != nil
    }

    /// The order index after which Add to Up Next inserts, when there is one.
    private var upNextInsertionPoint: Int? {
        guard let lastAddedTrackIndex,
              let orderIndex = order.firstIndex(of: lastAddedTrackIndex),
              orderIndex >= position
        else { return nil }
        return orderIndex
    }

    /// How a shuffle orders the indices it is given: `SmartShuffle`, when that is the
    /// setting. Nil is the plain random shuffle.
    typealias Ordering = (_ indices: [Int], _ tracks: [Song]) -> [Int]

    static func make(
        tracks: [Song],
        startingAt index: Int,
        shuffled: Bool,
        source: String,
        repeatMode: RepeatMode = .off,
        station: Station? = nil,
        ordering: Ordering? = nil
    ) -> PlaybackQueue {
        var queue = PlaybackQueue(
            tracks: tracks,
            order: Array(tracks.indices),
            position: 0,
            repeatMode: repeatMode,
            isShuffled: false,
            sourceDescription: source,
            station: station
        )
        queue.position = queue.order.firstIndex(of: index) ?? 0
        queue.baseCount = tracks.count

        // `keepingCurrent: false` on purpose. Pressing Shuffle should start on a
        // random track; keeping the current one pinned it to position 0, so shuffle
        // always began with track 1 and only the rest was random. Toggling shuffle
        // *during* playback is the opposite case and still keeps the current track --
        // see `toggleShuffle`.
        if shuffled { queue.shuffle(keepingCurrent: false, ordering: ordering) }
        return queue
    }

    /// The songs added after the queue began that come straight after the track playing:
    /// what Play Next and Add to Up Next put there, in their order.
    private var addedUpNext: [Int] {
        let base = baseCount ?? tracks.count
        guard order.indices.contains(position) else { return [] }
        return Array(order.dropFirst(position + 1).prefix { $0 >= base })
    }

    /// With `keepingCurrent`, what was added to come next stays next, in its order, and
    /// everything else is shuffled behind it. Shuffling it in with the rest scattered
    /// songs chosen to play next across the whole queue.
    mutating func shuffle(keepingCurrent: Bool, ordering: Ordering? = nil) {
        guard !order.isEmpty else { return }

        let songs = tracks
        let arrange = { (indices: [Int]) in ordering?(indices, songs) ?? indices.shuffled() }
        let currentTrackIndex = order.indices.contains(position) ? order[position] : nil
        if keepingCurrent, let currentTrackIndex {
            let kept = [currentTrackIndex] + addedUpNext
            let keptSet = Set(kept)
            order = kept + arrange(tracks.indices.filter { !keptSet.contains($0) })
        } else {
            order = arrange(Array(tracks.indices))
        }
        position = 0
        isShuffled = true
    }

    /// The songs still to come, after the one playing and what was added to come next, as
    /// song ids in their order: what Smooth Shuffle sends the sonic service to put in order.
    var upcomingShuffledIDs: [String] {
        guard isShuffled, order.indices.contains(position) else { return [] }
        return order.dropFirst(position + 1 + addedUpNext.count).map { tracks[$0].id }
    }

    /// The songs still to come put in the order of `ids`, Smooth Shuffle's answer, which
    /// arrives a moment after the shuffle it reorders. Every one of them must be there, as
    /// many times as in the queue; anything else means the queue changed meanwhile, and
    /// nothing moves. True when it was applied.
    @discardableResult
    mutating func reorderUpcoming(_ ids: [String]) -> Bool {
        guard isShuffled, order.indices.contains(position) else { return false }
        let start = position + 1 + addedUpNext.count
        let upcoming = Array(order.dropFirst(start))
        guard ids.count == upcoming.count, !upcoming.isEmpty else { return false }
        var waiting: [String: [Int]] = [:]
        for trackIndex in upcoming.reversed() { waiting[tracks[trackIndex].id, default: []].append(trackIndex) }
        var reordered: [Int] = []
        reordered.reserveCapacity(ids.count)
        for id in ids {
            guard let trackIndex = waiting[id]?.popLast() else { return false }
            reordered.append(trackIndex)
        }
        order = Array(order.prefix(start)) + reordered
        return true
    }

    /// Back to the album's or playlist's own order from the track playing, with what was
    /// added to come next still straight after it. Rebuilt from the track order alone,
    /// those songs -- added last, so numbered last -- went to the very end.
    mutating func unshuffle() {
        guard isShuffled else { return }
        let currentTrackIndex = order.indices.contains(position) ? order[position] : 0
        let added = addedUpNext
        let addedSet = Set(added)
        var rebuilt = tracks.indices.filter { !addedSet.contains($0) }
        let at = rebuilt.firstIndex(of: currentTrackIndex) ?? 0
        rebuilt.insert(contentsOf: added, at: min(at + 1, rebuilt.count))
        order = rebuilt
        position = at
        isShuffled = false
    }

    /// `songs` with each recording once: a second copy of one -- the other library's,
    /// under another id (`Song.isSameRecording`) -- left out, and `index` moved with the
    /// song it pointed at, to the copy kept when it was the one left out. The same id twice
    /// is kept: a playlist that repeats a song means to.
    ///
    /// Lists can hold both copies: a starred song is starred in both libraries, a playlist
    /// or a smart one ("Recently Played") lists whichever copy was played, and playing one
    /// played the song twice, 50 minutes apart (11-10).
    static func oneCopyEach(_ songs: [Song], startingAt index: Int) -> (songs: [Song], index: Int) {
        var firstByRecording: [String: Int] = [:]
        var kept: [Song] = []
        var placed: [Int] = []
        for song in songs {
            let recording = PlaylistMembership.recording(song)
            if let first = firstByRecording[recording], kept[first].id != song.id, song.isSameRecording(as: kept[first]) {
                placed.append(first)
                continue
            }
            if firstByRecording[recording] == nil { firstByRecording[recording] = kept.count }
            placed.append(kept.count)
            kept.append(song)
        }
        return (kept, placed.indices.contains(index) ? placed[index] : 0)
    }

    /// Advances honouring the repeat mode. Returns false when the queue is done.
    mutating func advance() -> Bool {
        guard !order.isEmpty else { return false }

        switch repeatMode {
        case .one:
            return true // same track; the player seeks to zero
        case .off:
            guard position + 1 < order.count else { return false }
            position += 1
            return true
        case .all:
            position = (position + 1) % order.count
            return true
        }
    }

    mutating func rewind() -> Bool {
        guard !order.isEmpty else { return false }
        if position > 0 {
            position -= 1
            return true
        }
        if repeatMode == .all {
            position = order.count - 1
            return true
        }
        return false
    }

    /// Where the player has got to when it moved on to `songID` by itself: the first
    /// time the song comes up *after* the current track, wrapping round for repeat-all.
    ///
    /// Not simply its first place in the queue. A song in the queue twice -- a playlist
    /// that repeats one, or one added again with Play Next -- sent the position back to
    /// the earlier copy, and everything between the two played again.
    func orderIndex(following songID: String) -> Int? {
        let matches = { (index: Int) -> Bool in
            self.tracks.indices.contains(self.order[index]) && self.tracks[self.order[index]].id == songID
        }
        let after = order.indices.contains(position) ? position + 1 : 0
        return (after..<order.count).first(where: matches) ?? (0..<min(after, order.count)).first(where: matches)
    }

    mutating func jump(toOrderIndex index: Int) {
        guard order.indices.contains(index) else { return }
        position = index
    }

    /// Plexamp's Play Next: straight after the current track, ahead of anything added
    /// before.
    ///
    /// The end of what was added before stays the place Add to Up Next goes next: these
    /// went in ahead of it, so it is still further down. Taking these as the last thing
    /// added put the next Add to Up Next ahead of the earlier additions.
    mutating func insertNext(_ songs: [Song]) {
        let pending = upNextInsertionPoint.map { order[$0] }
        insert(songs, afterOrderIndex: position)
        if let pending { lastAddedTrackIndex = pending }
    }

    /// Plexamp's Add to Up Next: after the last thing added, so a run of additions plays
    /// in the order it was made — and straight after the current track when nothing
    /// added is still to come.
    mutating func addToUpNext(_ songs: [Song]) {
        insert(songs, afterOrderIndex: upNextInsertionPoint ?? position)
    }

    /// Plexamp's Add to Queue: the very end. Deliberately not an "addition" for Add to
    /// Up Next's purposes — that would push the next one to the end as well.
    mutating func append(_ songs: [Song]) {
        guard !songs.isEmpty else { return }
        let insertAt = tracks.count
        tracks.append(contentsOf: songs)
        order.append(contentsOf: Array(insertAt..<tracks.count))
    }

    private mutating func insert(_ songs: [Song], afterOrderIndex index: Int) {
        guard !songs.isEmpty else { return }
        let insertAt = tracks.count
        tracks.append(contentsOf: songs)
        let newIndices = Array(insertAt..<tracks.count)
        order.insert(contentsOf: newIndices, at: min(index + 1, order.count))
        lastAddedTrackIndex = newIndices.last
    }

    /// A Guest DJ's picks: placed where the DJ says, and not "additions" as far as Add to
    /// Up Next is concerned — those are yours.
    mutating func insertPicks(_ songs: [Song], afterOrderIndex index: Int) {
        let yours = lastAddedTrackIndex
        insert(songs, afterOrderIndex: index)
        lastAddedTrackIndex = yours
    }

    /// Removes every upcoming occurrence of these songs — a DJ's picks, when the DJ
    /// leaves. What already played, and what is playing, stay.
    mutating func removeUpcoming(ids: Set<String>) {
        guard !ids.isEmpty else { return }
        for index in stride(from: order.count - 1, to: position, by: -1) {
            let track = order[index]
            if tracks.indices.contains(track), ids.contains(tracks[track].id) {
                remove(atOrderIndex: index)
            }
        }
    }

    /// Plexamp's Clear Play Queue: everything goes except the track playing, which plays on.
    mutating func clearAllButCurrent() {
        guard let current else {
            self = PlaybackQueue(repeatMode: repeatMode)
            return
        }
        tracks = [current]
        order = [0]
        position = 0
        isShuffled = false
        lastAddedTrackIndex = nil
        baseCount = 1
    }

    mutating func remove(atOrderIndex index: Int) {
        guard order.indices.contains(index) else { return }
        let trackIndex = order.remove(at: index)

        // The track has to leave `tracks` as well, not just the running order.
        // `unshuffle()` rebuilds the order from `tracks.indices`, so leaving it behind
        // meant every song removed from the queue came back the moment shuffle was
        // switched off. Found by a test, not by use.
        guard tracks.indices.contains(trackIndex) else { return }
        tracks.remove(at: trackIndex)
        // One fewer of the original songs, so what was added still starts where it did.
        if let base = baseCount, trackIndex < base { baseCount = base - 1 }

        // Every remaining index above the removed one now points one slot too high.
        order = order.map { $0 > trackIndex ? $0 - 1 : $0 }
        if let last = lastAddedTrackIndex {
            lastAddedTrackIndex = last == trackIndex ? nil : (last > trackIndex ? last - 1 : last)
        }

        if index < position { position -= 1 }
        position = min(position, max(order.count - 1, 0))
    }

    /// `destination` counts as SwiftUI's `onMove` does: the slot *before* the row is
    /// lifted out, so moving a row down one is `source + 2` and to the end is
    /// `order.count`. Both callers pass it that way -- the iPhone's drag and the Linux
    /// queue's Move Down -- and reading it as a slot *after* the lift put every row
    /// dragged down one place lower than where it was dropped.
    ///
    /// Whatever is playing stays playing: `position` follows its track if the move
    /// passes it, instead of pointing at whichever track lands in its slot.
    mutating func move(fromOrderIndex source: Int, toOrderIndex destination: Int) {
        guard order.indices.contains(source) else { return }
        let playing = order.indices.contains(position) ? order[position] : nil
        let value = order.remove(at: source)
        let insertAt = destination > source ? destination - 1 : destination
        order.insert(value, at: max(0, min(insertAt, order.count)))
        if let playing, let index = order.firstIndex(of: playing) { position = index }
    }
}

/// A saved queue: the queue plus where we were in the current track. Also the format the
/// whole queue was once written in, as one file, which `PlaybackQueueStore` still reads.
struct QueueSnapshot: Codable, Sendable {
    var queue: PlaybackQueue
    var positionSeconds: Double
    var savedAt: Date
}

/// Persists the queue so a relaunch resumes where you were.
///
/// In two files, because the queue is two very different things. The list -- every
/// track, the order, what it was started from -- can be tens of thousands of songs and
/// changes only when the queue is edited. Where it has got to -- the position, the
/// seconds into the track, the repeat mode -- changes on every track and every pause.
/// Written as one file, all of it was encoded and written for each of those: several
/// megabytes for a smart playlist of the whole library, every few minutes. Now the list
/// is written when its `listID` differs from the one on disk, and the position always,
/// which is a few dozen bytes.
///
/// The list is written first, and the position names the list it belongs to. A crash
/// between the two leaves a position for the previous list; on loading, that position
/// is found again in the new list by the current song's id, which is as close as it can
/// be got.
actor PlaybackQueueStore {
    private let listURL: URL
    private let positionURL: URL
    /// Where the whole queue used to be written. Read when the two files are not there
    /// yet, so the queue survives the update, and deleted once they are.
    private let legacyURL: URL?
    /// The list on disk, so an unchanged one is not written again.
    private var writtenListID: UUID?

    init(directory: URL, legacyURL: URL? = nil) {
        listURL = directory.appendingPathComponent("queue-list.json")
        positionURL = directory.appendingPathComponent("queue-position.json")
        self.legacyURL = legacyURL
    }

    /// Everything kept with the tracks: what changes only when the list does.
    private struct SavedList: Codable {
        var id: UUID
        var tracks: [Song]
        var order: [Int]
        var isShuffled: Bool
        var sourceDescription: String
        var lastAddedTrackIndex: Int?
        var station: Station?
        /// Optional: lists saved before it read as "nothing added".
        var baseCount: Int?
    }

    private struct SavedPosition: Codable {
        var listID: UUID
        var position: Int
        /// To find the position again if the list on disk is not the one it was saved
        /// with.
        var currentID: String?
        var repeatMode: RepeatMode
        var positionSeconds: Double
        var savedAt: Date
    }

    func load() -> QueueSnapshot? {
        guard let listData = try? Data(contentsOf: listURL),
              let list = try? JSONDecoder().decode(SavedList.self, from: listData)
        else { return loadLegacy() }

        let saved = (try? Data(contentsOf: positionURL))
            .flatMap { try? JSONDecoder().decode(SavedPosition.self, from: $0) }

        var queue = PlaybackQueue(
            tracks: list.tracks,
            order: list.order,
            position: 0,
            repeatMode: saved?.repeatMode ?? .off,
            isShuffled: list.isShuffled,
            sourceDescription: list.sourceDescription,
            lastAddedTrackIndex: list.lastAddedTrackIndex,
            station: list.station,
            baseCount: list.baseCount
        )
        // Whether the saved position still points at the track it was saved on.
        var isSameTrack = false
        if let saved {
            if saved.listID == list.id {
                queue.position = saved.position
                isSameTrack = true
            } else if let currentID = saved.currentID,
                      let index = queue.order.firstIndex(where: {
                          queue.tracks.indices.contains($0) && queue.tracks[$0].id == currentID
                      }) {
                queue.position = index
                isSameTrack = true
            }
        }
        queue.position = min(max(queue.position, 0), max(queue.order.count - 1, 0))
        queue.listID = list.id
        writtenListID = list.id

        return QueueSnapshot(
            queue: queue,
            // Seconds into a track only mean something for the track they were saved for.
            positionSeconds: isSameTrack ? saved?.positionSeconds ?? 0 : 0,
            savedAt: saved?.savedAt ?? .distantPast
        )
    }

    private func loadLegacy() -> QueueSnapshot? {
        guard let legacyURL, let data = try? Data(contentsOf: legacyURL) else { return nil }
        return try? JSONDecoder().decode(QueueSnapshot.self, from: data)
    }

    func save(_ snapshot: QueueSnapshot) {
        let queue = snapshot.queue
        if queue.listID != writtenListID {
            let list = SavedList(
                id: queue.listID,
                tracks: queue.tracks,
                order: queue.order,
                isShuffled: queue.isShuffled,
                sourceDescription: queue.sourceDescription,
                lastAddedTrackIndex: queue.lastAddedTrackIndex,
                station: queue.station,
                baseCount: queue.baseCount
            )
            // Atomic: a crash mid-write must not leave a half-written queue.
            guard let data = try? JSONEncoder().encode(list),
                  (try? data.write(to: listURL, options: .atomic)) != nil
            else { return }
            writtenListID = queue.listID
        }

        let position = SavedPosition(
            listID: queue.listID,
            position: queue.position,
            currentID: queue.current?.id,
            repeatMode: queue.repeatMode,
            positionSeconds: snapshot.positionSeconds,
            savedAt: snapshot.savedAt
        )
        guard let data = try? JSONEncoder().encode(position),
              (try? data.write(to: positionURL, options: .atomic)) != nil
        else { return }

        if let legacyURL { try? FileManager.default.removeItem(at: legacyURL) }
    }

    func clear() {
        for url in [listURL, positionURL] + (legacyURL.map { [$0] } ?? []) {
            try? FileManager.default.removeItem(at: url)
        }
        writtenListID = nil
    }
}
