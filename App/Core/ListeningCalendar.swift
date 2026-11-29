import Foundation

/// The calendar of listening: a year as a grid, a column a week and a row a day of the week,
/// each day shaded by how long it was listened to. The grid is worked out here, so the phone
/// and the Linux app draw the same one.
enum ListeningCalendar {
    struct Cell: Equatable, Sendable {
        let date: Date
        /// The week, counting from the first week that starts in or before the year.
        let column: Int
        /// The day of the week, 0 for the calendar's first weekday.
        let row: Int
        let seconds: Int

        var shade: Int { ListeningCalendar.shade(seconds: seconds) }
    }

    struct Year: Equatable, Sendable {
        let year: Int
        /// Weeks across the grid.
        let columns: Int
        /// The days from the year's first day to its last, or to today when this is the year
        /// it is. Days before the year's first day in its first week are left out.
        let cells: [Cell]
    }

    /// 0 for no music, then 1 to 4 for more: under half an hour, under an hour, under two hours,
    /// and two hours or more. The top shade is open-ended, so a day of it is never capped.
    static func shade(seconds: Int) -> Int {
        if seconds < 1 { return 0 }
        if seconds < 1_800 { return 1 }
        if seconds < 3_600 { return 2 }
        if seconds < 7_200 { return 3 }
        return 4
    }

    /// One calendar year's grid, or nil when the calendar cannot make its dates.
    static func year(_ year: Int, seconds: [Date: Int], today: Date = .now, calendar: Calendar = .current) -> Year? {
        guard let january = calendar.date(from: DateComponents(year: year, month: 1, day: 1)),
              let start = calendar.dateInterval(of: .weekOfYear, for: january)?.start,
              let december = calendar.date(from: DateComponents(year: year, month: 12, day: 31))
        else { return nil }

        let last = min(december, calendar.startOfDay(for: today))
        var cells: [Cell] = []
        var day = start
        while day <= last {
            if calendar.component(.year, from: day) == year {
                let offset = calendar.dateComponents([.day], from: start, to: day).day ?? 0
                cells.append(Cell(date: day, column: offset / 7, row: offset % 7, seconds: seconds[day] ?? 0))
            }
            guard let next = calendar.date(byAdding: .day, value: 1, to: day) else { break }
            day = next
        }
        return Year(year: year, columns: (cells.last?.column ?? -1) + 1, cells: cells)
    }
}
