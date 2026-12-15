import SwiftUI
import UniformTypeIdentifiers

/// Plexamp's Playback settings: Loudness Leveling, Sweet Fades and the equaliser.
///
/// All three now apply to every track, streamed or downloaded — they run in the
/// processing tap inside the player rather than in a separate engine that could only
/// read local files — so the old "downloaded tracks only" switch and its caveat are gone.
/// Every control takes effect on the track already playing, within a fraction of a second.
struct AudioSettingsView: View {
    @Environment(AppState.self) private var appState
    @Environment(AudioSettings.self) private var audio
    @Environment(AutoplayService.self) private var autoplay
    /// The instrumental filter, as the engine keeps it.
    @State private var voicesChoice = voiceFilter()

    var body: some View {
        @Bindable var audio = audio
        @Bindable var autoplay = autoplay

        Form {
            Group {
                Section {
                    Toggle("Loudness Leveling", isOn: $audio.loudnessLeveling)

                    Picker("Preamp", selection: $audio.preamp) {
                        ForEach(LoudnessLeveling.preampOptions, id: \.self) { value in
                            Text(preampLabel(value)).tag(value)
                        }
                    }
                    .disabled(!audio.loudnessLeveling)

                    Toggle("Limiter", isOn: $audio.limiter)
                        .disabled(!audio.loudnessLeveling)
                } header: {
                    Text("Loudness Leveling")
                } footer: {
                    Text("""
                    Plays every track at a consistent volume, using the ReplayGain your \
                    server reads from each file. The preamp is how far above the −18 LUFS \
                    reference to aim; the limiter catches any peak that pushes past full \
                    scale. Tracks with no gain data play as they are.
                    """)
                }

                Section {
                    Toggle("Sweet Fades", isOn: $audio.sweetFades)
                    Toggle("Beat-Matched Fades", isOn: $audio.beatMatchedFades)
                        .disabled(!audio.sweetFades)
                } footer: {
                    Text("""
                    Crossfades between tracks, for as long as each pair's intro and outro \
                    allow — a long fade-out gets a long overlap, an abrupt ending almost none. \
                    An album played in order is always gapless.

                    Beat-Matched Fades lines up the beats of two tracks with close tempos, the \
                    way a DJ mixes, playing the incoming track at the outgoing one's tempo \
                    through the fade. It needs the sonic service's analysis of both tracks and \
                    a steady beat at the end of one and the start of the other; every other \
                    fade is a Sweet Fade as before.
                    """)
                }

                Section {
                    NavigationLink(value: Destination.equalizer) {
                        LabeledContent("Equalizer", value: audio.equalizer ? audio.presetName : "Off")
                    }
                } footer: {
                    Text("Ten bands, with presets and your own saved curves.")
                }

                Section {
                    Toggle("Autoplay", isOn: $autoplay.isEnabled)
                    Picker("Album Direction", selection: $autoplay.albumDirection) {
                        Text("Next Album").tag(AutoplayChoice.nextAlbum)
                        Text("Previous Album").tag(AutoplayChoice.previousAlbum)
                    }
                    .disabled(!autoplay.isEnabled)
                } header: {
                    Text("Autoplay")
                } footer: {
                    Text("""
                    When the queue is about to run out, keep going with whatever is chosen at \
                    the bottom of Up Next — the next album, a radio, the same decade. Never \
                    with repeat on, and never for a station or a mix, which keep themselves going.
                    """)
                }

                Section {
                    Picker("Play", selection: Binding(
                        get: { voicesChoice },
                        set: { key in if setVoiceFilter(key: key) { voicesChoice = key } }
                    )) {
                        Text("Any").tag("any")
                        Text("Instrumental Only").tag("instrumental")
                        Text("With Vocals Only").tag("vocals")
                    }
                } header: {
                    Text("Voices")
                } footer: {
                    Text("""
                    Keeps what plays by itself (Autoplay, stations, mixes) and search's songs to \
                    instrumental tracks, or to tracks with vocals, as the server's analysis hears \
                    them. A song it has not analysed counts as sung.
                    """)
                }

                Section {
                    Toggle("Skips Shape What Plays", isOn: Binding(
                        get: { appState.skips.shapesWhatPlays },
                        set: { appState.skips.shapesWhatPlays = $0 }
                    ))
                } header: {
                    Text("Skips")
                } footer: {
                    Text("""
                    Skips are always counted. With this on, a song skipped in its first 30 \
                    seconds also plays less in mixes, radio, Autoplay and shuffle, and two recent \
                    skips leave it out until it is played through or a few weeks pass.
                    """)
                }
            }
            .glassRow()
        }
        .navigationTitle("Playback")
    }

    private func preampLabel(_ value: Double) -> String {
        let text = value > 0 ? "+\(Int(value)) dB" : "\(Int(value)) dB"
        return value == LoudnessLeveling.defaultPreamp ? "\(text) (Default)" : text
    }
}

/// Plexamp's equaliser screen. Its own screen, and not a scrolling one where the screen is
/// tall enough: ten vertical faders inside a `Form` would fight the form's own vertical
/// scroll, and every attempt to scroll past them would move a band.
struct EqualizerView: View {
    @Environment(AudioSettings.self) private var audio

    @State private var isNamingPreset = false
    @State private var newPresetName = ""
    @State private var isPickingFile = false
    @State private var importFailed = false

    var body: some View {
        // A short screen (a foldable's outer one, a phone held sideways) ran it off the top and
        // the bottom: shorter faders and gaps first, and a scroll only where even those do not fit.
        ViewThatFits(in: .vertical) {
            controls(faderHeight: 180, spacing: 20)
            controls(faderHeight: 120, spacing: 12)
            ScrollView {
                controls(faderHeight: 120, spacing: 12)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .navigationTitle("Equalizer")
        .navigationBarTitleDisplayMode(.inline)
        .alert("Save Preset", isPresented: $isNamingPreset) {
            TextField("Name", text: $newPresetName)
            Button("Save") { audio.saveCurrent(as: newPresetName) }
            Button("Cancel", role: .cancel) {}
        }
        .alert("No EQ in That", isPresented: $importFailed) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("It takes AutoEQ's FixedBandEQ, ParametricEQ and GraphicEQ files, Equalizer APO's filter lines, or ten numbers, one per band.")
        }
        .fileImporter(isPresented: $isPickingFile, allowedContentTypes: [.plainText, .text, .data]) { result in
            guard case let .success(url) = result else { return }
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            guard let data = try? Data(contentsOf: url) else {
                importFailed = true
                return
            }
            importCurve(String(decoding: data, as: UTF8.self), from: "a file",
                        name: EqualizerImport.name(fromFile: url.lastPathComponent))
        }
    }

    private func controls(faderHeight: CGFloat, spacing: CGFloat) -> some View {
        @Bindable var audio = audio

        return VStack(alignment: .leading, spacing: spacing) {
            Toggle("Equalizer", isOn: $audio.equalizer)
                .font(.headline)

            GraphicEqualizer(audio: audio, height: faderHeight)
                .opacity(audio.equalizer ? 1 : 0.35)
                .disabled(!audio.equalizer)

            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text("Preamp")
                    Spacer()
                    Text(gainLabel(audio.equalizerPreamp))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Slider(value: $audio.equalizerPreamp, in: -12...6, step: 0.5)
            }
            .disabled(!audio.equalizer)

            HStack(spacing: 12) {
                Menu {
                    ForEach(audio.allPresets) { preset in
                        Button {
                            audio.apply(preset)
                        } label: {
                            if audio.presetName == preset.name {
                                Label(preset.name, systemImage: "checkmark")
                            } else {
                                Text(preset.name)
                            }
                        }
                    }

                    if !audio.customPresets.isEmpty {
                        Divider()
                        Menu("Delete Saved Preset") {
                            ForEach(audio.customPresets) { preset in
                                Button(preset.name, role: .destructive) {
                                    audio.deleteCustom(preset)
                                }
                            }
                        }
                    }
                } label: {
                    Label(audio.presetName, systemImage: "slider.vertical.3")
                }
                .buttonStyle(.bordered)

                Spacer()

                Button("Save…") {
                    newPresetName = ""
                    isNamingPreset = true
                }
                .disabled(audio.isFlat)

                Button("Flat") { audio.apply(.flat) }
                    .disabled(audio.isFlat)
            }
            .disabled(!audio.equalizer)

            // Not under the switch: an import turns the equaliser on.
            HStack(spacing: 12) {
                Menu {
                    Button {
                        importCurve(UIPasteboard.general.string ?? "", from: "the clipboard", name: "Imported")
                    } label: {
                        Label("Paste from Clipboard", systemImage: "doc.on.clipboard")
                    }
                    Button {
                        isPickingFile = true
                    } label: {
                        Label("From a File…", systemImage: "doc")
                    }
                } label: {
                    Label("Import", systemImage: "square.and.arrow.down")
                }
                .buttonStyle(.bordered)

                Spacer()

                Button {
                    UIPasteboard.general.string = audio.curveText
                    audio.noteExported("copied")
                } label: {
                    Label("Copy", systemImage: "doc.on.doc")
                }
                .disabled(!audio.equalizer)

                ShareLink(item: audio.curveText) {
                    Label("Share", systemImage: "square.and.arrow.up")
                }
                .simultaneousGesture(TapGesture().onEnded { audio.noteExported("shared") })
                .disabled(!audio.equalizer)
            }
            .labelStyle(.iconOnly)
            .font(.body)

            Text("Double-tap a band to flatten it. A curve that boosts everywhere is better as a lower preamp.")
                .font(.footnote)
                .foregroundStyle(.secondary)

            if let output = audio.output {
                Text(outputLine(output))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            Spacer(minLength: 0)
        }
        .padding(Metrics.gutter)
    }

    /// Set at once, then the name to keep it under asked for, already filled in.
    private func importCurve(_ text: String, from source: String, name: String) {
        guard audio.importCurve(text, from: source) != nil else {
            importFailed = true
            return
        }
        newPresetName = name
        isNamingPreset = true
    }

    /// Which output this curve is for, and what the others keep.
    private func outputLine(_ output: OutputDevice) -> String {
        let others = audio.profiles.all.filter { $0.name != output.name }
            .map { "\($0.name): \($0.curve.isOn ? $0.curve.presetName : "off")" }
        var line = "For \(output.name): each output keeps its own."
        if !others.isEmpty { line += " Others: " + others.joined(separator: ", ") + "." }
        return line
    }

    private func gainLabel(_ gain: Float) -> String {
        let text = String(format: "%.1f dB", gain)
        return gain > 0 ? "+\(text)" : text
    }
}

/// Ten vertical faders, the way a graphic EQ is drawn — so the curve is the shape on
/// screen rather than ten numbers in a list.
///
/// Hand-rolled rather than rotated `Slider`s: a rotated slider keeps its unrotated
/// layout size, which makes ten of them in a row impossible to lay out sensibly.
private struct GraphicEqualizer: View {
    let audio: AudioSettings
    let height: CGFloat

    var body: some View {
        HStack(alignment: .bottom, spacing: 0) {
            ForEach(0..<Equalizer.bandCount, id: \.self) { index in
                VStack(spacing: 6) {
                    Text(shortGain(audio.bands[index]))
                        .font(.system(size: 9, weight: .medium).monospacedDigit())
                        .foregroundStyle(abs(audio.bands[index]) < 0.01 ? .secondary : Color.appTint)

                    Fader(
                        value: audio.bands[index],
                        range: Equalizer.gainRange,
                        height: height,
                        onChange: { audio.setGain($0, forBand: index) }
                    )
                    .accessibilityLabel("\(Equalizer.labels[index]) hertz")
                    .accessibilityValue(shortGain(audio.bands[index]) + " decibels")
                    .accessibilityAdjustableAction { direction in
                        let step: Float = direction == .increment ? 0.5 : -0.5
                        audio.setGain(audio.bands[index] + step, forBand: index)
                    }

                    Text(Equalizer.labels[index])
                        .font(.system(size: 9).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity)
            }
        }
    }

    private func shortGain(_ gain: Float) -> String {
        let rounded = (gain * 2).rounded() / 2
        if abs(rounded) < 0.01 { return "0" }
        let text = rounded == rounded.rounded() ? String(Int(rounded)) : String(format: "%.1f", rounded)
        return rounded > 0 ? "+\(text)" : text
    }
}

private struct Fader: View {
    let value: Float
    let range: ClosedRange<Float>
    let height: CGFloat
    let onChange: (Float) -> Void

    var body: some View {
        let span = range.upperBound - range.lowerBound
        let fraction = CGFloat((value - range.lowerBound) / span)
        let knobY = height * (1 - fraction)
        let centreY = height * CGFloat(range.upperBound / span)

        ZStack(alignment: .top) {
            Capsule()
                .fill(.quaternary)
                .frame(width: 4, height: height)

            // The fill runs from 0 dB to the knob, so boosts and cuts read differently.
            Capsule()
                .fill(Color.appTint)
                .frame(width: 4, height: abs(knobY - centreY))
                .offset(y: min(knobY, centreY))

            Circle()
                .fill(.white)
                .shadow(radius: 1, y: 1)
                .frame(width: 18, height: 18)
                .offset(y: knobY - 9)
        }
        .frame(width: 28, height: height)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { drag in
                    let clamped = min(max(drag.location.y, 0), height)
                    let raw = range.upperBound - Float(clamped / height) * span
                    onChange((raw * 2).rounded() / 2)
                }
        )
        .onTapGesture(count: 2) { onChange(0) }
    }
}
