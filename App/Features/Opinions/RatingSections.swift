import SwiftUI

/// Stats' scores and picks (`Opinions.Summary`): how many, where they come from, how they
/// spread, the ranking's top, where their own scores and the listener's picks disagree, and the albums and
/// artists whose songs score best. In the same place on Linux (`StatsPage`).
struct RatingSections: View {
    @Environment(AppState.self) private var appState

    @State private var summary: (generation: Int, value: Opinions.Summary)?

    private var opinions: OpinionStore { appState.opinions }

    var body: some View {
        Group {
            Section {
                NavigationLink(value: Destination.rank(.all)) {
                    HStack(spacing: Metrics.itemSpacing) {
                        Image(systemName: "rectangle.on.rectangle")
                            .font(.title3)
                            .foregroundStyle(Color.appTint)
                            .frame(width: 28)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Rank Songs").font(.headline)
                            Text("Two songs side by side: pick the better one")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                NavigationLink(value: Destination.yourRatings) {
                    HStack(spacing: Metrics.itemSpacing) {
                        Image(systemName: "star.bubble")
                            .font(.title3)
                            .foregroundStyle(Color.appTint)
                            .frame(width: 28)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Your Ratings & Notes").font(.headline)
                            Text("Every score you gave and note you left")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                if let value = summary?.value {
                    numbers(value)
                    spread(value)
                }
            } header: {
                Text("Your Scores")
            } footer: {
                Text("Scores run from 0 to 10 in tenths. A song's is yours if you gave it one; else where your picks put it, once it has \(Opinions.Ranking.placedAt); else a guess from what you have played and skipped this past month or two, its old stars and any picks it has.")
            }

            if let value = summary?.value {
                if !value.top.isEmpty {
                    Section("Top by Your Picks") {
                        ForEach(value.top.prefix(10), id: \.item.subject) { row in
                            line(row.item, rank: row.rank) {
                                ScoreText(score: .init(value: row.score, basis: .picks))
                                Text("\(CompareView.wins(row.wins)) of \(row.games)")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                        }
                        NavigationLink("The Whole Ranking", value: Destination.rank(.all))
                    }
                }
                if !value.disagreements.isEmpty {
                    Section {
                        ForEach(value.disagreements.prefix(6), id: \.item.subject) { row in
                            Button {
                                opinions.edit(row.item, host: "root")
                            } label: {
                                line(row.item, rank: nil) {
                                    Text("yours \(Opinions.text(row.yours))")
                                        .font(.footnote.monospacedDigit())
                                        .foregroundStyle(Color.appTint)
                                    Text("picks \(Opinions.text(row.picks))")
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                            .buttonStyle(.plain)
                        }
                    } header: {
                        Text("Your Score and Your Picks Disagree")
                    } footer: {
                        Text("A point or more apart. Tap one to look at its score again.")
                    }
                }
                groups("Best-Scored Albums", value.albums, album: true)
                groups("Best-Scored Artists", value.artists, album: false)
            }
        }
        .task(id: opinions.generation) {
            guard summary?.generation != opinions.generation else { return }
            summary = (opinions.generation, opinions.summary())
        }
    }

    private func numbers(_ value: Opinions.Summary) -> some View {
        let scored = value.yours + value.fromPicks + value.guessed
        return VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(scored)").font(.title2.weight(.bold).monospacedDigit())
                Text("songs with a score").foregroundStyle(.secondary)
                Spacer()
                if let average = value.average {
                    Text("average \(Opinions.text(average))").font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
            Text("\(value.yours) yours · \(value.fromPicks) from picks · \(value.guessed) guessed")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text("\(value.picks) picks, \(value.lastWeek) this week · \(value.placed) songs placed\(value.notes > 0 ? " · \(value.notes) note\(value.notes == 1 ? "" : "s")" : "")")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }

    /// Songs at each whole score, 0 to 9 (10 with the 9s).
    private func spread(_ value: Opinions.Summary) -> some View {
        let most = max(value.spread.max() ?? 0, 1)
        return HStack(alignment: .bottom, spacing: 4) {
            ForEach(Array(value.spread.enumerated()), id: \.offset) { score, count in
                VStack(spacing: 3) {
                    Text(count > 0 ? "\(count)" : "")
                        .font(.system(size: 9).monospacedDigit())
                        .foregroundStyle(.secondary)
                    RoundedRectangle(cornerRadius: 3)
                        .fill(Color.appTint.opacity(count > 0 ? 0.85 : 0.15))
                        .frame(height: max(3, 70 * CGFloat(count) / CGFloat(most)))
                    Text("\(score)")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .frame(height: 104, alignment: .bottom)
        .padding(.vertical, 4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Scores: " + value.spread.enumerated().filter { $0.element > 0 }
            .map { "\($0.element) at \($0.offset)" }.joined(separator: ", "))
    }

    @ViewBuilder
    private func groups(_ title: String, _ groups: [Opinions.Group], album: Bool) -> some View {
        if !groups.isEmpty {
            Section {
                ForEach(Array(groups.prefix(5).enumerated()), id: \.offset) { index, group in
                    let row = HStack(spacing: Metrics.itemSpacing) {
                        Text("\(index + 1)")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.tertiary)
                            .frame(width: 20, alignment: .trailing)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(group.title).lineLimit(1)
                            if let artist = group.artist {
                                Text(artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                        }
                        Spacer(minLength: 8)
                        VStack(alignment: .trailing, spacing: 1) {
                            Text(Opinions.text(group.average))
                                .font(.footnote.weight(.semibold).monospacedDigit())
                                .foregroundStyle(Color.appTint)
                            Text("\(group.songs) songs")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    if let id = group.id {
                        NavigationLink(value: album
                            ? Destination.album(AlbumRef(id: id, name: group.title, artist: group.artist))
                            : Destination.artist(ArtistRef(id: id, name: group.title))) { row }
                    } else {
                        row
                    }
                }
            } header: {
                Text(title)
            } footer: {
                Text("By the average of their songs' scores, three songs or more.")
            }
        }
    }

    private func line<Trailing: View>(_ item: Opinions.Item, rank: Int?, @ViewBuilder trailing: () -> Trailing) -> some View {
        HStack(spacing: Metrics.itemSpacing) {
            if let rank {
                Text("\(rank)")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .frame(width: 20, alignment: .trailing)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(item.title).lineLimit(1)
                Text(item.artist ?? "").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 8)
            VStack(alignment: .trailing, spacing: 1) { trailing() }
        }
        .accessibilityElement(children: .combine)
    }
}
