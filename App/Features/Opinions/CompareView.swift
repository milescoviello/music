import SwiftUI

/// Two songs side by side, the better one picked, and the ranking the picks make
/// (`Opinions.Ranking`). Only ever opened by hand: nothing here asks on its own (decided,
/// 12-07). Both songs can be heard while choosing, through the player, the queue after them
/// as it was; moving between them is not counted as skipping (`isComparing`).
struct CompareView: View {
    @Environment(AppState.self) private var appState

    let scope: RankScope

    private enum Tab: String, CaseIterable { case pick = "Pick", ranking = "Ranking" }

    private struct Pair: Equatable {
        var a: Opinions.Item
        var b: Opinions.Item
    }

    @State private var tab = Tab.pick
    @State private var source: Opinions.Source
    @State private var songs: [Song] = []
    @State private var isLoading = false
    @State private var pair: Pair?
    /// The picks made here, newest last, with their pair, to take back.
    @State private var made: [(id: String, pair: Pair)] = []

    init(scope: RankScope) {
        self.scope = scope
        switch scope {
        case .all: _source = State(initialValue: .close)
        case .album: _source = State(initialValue: .album)
        case .artist: _source = State(initialValue: .artist)
        case .queue: _source = State(initialValue: .queue)
        }
    }

    private var opinions: OpinionStore { appState.opinions }
    private var player: RustPlaybackController { appState.player }

    private var sources: [Opinions.Source] {
        switch scope {
        case .all, .queue: return [.close, .played, .queue]
        case .album: return [.album, .close, .played, .queue]
        case .artist: return [.artist, .close, .played, .queue]
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            Picker("Show", selection: $tab) {
                ForEach(Tab.allCases, id: \.self) { Text($0.rawValue) }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal, Metrics.gutter)
            .padding(.vertical, 8)

            switch tab {
            case .pick: picking
            case .ranking: ranking
            }
        }
        // Undo and where the songs come from are on the page, under the choices: in the bar
        // they took the title's place on the Duo's outer screen (seen 12-07).
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
        .onChange(of: source) { next() }
        .onAppear { player.isComparing = true }
        .onDisappear { player.isComparing = false }
    }

    private var title: String {
        switch scope {
        case .all: return "Rank Songs"
        case let .album(album): return album.name
        case let .artist(artist): return artist.name
        case .queue: return "Compare With the Queue"
        }
    }

    // MARK: - Picking

    @ViewBuilder
    private var picking: some View {
        if let pair {
            ScrollView {
                VStack(spacing: 14) {
                    Text("Which is better?")
                        .font(.headline)
                    HStack(alignment: .top, spacing: 14) {
                        card(pair.a, wins: .a)
                        card(pair.b, wins: .b)
                    }
                    HStack(spacing: 12) {
                        Button("About the Same") { choose(.tie) }
                        Button("Can't Say") { choose(.skip) }
                    }
                    .buttonStyle(.bordered)
                    HStack(spacing: 16) {
                        sourceMenu
                        Button("Undo", systemImage: "arrow.uturn.backward") { undo() }
                            .disabled(made.isEmpty)
                    }
                    .font(.subheadline)
                    .buttonStyle(.borderless)
                    Text(counts)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .padding(Metrics.gutter)
                .animation(.snappy(duration: 0.2), value: pair)
            }
            .playerClearance()
        } else if isLoading {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ContentUnavailableView {
                Label("Nothing to Compare", systemImage: "rectangle.on.rectangle.slash")
            } description: {
                Text(emptyReason)
            } actions: {
                sourceMenu
            }
        }
    }

    /// Where the pairs come from: the phone's one menu for it.
    private var sourceMenu: some View {
        Menu {
            Picker("Songs From", selection: $source) {
                ForEach(sources, id: \.self) { Text($0.title).tag($0) }
            }
        } label: {
            Label("From \(source.title)", systemImage: "line.3.horizontal.decrease.circle")
        }
    }

    private var emptyReason: String {
        switch source {
        case .queue: return "Put some songs in the queue first."
        case .played: return "Songs show up here once you have played them a few times."
        case .close: return "Songs with a score show up here: rate a few, or pick from the most played."
        case .album, .artist: return "Not enough songs here to compare."
        }
    }

    private var counts: String {
        let picks = opinions.ledger.picks.filter { $0.result != .skip }.count
        let placed = opinions.ranking.order.count
        return "\(picks) pick\(picks == 1 ? "" : "s") · \(placed) song\(placed == 1 ? "" : "s") placed"
    }

    private func card(_ item: Opinions.Item, wins result: Opinions.Result) -> some View {
        let playing = player.currentSong?.id == item.id
        return VStack(spacing: 8) {
            // Held to a size that leaves the choices and Undo above the player bar on a phone
            // (the Duo's outer screen had them under it, 12-07).
            ArtworkImage(id: item.coverArt, size: .card, fallbackText: item.album ?? item.title)
                .aspectRatio(1, contentMode: .fit)
                .frame(maxWidth: 150)
                .overlay(alignment: .bottomTrailing) {
                    Button {
                        player.hear(Song(item: item))
                    } label: {
                        Image(systemName: playing && player.isPlaying ? "pause.fill" : "play.fill")
                            .font(.body)
                            .foregroundStyle(.white)
                            .frame(width: 40, height: 40)
                            .background(Circle().fill(.black.opacity(0.55)))
                            .padding(6)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(playing && player.isPlaying ? "Pause" : "Play \(item.title)")
                }
            if playing {
                HStack(spacing: 8) {
                    ProgressView(value: min(player.elapsed, Double(max(item.duration ?? 1, 1))),
                                 total: Double(max(item.duration ?? 1, 1)))
                    Button("+30s") { player.skip(by: 30) }
                        .font(.caption.weight(.semibold))
                        .buttonStyle(.borderless)
                }
            }
            Text(item.title)
                .font(.headline)
                .lineLimit(2)
                .multilineTextAlignment(.center)
            Text(item.artist ?? "")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            Button {
                choose(result)
            } label: {
                Text("This One").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
        }
        .frame(maxWidth: .infinity)
    }

    private func choose(_ result: Opinions.Result) {
        guard let pair else { return }
        let id = opinions.pick(pair.a, pair.b, result, from: source)
        made.append((id, pair))
        next()
    }

    private func undo() {
        guard let last = made.popLast() else { return }
        opinions.unpick(last.id)
        withAnimation { pair = last.pair }
    }

    // MARK: - Songs to pick from

    private func load() async {
        switch scope {
        case let .album(album):
            isLoading = true
            songs = (try? await appState.client.albumDetail(id: album.id).songs) ?? []
            isLoading = false
        case let .artist(artist):
            isLoading = true
            let theirs = (try? await appState.client.artistSongs(id: artist.id)) ?? []
            songs = await appState.radio.keeping(theirs, in: appState.scope.scope)
            isLoading = false
        case .all, .queue:
            break
        }
        if pair == nil { next() }
        // Picks made on another device since the last sync, before the next pair.
        await opinions.sync()
    }

    private func next() {
        let queue = player.queue
        let first = source == .queue ? queue.current.map(Opinions.Item.init(song:)) : nil
        let pool: [Opinions.Item]
        switch source {
        case .album, .artist: pool = opinions.pool(source, songs: songs)
        case .queue: pool = opinions.pool(.queue, songs: Array((queue.upNext + queue.earlier).prefix(500)))
        case .close, .played: pool = opinions.pool(source)
        }
        let found = opinions.nextPair(from: pool, first: first)
        withAnimation { pair = found.map { Pair(a: $0.0, b: $0.1) } }
    }

    // MARK: - The ranking

    private var ranking: some View {
        let all = opinions.ranked
        let here: Set<Opinions.Subject>? = songs.isEmpty ? nil : Set(songs.map { Opinions.Item(song: $0).subject })
        let shown = here.map { subjects in all.filter { subjects.contains($0.item.subject) } } ?? all
        let waiting = here.map { subjects in
            songs.map(Opinions.Item.init(song:)).filter { item in
                subjects.contains(item.subject) && opinions.ranking.score(of: item.subject) == nil
            }
        } ?? []
        return List {
            Group {
                if shown.isEmpty && waiting.isEmpty {
                    Text("Pick between songs to rank them: a song is placed after \(Opinions.Ranking.placedAt) picks.")
                        .foregroundStyle(.secondary)
                }
                if !shown.isEmpty {
                    Section {
                        ForEach(Array(shown.enumerated()), id: \.element.item.subject) { index, row in
                            rankRow(row.item, place: here == nil ? (row.entry.rank ?? index + 1) : index + 1, entry: row.entry)
                        }
                    } footer: {
                        Text("A song is placed after \(Opinions.Ranking.placedAt) picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else.")
                    }
                }
                if !waiting.isEmpty {
                    Section("Not Placed Yet") {
                        ForEach(waiting, id: \.subject) { item in
                            rankRow(item, place: nil, entry: opinions.ranking.entry(item.subject))
                        }
                    }
                }
            }
            // The page's own colours behind the rows, as in Favourites.
            .clearRow()
        }
        .listStyle(.plain)
        .playerClearance()
    }

    private func rankRow(_ item: Opinions.Item, place: Int?, entry: Opinions.Ranking.Entry?) -> some View {
        let song = Song(item: item)
        return Button {
            player.hear(song)
        } label: {
            HStack(spacing: Metrics.itemSpacing) {
                Text(place.map { "\($0)" } ?? "–")
                    .font(.callout.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .frame(minWidth: 28, alignment: .trailing)
                ArtworkImage(id: item.coverArt, size: .thumb, cornerRadius: Metrics.radiusThumb, fallbackText: item.album ?? item.title)
                    .frame(width: Metrics.thumbSmall, height: Metrics.thumbSmall)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title).lineLimit(1)
                    Text(item.artist ?? "").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 2) {
                    // A placed song shows where its picks put it, even one they gave a score themselves.
                    if let score = entry?.score.map({ Opinions.Score(value: $0, basis: .picks) }) ?? opinions.score(of: item) {
                        ScoreText(score: score).font(.callout.weight(.semibold))
                    }
                    if let entry, entry.games > 0 {
                        Text("\(Self.wins(entry.wins)) of \(entry.games)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { SongMenu(song: song) }
    }

    static func wins(_ wins: Double) -> String {
        wins == wins.rounded() ? "\(Int(wins))" : String(format: "%.1f", wins)
    }
}
