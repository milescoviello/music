import SwiftUI

struct SoundEnhancementSection: View {
    @Environment(AudioSettings.self) private var audio

    var body: some View {
        @Bindable var audio = audio

        Section {
            Toggle("Sound Enhancement", isOn: $audio.enhancement.isOn)
            if audio.enhancement.isOn {
                ForEach(SoundEnhancement.Part.allCases) { part in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack {
                            Text(part.title)
                            Spacer()
                            Text("\(Int((audio.enhancement[part] * 100).rounded()))%")
                                .font(.footnote.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        Text(part.about)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                        Slider(value: $audio.enhancement[part], in: 0...1, step: 0.05)
                            .accessibilityLabel(part.title)
                    }
                }
            }
        } footer: {
            Text("""
            Five touches over everything that plays. The sound is no longer the file's own while \
            this is on, and the signal path says so.
            """)
        }
    }
}
