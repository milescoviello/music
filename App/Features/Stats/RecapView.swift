import SwiftUI

/// The year in music as a story, the way Wrapped tells it: one bold page at a time, each
/// moving on by itself, a tap on the right going forward and on the left going back. Built
/// from the play log (`Recap`), which is the server's own log of every play from any player
/// with what was imported or recorded on the devices.
struct RecapView: View {
    @Environment(AppState.self) private var appState
    @Environment(ListeningHistory.self) private var history
    @Environment(\.dismiss) private var dismiss

    /// Which year: this one from the Wrapped card, an earlier one from Earlier Years in Stats.
    var year = Calendar.current.component(.year, from: .now)

    @State private var recap: Recap?
    @State private var page = 0
    @State private var progress: CGFloat = 0
    @State private var shownMinutes = 0
    @State private var isStarting = false
    /// The receipt open over the story, which waits while it is.
    @State private var receipt: RecapReceipt.Kind?
    /// The guess on the Listening Age page: older, younger or the same as last year.
    @State private var ageGuess: Recap.ListeningAge.Change?
    @State private var sample = RecapSample()
    @State private var summaryCard = 0
    /// From ListenBrainz through the service, once the year is worked out: each card artist's
    /// standing among their listeners, and the listeners most like you.
    @State private var standings: [String: SonicClient.Standing] = [:]
    @State private var company: Recap.Company?
    /// The top artist's video for the song of theirs played most: what stands in for Spotify's
    /// artist messages, which no one else has.
    @State private var artistVideo: VideoClient.Video?
    @State private var quizPick: Int?

    private enum Page: Hashable {
        case intro, introTrack, minutes, genre
        /// The top three songs, the third first: Spotify's Top Song Journey.
        case journey(Int)
        case songs, albums
        /// The artist cards' pack, then each card, the fifth first.
        case pack, card(Int)
        case artistVideo
        case status, habits, age, place, book, twin, months, timeMachine, party, quiz, summary, finale
    }

    /// What the page timer waits on: a new page, or the story held and let go.
    private struct Timing: Hashable {
        var page: Int
        var isHeld: Bool
    }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let recap {
                if recap.isEmpty {
                    empty
                } else {
                    story(recap)
                }
            } else {
                ProgressView().tint(.white)
            }
        }
        .preferredColorScheme(.dark)
        .statusBarHidden()
        // Again whenever the log grows: opened while a first sync is still bringing the plays in,
        // it said "Nothing Yet" and stayed that way.
        .task(id: [history.plays.count, appState.libraryIndex.albums.count]) {
            await history.loaded()
            recap = await history.recap(year: year, skips: appState.skips.skips.map(\.at), albums: appState.libraryIndex.albums)
        }
        .task(id: recap?.year) { await loadCompany() }
        // A page that arrives late (the twin takes half a minute the first time) goes in
        // without moving the story off the page on screen.
        .onChange(of: recap.map(pages) ?? []) { old, new in
            if old.indices.contains(page), let at = new.firstIndex(of: old[page]) { page = at }
        }
        .onChange(of: page) { sample.stop(appState) }
        .onDisappear { sample.stop(appState) }
        .countsUse("wrapped")
        .sheet(item: $receipt) { kind in
            if let recap {
                RecapReceipt(kind: kind, year: recap.year, entries: receiptEntries(kind, recap))
            }
        }
    }

    /// The standings, the listeners like you and the artist's video, each as it comes; a
    /// service that cannot answer leaves their pages out.
    private func loadCompany() async {
        guard let recap else { return }
        let client = SonicClient(configuration: appState.sonic.configuration)
        let range = Recap.listenBrainzRange(for: recap.year)
        // Quickest first: the video is one lookup, the standings a few, the listeners like you
        // up to half a minute.
        if let top = recap.artistCards.first, let song = top.topSong, appState.video.isAvailable {
            artistVideo = try? await appState.video.client.match(artist: top.name, title: song, duration: nil).video
        }
        let cards = recap.artistCards.map { (name: $0.name, plays: $0.plays) }
        if let range, !cards.isEmpty, let ranked = try? await client.standing(cards, range: range) {
            standings = Dictionary(ranked.map { ($0.name.lowercased(), $0) }, uniquingKeysWith: { first, _ in first })
        }
        if range != nil, !recap.artistPlays.isEmpty {
            company = try? await client.company(year: recap.year, artists: recap.artistPlays)
        }
        await Diagnostics.shared.record("wrapped", "\(recap.year): \(standings.count) standings, twin \(company?.twin == nil ? "none" : "found"), "
            + "\(company?.party.count ?? 0) at the party, artist video \(artistVideo == nil ? "none" : "found")")
    }

    private func party(_ recap: Recap) -> Recap.Party? {
        company.flatMap { Recap.Party.make(recap, company: $0) }
    }

    private func fan(_ card: Recap.ArtistCard) -> Recap.FanStanding? {
        standings[card.name.lowercased()].flatMap {
            Recap.FanStanding(topPercent: $0.topPercent, rank: $0.rank, exact: $0.exact, listeners: $0.listeners)
        }
    }

    private func receiptEntries(_ kind: RecapReceipt.Kind, _ recap: Recap) -> [Recap.Entry] {
        switch kind {
        case .songs: return recap.topSongs
        case .artists: return recap.topArtists
        case .albums: return recap.topAlbums
        }
    }

    private var isThisYear: Bool {
        year == Calendar.current.component(.year, from: .now)
    }

    /// "this year", or "in 2024" for an earlier one.
    private var whenPlayed: String {
        isThisYear ? "this year" : "in \(String(year))"
    }

    // MARK: - The story

    /// In the order the 2026 Wrapped tells it.
    private func pages(_ recap: Recap) -> [Page] {
        var pages: [Page] = [.intro]
        if recap.introTrack != nil { pages.append(.introTrack) }
        pages.append(.minutes)
        if !recap.topGenres.isEmpty { pages.append(.genre) }
        pages += (0..<min(3, recap.topSongs.count)).reversed().map(Page.journey)
        if recap.topSongs.count > 1 { pages.append(.songs) }
        if !recap.topAlbums.isEmpty { pages.append(.albums) }
        if !recap.artistCards.isEmpty {
            pages.append(.pack)
            pages += recap.artistCards.indices.reversed().map(Page.card)
        }
        if artistVideo != nil { pages.append(.artistVideo) }
        if recap.soundStatus != nil { pages.append(.status) }
        pages.append(.habits)
        if recap.listeningAge != nil { pages.append(.age) }
        if recap.place != nil { pages.append(.place) }
        if recap.book != nil { pages.append(.book) }
        if company?.twin != nil { pages.append(.twin) }
        if recap.months.count > 1 { pages.append(.months) }
        if recap.timeMachine != nil { pages.append(.timeMachine) }
        if let gathered = party(recap) {
            pages.append(.party)
            if gathered.quiz != nil { pages.append(.quiz) }
        }
        pages.append(contentsOf: [.summary, .finale])
        return pages
    }

    /// How long a page stays before it moves on; nil for the ones that wait for a tap.
    private func duration(_ page: Page, _ recap: Recap) -> Double? {
        switch page {
        case .intro, .pack: return 4
        case .songs, .months: return 8
        case .albums: return RecapAlbumCrate.flipEvery * Double(max(min(recap.topAlbums.count, 5) - 1, 0)) + 4
        case .genre: return 9
        case .card: return 7
        case .timeMachine: return 10
        case .age: return isGuessing(recap) ? nil : 8
        case .twin, .party: return 10
        case .quiz: return quizPick == nil ? nil : 7
        case .summary, .finale, .artistVideo: return nil
        default: return 6.5
        }
    }

    /// Whether the Listening Age page is waiting for a guess at last year's.
    private func isGuessing(_ recap: Recap) -> Bool {
        recap.listeningAge?.lastYearAge != nil && ageGuess == nil
    }

    /// The receipt behind a page, when it has one.
    private func receiptKind(_ page: Page, _ recap: Recap) -> RecapReceipt.Kind? {
        switch page {
        case .songs where recap.topSongs.count >= 3: return .songs
        case .albums where recap.topAlbums.count >= 3: return .albums
        case .card where recap.topArtists.count >= 3: return .artists
        default: return nil
        }
    }

    private func story(_ recap: Recap) -> some View {
        let all = pages(recap)
        let current = all[min(page, all.count - 1)]
        return GeometryReader { geometry in
            ZStack(alignment: .top) {
                backdrop(current)
                    .ignoresSafeArea()
                    .animation(.easeInOut(duration: 0.6), value: current)

                content(current, recap)
                    .id(current)
                    .transition(.asymmetric(insertion: .opacity.combined(with: .scale(scale: 0.92)),
                                            removal: .opacity))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(.horizontal, 28)
                    .padding(.top, 70)
                    .padding(.bottom, 40)

                if let kind = receiptKind(current, recap) {
                    receiptButton(kind)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                        .padding(.trailing, 20)
                        .padding(.bottom, 12)
                }

                VStack(spacing: 14) {
                    bars(count: all.count)
                    HStack {
                        Text("Your \(String(recap.year)) Wrapped")
                            .font(.footnote.weight(.semibold))
                            .opacity(0.8)
                        Spacer()
                        Button {
                            dismiss()
                        } label: {
                            Image(systemName: "xmark")
                                .font(.headline.weight(.bold))
                                .padding(10)
                                .background(.black.opacity(0.25), in: Circle())
                        }
                        .accessibilityLabel("Close")
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
            }
            .foregroundStyle(.white)
            .contentShape(Rectangle())
            .onTapGesture { location in
                if location.x < geometry.size.width / 3 { go(-1, of: all.count) } else { go(1, of: all.count) }
            }
            .gesture(DragGesture(minimumDistance: 40).onEnded { drag in
                if drag.translation.height > 120 { dismiss() }
                else if drag.translation.width < -60 { go(1, of: all.count) }
                else if drag.translation.width > 60 { go(-1, of: all.count) }
            })
        }
        .task(id: Timing(page: page, isHeld: receipt != nil || (current == .age && isGuessing(recap)) || (current == .quiz && quizPick == nil))) {
            progress = 0
            #if targetEnvironment(simulator)
            // The Duo look check (MUSIC_SHOW=wrapped) films the story through: a guess and an answer for it.
            if ProcessInfo.processInfo.environment["MUSIC_SHOW"] == "wrapped", (current == .age && isGuessing(recap)) || (current == .quiz && quizPick == nil) {
                try? await Task.sleep(for: .seconds(4))
                withAnimation(.spring(duration: 0.5)) {
                    if current == .age { ageGuess = .older } else { quizPick = 0 }
                }
                return
            }
            #endif
            guard receipt == nil, let seconds = duration(current, recap) else { return }
            withAnimation(.linear(duration: seconds)) { progress = 1 }
            try? await Task.sleep(for: .seconds(seconds))
            guard !Task.isCancelled else { return }
            go(1, of: all.count)
        }
    }

    private func receiptButton(_ kind: RecapReceipt.Kind) -> some View {
        Button {
            receipt = kind
        } label: {
            Label("Receipt", systemImage: "list.bullet.rectangle.portrait")
                .font(.subheadline.weight(.bold))
                .padding(.horizontal, 14).padding(.vertical, 9)
                .background(.black.opacity(0.3), in: Capsule())
        }
        .accessibilityLabel("Your top \(kind.rawValue), with every month")
    }

    private func go(_ step: Int, of count: Int) {
        let next = page + step
        guard next >= 0, next < count else { return }
        withAnimation(.spring(duration: 0.45)) { page = next }
    }

    private func bars(count: Int) -> some View {
        HStack(spacing: 4) {
            ForEach(0..<count, id: \.self) { index in
                Capsule()
                    .fill(.white.opacity(0.3))
                    .overlay(alignment: .leading) {
                        GeometryReader { bar in
                            Capsule()
                                .fill(.white)
                                .frame(width: bar.size.width * filled(index))
                        }
                    }
                    .frame(height: 3)
            }
        }
    }

    private func filled(_ index: Int) -> CGFloat {
        index < page ? 1 : index == page ? progress : 0
    }

    // MARK: - Pages

    @ViewBuilder
    private func content(_ current: Page, _ recap: Recap) -> some View {
        switch current {
        case .intro: intro(recap)
        case .introTrack: introTrack(recap)
        case .minutes: minutes(recap)
        case .genre: genre(recap)
        case let .journey(index): journey(recap, index)
        case .songs: ranked("Your top songs", recap.topSongs.prefix(5), detail: { "\($0.plays.formatted()) plays" }, round: false)
        case .albums: albums(recap)
        case .pack: pack(recap)
        case let .card(index): artistCard(recap, index)
        case .artistVideo: artistVideoPage(recap)
        case .status: status(recap)
        case .habits: habits(recap)
        case .age: age(recap)
        case .place: place(recap)
        case .book: book(recap)
        case .twin: twin(recap)
        case .months: months(recap)
        case .timeMachine: timeMachine(recap)
        case .party: partyPage(recap)
        case .quiz: quiz(recap)
        case .summary: summary(recap)
        case .finale: finale(recap)
        }
    }

    private func header(_ text: String) -> some View {
        Text(text)
            .font(.title2.weight(.bold))
            .multilineTextAlignment(.center)
    }

    private func intro(_ recap: Recap) -> some View {
        VStack(spacing: 20) {
            Spacer()
            Image(systemName: "sparkles")
                .font(.system(size: 64, weight: .bold))
            Text("Your \(String(recap.year))\nWrapped")
                .font(.system(size: 54, weight: .black, design: .rounded))
                .multilineTextAlignment(.center)
            Text("Everything you played \(whenPlayed), from every player")
                .font(.title3.weight(.semibold))
                .multilineTextAlignment(.center)
                .opacity(0.85)
            Spacer()
            Text("Tap to start")
                .font(.footnote.weight(.semibold))
                .opacity(0.7)
        }
    }

    /// The year's first song: Spotify's Intro Track.
    private func introTrack(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            Text("Let's start at the very beginning")
                .font(.title3.weight(.semibold))
                .opacity(0.85)
            header("Your first song of \(String(recap.year))")
            if let first = recap.introTrack {
                ArtworkImage(id: first.coverArt, size: .full, cornerRadius: 12, fallbackText: first.name)
                    .frame(width: 250, height: 250)
                    .shadow(radius: 24)
                Text(first.name)
                    .font(.system(size: 36, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.4)
                    .lineLimit(2)
                if let artist = first.detail {
                    Text(artist).font(.title3.weight(.semibold)).opacity(0.85)
                }
                if let since = recap.since {
                    Text(since.formatted(.dateTime.month(.wide).day().hour().minute()))
                        .font(.headline)
                        .padding(.horizontal, 16).padding(.vertical, 8)
                        .background(.white.opacity(0.18), in: Capsule())
                }
            }
            Spacer()
        }
    }

    private func minutes(_ recap: Recap) -> some View {
        VStack(spacing: 16) {
            Spacer()
            Text(isThisYear ? "This year you listened for" : "In \(String(year)) you listened for")
                .font(.title2.weight(.bold))
            Text(shownMinutes.formatted())
                .font(.system(size: 80, weight: .black, design: .rounded).monospacedDigit())
                .contentTransition(.numericText(value: Double(shownMinutes)))
                .minimumScaleFactor(0.4)
                .lineLimit(1)
            Text("minutes")
                .font(.system(size: 34, weight: .heavy, design: .rounded))
            Text("That's \(days(recap.minutes)) days of music, about \(perDay(recap).formatted()) minutes every day.")
                .font(.title3.weight(.semibold))
                .multilineTextAlignment(.center)
                .opacity(0.9)
            if let since = recap.since, Calendar.current.component(.dayOfYear, from: since) > 7 {
                Text("Counted since \(since.formatted(.dateTime.month(.wide).day())), where your play log begins.")
                    .font(.footnote)
                    .multilineTextAlignment(.center)
                    .opacity(0.7)
            }
            Spacer()
        }
        .onAppear {
            shownMinutes = 0
            withAnimation(.easeOut(duration: 2.4)) { shownMinutes = recap.minutes }
        }
    }

    /// The top five genres, each with a sample of its most played song a tap away.
    private func genre(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            header("Your top genres")
            if let top = recap.topGenres.first {
                Text(top.name)
                    .font(.system(size: 54, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.4)
                Text("\(top.minutes.formatted()) minutes")
                    .font(.title3.weight(.semibold))
                    .opacity(0.85)
            }
            VStack(spacing: 8) {
                ForEach(Array(recap.topGenres.prefix(5).enumerated()), id: \.element.id) { place, entry in
                    genreRow(place + 1, entry, song: recap.genreSongs[entry.id])
                }
            }
            .padding(.top, 6)
            if recap.genreSongs.values.contains(where: { $0.songID != nil }) {
                Text("Tap a genre to hear it")
                    .font(.footnote.weight(.semibold))
                    .opacity(0.7)
            }
            Spacer()
        }
    }

    private func genreRow(_ rank: Int, _ entry: Recap.Entry, song: Recap.Entry?) -> some View {
        let isPlaying = song?.songID != nil && sample.playingID == song?.songID
        return Button {
            if let id = song?.songID { sample.toggle(id, appState: appState) }
        } label: {
            HStack(spacing: 12) {
                Text("\(rank)").font(.title3.weight(.heavy)).frame(width: 28)
                VStack(alignment: .leading, spacing: 1) {
                    Text(entry.name).font(.headline.weight(.bold)).lineLimit(1)
                    if let song {
                        Text([song.name, song.detail].compactMap { $0 }.joined(separator: " · "))
                            .font(.caption)
                            .opacity(0.75)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                if song?.songID != nil {
                    Image(systemName: isPlaying ? "speaker.wave.2.fill" : "play.fill")
                        .font(.headline)
                        .symbolEffect(.variableColor.iterative, isActive: isPlaying)
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 9)
            .background(.white.opacity(isPlaying ? 0.28 : 0.12), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(song?.songID == nil)
    }

    /// One of the top three songs: how often, when it was found, and when it peaked.
    private func journey(_ recap: Recap, _ index: Int) -> some View {
        let song = recap.topSongs[index]
        return VStack(spacing: 16) {
            Spacer()
            header(index == 0 ? "Your song of the year" : "Your number \(index + 1) song")
            ArtworkImage(id: song.coverArt, size: .full, cornerRadius: 12, fallbackText: song.name)
                .frame(width: index == 0 ? 270 : 230, height: index == 0 ? 270 : 230)
                .shadow(radius: 24)
            Text(song.name)
                .font(.system(size: 36, weight: .black, design: .rounded))
                .multilineTextAlignment(.center)
                .minimumScaleFactor(0.4)
                .lineLimit(2)
            if let artist = song.detail {
                Text(artist).font(.title3.weight(.semibold)).opacity(0.85)
            }
            Text("You played it \(song.plays.formatted()) times")
                .font(.headline)
                .padding(.horizontal, 16).padding(.vertical, 8)
                .background(.white.opacity(0.18), in: Capsule())
            VStack(spacing: 4) {
                if let found = foundLine(song, recap) { Text(found) }
                if let month = song.peakMonth { Text("Played most in \(Recap.monthName(month))") }
            }
            .font(.subheadline.weight(.semibold))
            .opacity(0.85)
            Spacer()
        }
    }

    /// When a song was first played: "You found it in May 2024", or on a day this year.
    private func foundLine(_ entry: Recap.Entry, _ recap: Recap) -> String? {
        guard let first = entry.firstPlayed else { return nil }
        if Calendar.current.component(.year, from: first) == recap.year {
            // A log that starts this year cannot say it was found then.
            guard recap.timeMachine != nil else { return nil }
            return "You found it on \(first.formatted(.dateTime.month(.wide).day()))"
        }
        return "You found it in \(first.formatted(.dateTime.month(.wide).year()))"
    }

    private func albums(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            header("Your top albums")
            RecapAlbumCrate(albums: Array(recap.topAlbums.prefix(5)))
            Spacer()
        }
    }

    private func pack(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            header("Your top artists, in a pack of cards")
            RecapCardPack(year: recap.year, count: recap.artistCards.count)
            Spacer()
        }
    }

    private func artistCard(_ recap: Recap, _ index: Int) -> some View {
        let card = recap.artistCards[index]
        let standing = fan(card)
        return VStack(spacing: 18) {
            Spacer()
            RecapTradingCard(card: card, year: recap.year, fan: standing)
                .shadow(color: .black.opacity(0.5), radius: 20)
            if let image = render(RecapTradingCard(card: card, year: recap.year, fan: standing, showsArt: false)) {
                ShareLink(item: image, preview: SharePreview("\(card.name), my number \(card.rank)", image: image)) {
                    Label("Share", systemImage: "square.and.arrow.up")
                        .font(.headline)
                        .padding(.horizontal, 20).padding(.vertical, 10)
                        .background(.white, in: Capsule())
                        .foregroundStyle(.black)
                }
            }
            Spacer()
        }
    }

    private func artistVideoPage(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            if let card = recap.artistCards.first, let video = artistVideo {
                header("A video from \(card.name)")
                Text("\(card.topSong ?? video.title), the one of theirs you played most")
                    .font(.headline)
                    .multilineTextAlignment(.center)
                    .opacity(0.85)
                RecapArtistVideo(video: video)
                Text("Tap the sides to go on")
                    .font(.footnote.weight(.semibold))
                    .opacity(0.7)
            }
            Spacer()
        }
    }

    /// Spotify's Audio Twin: the listener whose year was most like yours, on ListenBrainz, and
    /// a song of theirs you have never played.
    private func twin(_ recap: Recap) -> some View {
        VStack(spacing: 16) {
            Spacer()
            header("Your Audio Twin")
            if let twin = company?.twin {
                Image(systemName: "person.2.fill")
                    .font(.system(size: 54, weight: .bold))
                    .padding(24)
                    .background(.white.opacity(0.15), in: Circle())
                Text(twin.alias)
                    .font(.system(size: 36, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.5)
                Text("The listener on ListenBrainz whose year sounded most like yours")
                    .font(.subheadline.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .opacity(0.85)
                VStack(spacing: 6) {
                    if !twin.shared.isEmpty {
                        Text("You both played \(Recap.list(twin.shared.prefix(3).map(\.name)))")
                    }
                    if let day = twin.weekday { Text("Listens most on \(day)s") }
                    if let all = twin.allTime { Text("\(all.formatted()) listens logged in all") }
                }
                .font(.callout.weight(.semibold))
                .multilineTextAlignment(.center)
                if let gift = twin.gift { giftRow(gift) }
            }
            Spacer()
        }
    }

    private func giftRow(_ gift: Recap.Listener.Gift) -> some View {
        let isPlaying = gift.songID != nil && sample.playingID == gift.songID
        return Button {
            if let id = gift.songID { sample.toggle(id, appState: appState) }
        } label: {
            HStack(spacing: 12) {
                ArtworkImage(id: gift.coverArt, size: .thumb, cornerRadius: 6, fallbackText: gift.title)
                    .frame(width: 50, height: 50)
                VStack(alignment: .leading, spacing: 2) {
                    Text("A gift from your twin").font(.caption.weight(.heavy)).opacity(0.8)
                    Text(gift.title).font(.headline.weight(.bold)).lineLimit(1)
                    Text(gift.inLibrary ? "\(gift.artist) · in your library, never played" : "\(gift.artist) · not in your library")
                        .font(.caption)
                        .opacity(0.8)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                if gift.songID != nil {
                    Image(systemName: isPlaying ? "speaker.wave.2.fill" : "play.fill")
                        .font(.headline)
                        .symbolEffect(.variableColor.iterative, isActive: isPlaying)
                }
            }
            .padding(12)
            .background(.white.opacity(isPlaying ? 0.28 : 0.15), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(gift.songID == nil)
    }

    /// Spotify's Wrapped Party, with the listeners most like you on ListenBrainz for guests.
    private func partyPage(_ recap: Recap) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Spacer()
            Text("Your Wrapped Party")
                .font(.system(size: 36, weight: .black, design: .rounded))
            Text("You and the listeners most like you on ListenBrainz")
                .font(.subheadline.weight(.semibold))
                .opacity(0.85)
            if let gathered = party(recap) {
                ForEach(gathered.guests) { guest in
                    HStack {
                        Text(guest.name).font(.headline.weight(guest.isYou ? .heavy : .bold)).lineLimit(1)
                        Spacer(minLength: 8)
                        Text("\(guest.listens.formatted()) plays").font(.subheadline.weight(.semibold)).opacity(0.85)
                    }
                }
                Divider().overlay(.white.opacity(0.4)).padding(.vertical, 4)
                ForEach(gathered.awards) { award in
                    VStack(alignment: .leading, spacing: 1) {
                        Text("\(award.title): \(award.winner)").font(.headline.weight(.heavy))
                        Text(award.why).font(.caption).opacity(0.8)
                    }
                }
            }
            Spacer()
        }
    }

    private func quiz(_ recap: Recap) -> some View {
        VStack(spacing: 18) {
            Spacer()
            header("Party quiz")
            if let asked = party(recap)?.quiz {
                Text(asked.question)
                    .font(.system(size: 30, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                VStack(spacing: 10) {
                    ForEach(asked.options.indices, id: \.self) { index in
                        Button {
                            withAnimation(.spring(duration: 0.4)) { quizPick = index }
                        } label: {
                            Text(asked.options[index])
                                .font(.headline)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 12)
                                .background(answerColour(index, asked), in: Capsule())
                                .foregroundStyle(quizPick == nil ? .black : .white)
                        }
                        .disabled(quizPick != nil)
                    }
                }
                if let pick = quizPick {
                    Text(pick == asked.answer ? "Right!" : "Not quite")
                        .font(.title2.weight(.heavy))
                    Text(asked.reveal)
                        .font(.body.weight(.semibold))
                        .multilineTextAlignment(.center)
                }
            }
            Spacer()
        }
    }

    private func answerColour(_ index: Int, _ quiz: Recap.Party.Quiz) -> Color {
        guard let pick = quizPick else { return .white }
        if index == quiz.answer { return Color(red: 0.15, green: 0.7, blue: 0.4) }
        return index == pick ? Color(red: 0.85, green: 0.25, blue: 0.3) : .white.opacity(0.2)
    }

    /// Spotify's Sound Status: the year's listening as a relationship.
    private func status(_ recap: Recap) -> some View {
        VStack(spacing: 22) {
            Spacer()
            header("Your Sound Status")
            if let status = recap.soundStatus {
                Image(systemName: Self.symbol(status.kind))
                    .font(.system(size: 72, weight: .bold))
                    .padding(28)
                    .background(.white.opacity(0.15), in: Circle())
                Text(status.title)
                    .font(.system(size: 50, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.4)
                Text(status.line)
                    .font(.title3.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .opacity(0.9)
            }
            Spacer()
        }
    }

    private static func symbol(_ kind: Recap.SoundStatus.Kind) -> String {
        switch kind {
        case .married: return "infinity"
        case .loveTriangle: return "triangle"
        case .single: return "sparkles"
        case .complicated: return "arrow.triangle.branch"
        case .situationship: return "hourglass"
        case .steady: return "heart.fill"
        }
    }

    private func ranked(_ title: String, _ entries: ArraySlice<Recap.Entry>, detail: @escaping (Recap.Entry) -> String,
                        round: Bool) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            Spacer()
            Text(title)
                .font(.system(size: 40, weight: .black, design: .rounded))
                .padding(.bottom, 6)
            ForEach(Array(entries.enumerated()), id: \.element.id) { place, entry in
                HStack(spacing: 14) {
                    Text("\(place + 1)")
                        .font(.system(size: 30, weight: .black, design: .rounded))
                        .frame(width: 34)
                    ArtworkImage(id: entry.coverArt, size: .thumb, cornerRadius: round ? 30 : 6, fallbackText: entry.name)
                        .frame(width: 60, height: 60)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(entry.name).font(.headline.weight(.bold)).lineLimit(1)
                        Text([entry.detail, detail(entry)].compactMap { $0 }.joined(separator: " · "))
                            .font(.subheadline)
                            .opacity(0.8)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }
            }
            Spacer()
        }
    }

    private func habits(_ recap: Recap) -> some View {
        VStack(spacing: 24) {
            Spacer()
            Text("How you listened")
                .font(.system(size: 40, weight: .black, design: .rounded))
            VStack(spacing: 18) {
                if let day = recap.biggestDay {
                    fact("\(day.minutes.formatted()) minutes", "on \(day.date.formatted(.dateTime.weekday(.wide).month(.wide).day())), your biggest day")
                }
                fact("\(recap.longestStreak) days", "in a row, your longest streak")
                if let hour = recap.favouriteHour { fact(Recap.hourName(hour), "your favourite hour, \(timeOfDay(hour))") }
                if recap.skips > 0 { fact(recap.skips.formatted(), "songs skipped in their first seconds") }
            }
            Spacer()
        }
    }

    private func timeOfDay(_ hour: Int) -> String {
        switch hour {
        case 5..<12: return "an early bird"
        case 12..<18: return "a daytime listener"
        case 18..<23: return "an evening listener"
        default: return "a night owl"
        }
    }

    /// Spotify's Listening Age, with last year's to guess against first when there is one.
    private func age(_ recap: Recap) -> some View {
        VStack(spacing: 20) {
            Spacer()
            header("Your Listening Age")
            if let age = recap.listeningAge {
                if let lastYear = age.lastYearAge, ageGuess == nil {
                    Text("Last year you were")
                        .font(.title3.weight(.semibold))
                    Text("\(lastYear)")
                        .font(.system(size: 90, weight: .black, design: .rounded))
                    Text("Older or younger this year?")
                        .font(.title3.weight(.bold))
                    HStack(spacing: 12) {
                        guessButton("Younger", .younger)
                        guessButton("Same", .same)
                        guessButton("Older", .older)
                    }
                } else {
                    if let guess = ageGuess, let change = age.change {
                        Text(guess == change ? "You called it" : "Not quite")
                            .font(.headline)
                            .padding(.horizontal, 14).padding(.vertical, 6)
                            .background(.white.opacity(0.2), in: Capsule())
                    }
                    Text("\(age.age)")
                        .font(.system(size: 110, weight: .black, design: .rounded))
                    Text("Mostly music from \(age.eraName)")
                        .font(.title3.weight(.bold))
                    Text(age.changeLine ?? "Most of what you played came out around \(String(age.era)), the music people tend to love at eighteen.")
                        .font(.body.weight(.semibold))
                        .multilineTextAlignment(.center)
                        .opacity(0.9)
                }
            }
            Spacer()
        }
    }

    private func guessButton(_ title: String, _ change: Recap.ListeningAge.Change) -> some View {
        Button {
            withAnimation(.spring(duration: 0.5)) { ageGuess = change }
        } label: {
            Text(title)
                .font(.headline)
                .padding(.horizontal, 18).padding(.vertical, 12)
                .background(.white, in: Capsule())
                .foregroundStyle(.black)
        }
    }

    /// Spotify's Listening Place, without the film: where the year sounded like it was.
    private func place(_ recap: Recap) -> some View {
        VStack(spacing: 22) {
            Spacer()
            header("Your Listening Place")
            if let place = recap.place {
                Image(systemName: place.symbol)
                    .font(.system(size: 76, weight: .bold))
                    .frame(width: 170, height: 170)
                    .background(.white.opacity(0.15), in: RoundedRectangle(cornerRadius: 40, style: .continuous))
                Text(place.name)
                    .font(.system(size: 38, weight: .black, design: .rounded))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.4)
                Text(place.reason)
                    .font(.title3.weight(.semibold))
                    .multilineTextAlignment(.center)
                    .opacity(0.9)
            }
            Spacer()
        }
    }

    private func book(_ recap: Recap) -> some View {
        VStack(spacing: 24) {
            Spacer()
            header("Your year as a book")
            if let book = recap.book {
                RecapBookCover(book: book, year: recap.year)
            }
            Spacer()
        }
    }

    /// Spotify's Time Machine: the years before this one, each by its top artist.
    private func timeMachine(_ recap: Recap) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Spacer()
            Text("Time Machine")
                .font(.system(size: 40, weight: .black, design: .rounded))
            if let machine = recap.timeMachine {
                ForEach(machine.years.prefix(7)) { look in
                    HStack(spacing: 12) {
                        Text(String(look.year))
                            .font(.system(size: 22, weight: .black, design: .rounded))
                            .frame(width: 62, alignment: .leading)
                        ArtworkImage(id: look.topArtistCover, size: .thumb, cornerRadius: 22, fallbackText: look.topArtist ?? "")
                            .frame(width: 44, height: 44)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(look.topArtist ?? "Nothing").font(.headline.weight(.bold)).lineLimit(1)
                            Text([look.topSong, "\(look.minutes.formatted()) min"].compactMap { $0 }.joined(separator: " · "))
                                .font(.caption)
                                .opacity(0.8)
                                .lineLimit(1)
                        }
                    }
                }
                VStack(alignment: .leading, spacing: 4) {
                    if let constant = machine.constant {
                        Text("\(constant.name) made your top five in \(constant.years) of those years.")
                    }
                    if let biggest = machine.biggest, biggest.minutes > recap.minutes {
                        Text("Your biggest year was \(String(biggest.year)): \(biggest.minutes.formatted()) minutes.")
                    } else if machine.years.count > 0 {
                        Text("\(String(recap.year)) is your biggest year yet.")
                    }
                }
                .font(.subheadline.weight(.semibold))
                .opacity(0.9)
                .padding(.top, 6)
            }
            Spacer()
        }
    }

    private func fact(_ value: String, _ caption: String) -> some View {
        VStack(spacing: 3) {
            Text(value).font(.system(size: 30, weight: .heavy, design: .rounded))
            Text(caption).font(.subheadline).opacity(0.8).multilineTextAlignment(.center)
        }
    }

    private func months(_ recap: Recap) -> some View {
        let peak = max(recap.months.map(\.minutes).max() ?? 1, 1)
        return VStack(alignment: .leading, spacing: 12) {
            Spacer()
            Text("Month by month")
                .font(.system(size: 40, weight: .black, design: .rounded))
                .padding(.bottom, 4)
            ForEach(recap.months, id: \.month) { month in
                HStack(spacing: 10) {
                    Text(Calendar.current.shortMonthSymbols[month.month - 1])
                        .font(.headline.weight(.bold))
                        .frame(width: 42, alignment: .leading)
                    GeometryReader { bar in
                        Capsule()
                            .fill(.white.opacity(0.85))
                            .frame(width: max(6, bar.size.width * CGFloat(month.minutes) / CGFloat(peak)))
                    }
                    .frame(height: 10)
                    Text(month.artist)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                        .frame(width: 130, alignment: .trailing)
                }
            }
            Spacer()
        }
    }

    /// The year on three cards to share, as the 2026 Wrapped ends: the tops, the sound, the numbers.
    private func summary(_ recap: Recap) -> some View {
        let cards = summaryCards(recap)
        return VStack(spacing: 16) {
            Spacer()
            TabView(selection: $summaryCard) {
                ForEach(cards.indices, id: \.self) { index in
                    cards[index]
                        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
                        .shadow(radius: 20)
                        .tag(index)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .always))
            .frame(height: 480)
            if cards.indices.contains(summaryCard), let image = render(cards[summaryCard]) {
                ShareLink(item: image, preview: SharePreview("My \(String(recap.year)) Wrapped", image: image)) {
                    Label("Share", systemImage: "square.and.arrow.up")
                        .font(.headline)
                        .padding(.horizontal, 22).padding(.vertical, 12)
                        .background(.white, in: Capsule())
                        .foregroundStyle(.black)
                }
            }
            Spacer()
        }
    }

    private func summaryCards(_ recap: Recap) -> [AnyView] {
        var cards = [AnyView(summaryCard(recap))]
        if recap.soundStatus != nil || recap.listeningAge != nil || recap.place != nil {
            cards.append(AnyView(soundCard(recap)))
        }
        cards.append(AnyView(numbersCard(recap)))
        return cards
    }

    private func soundCard(_ recap: Recap) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("My \(String(recap.year)) Sound")
                .font(.system(size: 28, weight: .black, design: .rounded))
            if let status = recap.soundStatus { cardFact("Sound Status", status.title) }
            if let age = recap.listeningAge { cardFact("Listening Age", "\(age.age), \(age.eraName)") }
            if let place = recap.place { cardFact("Listening Place", place.name) }
            if let book = recap.book { cardFact("My year as a book", book.title) }
        }
        .foregroundStyle(.white)
        .padding(24)
        .frame(width: 340, alignment: .leading)
        .background(LinearGradient(colors: [Color(red: 0.1, green: 0.55, blue: 0.5), Color(red: 0.12, green: 0.15, blue: 0.45)],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
    }

    private func numbersCard(_ recap: Recap) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("My \(String(recap.year)) in Numbers")
                .font(.system(size: 28, weight: .black, design: .rounded))
            Grid(alignment: .leading, horizontalSpacing: 22, verticalSpacing: 12) {
                GridRow {
                    cardFact("Minutes", recap.minutes.formatted())
                    cardFact("Plays", recap.plays.formatted())
                }
                GridRow {
                    cardFact("Songs", recap.songCount.formatted())
                    cardFact("Artists", recap.artistCount.formatted())
                }
                GridRow {
                    cardFact("Albums", recap.albumCount.formatted())
                    cardFact("Longest streak", "\(recap.longestStreak) days")
                }
            }
            if let album = recap.topAlbums.first { cardFact("Top album", album.name) }
            if let day = recap.biggestDay {
                cardFact("Biggest day", "\(day.date.formatted(.dateTime.month(.wide).day())), \(day.minutes.formatted()) min")
            }
        }
        .foregroundStyle(.white)
        .padding(24)
        .frame(width: 340, alignment: .leading)
        .background(LinearGradient(colors: [Color(red: 0.95, green: 0.45, blue: 0.15), Color(red: 0.6, green: 0.08, blue: 0.35)],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
    }

    private func cardFact(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption.weight(.semibold)).opacity(0.8)
            Text(value).font(.system(size: 22, weight: .black, design: .rounded)).lineLimit(2).minimumScaleFactor(0.6)
        }
    }

    /// The card that is shared: text only, because artwork loads after the picture is taken.
    private func summaryCard(_ recap: Recap) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            Text("My \(String(recap.year)) Wrapped")
                .font(.system(size: 28, weight: .black, design: .rounded))
            HStack(alignment: .top, spacing: 18) {
                column("Top artists", recap.topArtists.prefix(5).map(\.name))
                column("Top songs", recap.topSongs.prefix(5).map(\.name))
            }
            HStack(alignment: .top, spacing: 18) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Minutes listened").font(.caption.weight(.semibold)).opacity(0.8)
                    Text(recap.minutes.formatted()).font(.system(size: 30, weight: .black, design: .rounded))
                }
                if let genre = recap.topGenres.first {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Top genre").font(.caption.weight(.semibold)).opacity(0.8)
                        Text(genre.name).font(.system(size: 24, weight: .black, design: .rounded)).lineLimit(1)
                    }
                }
            }
        }
        .foregroundStyle(.white)
        .padding(24)
        .frame(width: 340, alignment: .leading)
        .background(LinearGradient(colors: [Color(red: 0.55, green: 0.14, blue: 0.86), Color.appTint],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
    }

    private func column(_ title: String, _ names: [String]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption.weight(.semibold)).opacity(0.8)
            ForEach(Array(names.enumerated()), id: \.offset) { place, name in
                Text("\(place + 1) \(name)").font(.subheadline.weight(.bold)).lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// A card as a picture to share.
    @MainActor
    private func render(_ card: some View) -> Image? {
        let renderer = ImageRenderer(content: card)
        renderer.scale = 3
        return renderer.uiImage.map { Image(uiImage: $0) }
    }

    private func finale(_ recap: Recap) -> some View {
        VStack(spacing: 22) {
            Spacer()
            Text("That was your \(String(recap.year))")
                .font(.system(size: 44, weight: .black, design: .rounded))
                .multilineTextAlignment(.center)
            Text("\(recap.plays.formatted()) plays, \(recap.songCount.formatted()) songs, \(recap.artistCount.formatted()) artists")
                .font(.title3.weight(.semibold))
                .opacity(0.9)
            Button {
                isStarting = true
                Task {
                    if await appState.playRecap(recap) { dismiss() }
                    isStarting = false
                }
            } label: {
                Label(isStarting ? "Starting…" : "Play your top songs", systemImage: "play.fill")
                    .font(.headline)
                    .padding(.horizontal, 24).padding(.vertical, 14)
                    .background(.white, in: Capsule())
                    .foregroundStyle(.black)
            }
            .disabled(isStarting)
            Spacer()
        }
    }

    private var empty: some View {
        VStack(spacing: 16) {
            ContentUnavailableView("Nothing Yet", systemImage: "music.note",
                                   description: Text("Nothing has been played \(whenPlayed)."))
            Button("Close") { dismiss() }
        }
    }

    // MARK: - Working out

    private func backdrop(_ page: Page) -> LinearGradient {
        let colours: [Color]
        switch page {
        case .intro: colours = [Color.appTint, Color(red: 0.07, green: 0.07, blue: 0.2)]
        case .introTrack: colours = [Color(red: 0.95, green: 0.55, blue: 0.2), Color(red: 0.35, green: 0.08, blue: 0.2)]
        case .minutes: colours = [Color(red: 0.12, green: 0.84, blue: 0.38), Color(red: 0.02, green: 0.25, blue: 0.2)]
        case .genre: colours = [Color(red: 0.98, green: 0.45, blue: 0.1), Color(red: 0.55, green: 0.05, blue: 0.3)]
        case .pack, .card: colours = [Color(red: 0.2, green: 0.3, blue: 0.95), Color(red: 0.05, green: 0.02, blue: 0.3)]
        case .journey, .songs: colours = [Color(red: 0.93, green: 0.18, blue: 0.5), Color(red: 0.25, green: 0.02, blue: 0.25)]
        case .albums: colours = [Color(red: 0.95, green: 0.75, blue: 0.1), Color(red: 0.6, green: 0.2, blue: 0.05)]
        case .status: colours = [Color(red: 0.98, green: 0.3, blue: 0.45), Color(red: 0.3, green: 0.05, blue: 0.3)]
        case .habits: colours = [Color(red: 0.5, green: 0.2, blue: 0.95), Color(red: 0.08, green: 0.05, blue: 0.25)]
        case .age: colours = [Color(red: 0.15, green: 0.75, blue: 0.7), Color(red: 0.03, green: 0.2, blue: 0.3)]
        case .place: colours = [Color(red: 0.25, green: 0.45, blue: 0.3), Color(red: 0.05, green: 0.12, blue: 0.12)]
        case .book: colours = [Color(red: 0.85, green: 0.7, blue: 0.5), Color(red: 0.3, green: 0.18, blue: 0.1)]
        case .months: colours = [Color(red: 0.1, green: 0.7, blue: 0.85), Color(red: 0.03, green: 0.15, blue: 0.3)]
        case .timeMachine: colours = [Color(red: 0.35, green: 0.25, blue: 0.85), Color(red: 0.02, green: 0.02, blue: 0.12)]
        case .artistVideo: colours = [Color(red: 0.2, green: 0.2, blue: 0.25), Color.black]
        case .twin: colours = [Color(red: 0.95, green: 0.35, blue: 0.75), Color(red: 0.2, green: 0.1, blue: 0.45)]
        case .party, .quiz: colours = [Color(red: 1, green: 0.8, blue: 0.2), Color(red: 0.75, green: 0.2, blue: 0.4)]
        case .summary, .finale: colours = [Color.appTint, Color.black]
        }
        return LinearGradient(colors: colours, startPoint: .topLeading, endPoint: .bottomTrailing)
    }

    private func days(_ minutes: Int) -> String {
        (Double(minutes) / 1_440).formatted(.number.precision(.fractionLength(1)))
    }

    /// Minutes a day over the part of the year the log covers, up to today.
    private func perDay(_ recap: Recap) -> Int {
        let calendar = Calendar.current
        let yearStart = calendar.date(from: DateComponents(year: recap.year, month: 1, day: 1)) ?? .now
        let yearEnd = calendar.date(from: DateComponents(year: recap.year + 1, month: 1, day: 1)) ?? .now
        let start = max(yearStart, recap.since.map { calendar.startOfDay(for: $0) } ?? yearStart)
        let end = min(Date.now, yearEnd)
        let days = max(1, (calendar.dateComponents([.day], from: start, to: end).day ?? 0) + 1)
        return recap.minutes / days
    }
}
