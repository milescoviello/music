import SwiftUI

/// What the screen works out from the play log, kept from one redraw to the next.
///
/// Every figure walks the whole log, up to 20,000 plays, several with calendar arithmetic,
/// and the export formats a date for every play. All of it ran in the body: once for each
/// server answer arriving as the screen opened, and again for every download that finished
/// while it was open. None of it changes until the log does, or the day.
@MainActor
final class HistoryFigures {
    struct Log {
        let streak: Int
        let byMonth: [(date: Date, count: Int)]
        let csv: String
        /// Every year of the log, empty ones included, and each year's grid of days.
        let years: [ListeningYear]
        let calendars: [ListeningCalendar.Year]
    }

    struct Windowed {
        let count: Int
        let seconds: Int
        let byHour: [Int]
        let byWeekday: [Int]
        let artists: [ListeningHistory.Ranked]
        let albums: [ListeningHistory.Ranked]
        let songs: [ListeningHistory.Ranked]
        let genres: [ListeningHistory.Ranked]
    }

    /// What the figures were worked out from: the log's length and its two ends, and the
    /// day, which moves the windows and the streak.
    private struct Key: Equatable {
        let count: Int
        let first: UUID?
        let last: UUID?
        let day: Date
        let library: Int
    }

    private var key: Key?
    private var madeLog: Log?
    private var madeWindows: [ListeningHistory.Window: Windowed] = [:]

    func log(of history: ListeningHistory) -> Log {
        refresh(history)
        if let madeLog { return madeLog }
        let years = history.years()
        let seconds = history.secondsByDay()
        let made = Log(
            streak: history.streak, byMonth: history.playsByMonth(), csv: Self.csv(history.shown),
            years: years, calendars: years.compactMap { ListeningCalendar.year($0.year, seconds: seconds) }
        )
        madeLog = made
        return made
    }

    func windowed(_ window: ListeningHistory.Window, of history: ListeningHistory) -> Windowed {
        refresh(history)
        if let known = madeWindows[window] { return known }
        let made = Windowed(
            count: history.plays(in: window).count,
            seconds: history.totalSeconds(in: window),
            byHour: history.playsByHour(in: window),
            byWeekday: history.playsByWeekday(in: window),
            artists: history.topArtists(in: window),
            albums: history.topAlbums(in: window),
            songs: history.topSongs(in: window),
            genres: history.topGenres(in: window)
        )
        madeWindows[window] = made
        return made
    }

    /// Reading the log here is also what has the screen redraw when it changes.
    private func refresh(_ history: ListeningHistory) {
        let plays = history.shown
        let now = Key(
            count: plays.count, first: plays.first?.id, last: plays.last?.id,
            day: Calendar.current.startOfDay(for: .now), library: history.filterRevision
        )
        guard now != key else { return }
        key = now
        madeLog = nil
        madeWindows = [:]
    }

    /// One row per play, so a spreadsheet can do whatever this screen does not.
    private static func csv(_ plays: [ListeningHistory.Play]) -> String {
        let formatter = ISO8601DateFormatter()
        func escaped(_ field: String) -> String {
            "\"" + field.replacingOccurrences(of: "\"", with: "\"\"") + "\""
        }
        let header = "played_at,title,artist,album,genre,seconds"
        let rows = plays.map { play in
            [
                formatter.string(from: play.at),
                escaped(play.title),
                escaped(play.artist),
                escaped(play.album),
                escaped(play.genre ?? ""),
                String(play.duration),
            ].joined(separator: ",")
        }
        return ([header] + rows).joined(separator: "\n")
    }
}

/// Its own view, because it reads the downloads catalog: in the screen's body, every
/// track a download finished redrew all of Stats, and the artwork figure is a listing of
/// a directory.
struct StorageSection: View {
    @Environment(DownloadCenter.self) private var downloads

    var body: some View {
        Section("On This Phone") {
            LabeledContent("Downloaded", value: "\(downloads.catalog.entries.count) tracks")
            LabeledContent("Audio", value: downloads.catalog.totalBytes.asFileSize)
            LabeledContent("Artwork", value: ArtworkStore.diskUsage().asFileSize)
        }
    }
}

/// Plays by day of the week, Sunday first, with the day's first letter under each bar.
struct WeekdayChart: View {
    let values: [Int]

    var body: some View {
        let peak = max(values.max() ?? 1, 1)
        let calendar = Calendar.current

        HStack(alignment: .bottom, spacing: 8) {
            ForEach(Array(values.enumerated()), id: \.offset) { day, value in
                VStack(spacing: 4) {
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(value == 0 ? Color.secondary.opacity(0.15) : Color.appTint)
                        .frame(height: max(2, CGFloat(value) / CGFloat(peak) * 50))
                    Text(calendar.veryShortWeekdaySymbols[day])
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                .frame(maxWidth: .infinity)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(calendar.weekdaySymbols[day]): \(value) plays")
            }
        }
    }
}

/// One year of the calendar: a square a day, a column a week, shaded by the time listened.
/// It opens on its newest weeks, at the right.
struct YearGrid: View {
    let year: ListeningCalendar.Year
    /// A day tapped, by where it starts.
    var onTap: (Date) -> Void = { _ in }

    private let side: CGFloat = 11
    private let gap: CGFloat = 2

    var body: some View {
        let step = side + gap
        HStack(alignment: .center, spacing: 8) {
            Text(String(year.year))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 36, alignment: .leading)

            ScrollView(.horizontal, showsIndicators: false) {
                Canvas { context, _ in
                    for cell in year.cells {
                        let rect = CGRect(x: CGFloat(cell.column) * step, y: CGFloat(cell.row) * step, width: side, height: side)
                        context.fill(Path(roundedRect: rect, cornerRadius: 2.5), with: .color(Self.fill(cell.shade)))
                    }
                }
                .frame(width: CGFloat(year.columns) * step, height: 7 * step)
                .contentShape(Rectangle())
                .onTapGesture(coordinateSpace: .local) { point in
                    let column = Int(point.x / step), row = Int(point.y / step)
                    if let cell = year.cells.first(where: { $0.column == column && $0.row == row }) {
                        onTap(cell.date)
                    }
                }
            }
            .defaultScrollAnchor(.trailing)
            .frame(height: 7 * step)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(year.year): \(year.cells.filter { $0.seconds > 0 }.count) days with music")
    }

    private static func fill(_ shade: Int) -> Color {
        guard shade > 0 else { return Color.secondary.opacity(0.15) }
        return Color.appTint.opacity([0.35, 0.6, 0.8, 1][shade - 1])
    }
}

/// Plays by hour of day. A bar chart rather than Swift Charts: this is one axis of
/// twenty-four integers, and the framework dependency buys nothing at that size.
struct HourChart: View {
    let values: [Int]

    var body: some View {
        let peak = max(values.max() ?? 1, 1)

        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(values.enumerated()), id: \.offset) { hour, value in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(value == 0 ? Color.secondary.opacity(0.15) : Color.appTint)
                        .frame(height: max(2, CGFloat(value) / CGFloat(peak) * 60))
                        .accessibilityLabel("\(hour):00, \(value) plays")
                }
            }

            HStack {
                Text("12a").font(.caption2).foregroundStyle(.tertiary)
                Spacer()
                Text("12p").font(.caption2).foregroundStyle(.tertiary)
                Spacer()
                Text("11p").font(.caption2).foregroundStyle(.tertiary)
            }
        }
    }
}

/// The last 30 days.
/// Plays per month, from the first in the log to this one: all time, like the rest.
struct MonthChart: View {
    let months: [(date: Date, count: Int)]

    var body: some View {
        let peak = max(months.map(\.count).max() ?? 1, 1)

        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(months.enumerated()), id: \.offset) { _, month in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(month.count == 0 ? Color.secondary.opacity(0.15) : Color.appTint.opacity(0.8))
                        .frame(height: max(2, CGFloat(month.count) / CGFloat(peak) * 44))
                        .accessibilityLabel("\(month.date.formatted(.dateTime.month(.wide).year())): \(month.count) plays")
                }
            }
            if let first = months.first?.date {
                Text("By month, since \(first.formatted(.dateTime.month(.abbreviated).year()))")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
        }
    }
}
