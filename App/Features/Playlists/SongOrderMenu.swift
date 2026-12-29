import SwiftUI

struct SongOrderMenu: View {
    @Binding var order: SongOrder
    let hasDates: Bool

    var body: some View {
        Menu {
            Picker("Sort By", selection: Binding(get: { order.by }, set: { order = SongOrder(by: $0) })) {
                ForEach(SongSort.allCases.filter { $0 != .added || hasDates }) { sort in
                    Text(sort.title).tag(sort)
                }
            }
            .pickerStyle(.inline)
            if let directions = order.by.directions {
                Picker("Direction", selection: $order.isReversed) {
                    Text(directions.natural).tag(false)
                    Text(directions.reversed).tag(true)
                }
                .pickerStyle(.inline)
                .labelsHidden()
            }
        } label: {
            Image(systemName: "arrow.up.arrow.down")
        }
        .accessibilityLabel("Sort songs")
        .accessibilityValue(order.by.title)
    }
}
