import Foundation
import Observation

/// Plexamp's playback settings: Loudness Leveling, its preamp and limiter, Sweet Fades,
/// and the ten-band equaliser.
///
/// These used to come with a caveat — EQ and crossfade applied to downloaded tracks only,
/// because they ran in an `AVAudioEngine` that cannot stream. They now run in the
/// processing tap on every `AVPlayerItem`, so they apply to everything, and the caveat
/// and its on/off switch are gone.
///
/// Defaults are Plexamp's: leveling on at +4 dB with the limiter, Sweet Fades on, the
/// equaliser off.
/// Every change is pushed straight into `dsp`, which the tap of whatever is playing reads
/// within one buffer — moving a slider never reloads the track.
@MainActor
@Observable
final class AudioSettings {
    private enum Key {
        static let leveling = "audio.leveling"
        static let preamp = "audio.preamp"
        static let limiter = "audio.limiter"
        static let sweetFades = "audio.sweetFades"
        static let beatMatchedFades = "audio.beatMatchedFades"
        static let equalizer = "audio.eq.enabled"
        static let bands = "audio.eq.bands"
        static let equalizerPreamp = "audio.eq.preamp"
        static let preset = "audio.eq.preset"
        static let custom = "audio.eq.custom"
        static let profiles = "audio.eq.profiles"

        // The five-band engine EQ this replaces. Read once, to carry a curve over.
        static let legacyEnabled = "audio.enhanced.enabled"
        static let legacyGains = "audio.eq.gains"
    }

    /// The live parameters every playing track's tap reads.
    let dsp = DSPSettingsStore()

    var loudnessLeveling: Bool {
        didSet {
            save(loudnessLeveling, Key.leveling)
            SettingsLog.changed("Loudness leveling", from: oldValue, to: loudnessLeveling)
        }
    }

    /// Decibels above the −18 LUFS reference. One of `LoudnessLeveling.preampOptions`.
    var preamp: Double {
        didSet {
            save(preamp, Key.preamp)
            SettingsLog.changed("Leveling preamp", from: oldValue, to: preamp)
        }
    }

    var limiter: Bool {
        didSet {
            save(limiter, Key.limiter)
            SettingsLog.changed("Limiter", from: oldValue, to: limiter)
        }
    }

    /// Plexamp's smart crossfade: every transition fades except within an album played in
    /// order, for as long as the two tracks' own shapes allow.
    var sweetFades: Bool {
        didSet {
            UserDefaults.standard.set(sweetFades, forKey: Key.sweetFades)
            SettingsLog.changed("Sweet Fades", from: oldValue, to: sweetFades)
            onTransitionsChange?()
        }
    }

    /// Sweet Fades that land the incoming track's beats on the outgoing one's, for pairs
    /// whose tempos allow it — see `BeatMatch`. Off unless asked for, and only ever on top
    /// of Sweet Fades: with that off, this does nothing.
    var beatMatchedFades: Bool {
        didSet {
            UserDefaults.standard.set(beatMatchedFades, forKey: Key.beatMatchedFades)
            SettingsLog.changed("Beat-matched fades", from: oldValue, to: beatMatchedFades)
            onTransitionsChange?()
        }
    }

    /// Fired when a setting changes how transitions sound, so the player can re-plan the
    /// ones it has already lined up. Leveling and the EQ need no such call: the tap of
    /// whatever is playing reads them live.
    var onTransitionsChange: (() -> Void)?

    var equalizer: Bool {
        didSet {
            save(equalizer, Key.equalizer)
            SettingsLog.changed("Equalizer", from: oldValue, to: equalizer)
            rememberForOutput()
        }
    }

    /// Decibels, one per `Equalizer.frequencies` band.
    private(set) var bands: [Float] {
        didSet {
            save(bands, Key.bands)
            SettingsLog.changed(
                "Equalizer bands",
                from: oldValue.map { String(format: "%.1f", $0) }.joined(separator: " "),
                to: bands.map { String(format: "%.1f", $0) }.joined(separator: " ")
            )
            rememberForOutput()
        }
    }

    var equalizerPreamp: Float {
        didSet {
            save(equalizerPreamp, Key.equalizerPreamp)
            SettingsLog.changed("Equalizer preamp", from: oldValue, to: equalizerPreamp)
            rememberForOutput()
        }
    }

    private(set) var presetName: String {
        didSet {
            UserDefaults.standard.set(presetName, forKey: Key.preset)
            SettingsLog.changed("Equalizer preset", from: oldValue, to: presetName)
            rememberForOutput()
        }
    }

    /// Where the sound is going now, as the platform last said: the equaliser above is this
    /// output's own (`EqualizerProfiles`). Nil until it has said.
    private(set) var output: OutputDevice?

    /// Each output's own equaliser.
    private(set) var profiles: EqualizerProfiles {
        didSet {
            let encoded = try? JSONEncoder().encode(profiles)
            UserDefaults.standard.set(encoded, forKey: Key.profiles)
        }
    }

    /// Set while one output's curve is being put in place of another's, so the half-done
    /// state is not kept as either's.
    private var isSwitchingOutput = false

    /// Curves the user saved under their own names.
    private(set) var customPresets: [Preset] {
        didSet {
            let encoded = try? JSONEncoder().encode(customPresets)
            UserDefaults.standard.set(encoded, forKey: Key.custom)
        }
    }

    init() {
        let defaults = UserDefaults.standard
        loudnessLeveling = defaults.object(forKey: Key.leveling) as? Bool ?? true
        preamp = defaults.object(forKey: Key.preamp) as? Double ?? LoudnessLeveling.defaultPreamp
        limiter = defaults.object(forKey: Key.limiter) as? Bool ?? true
        sweetFades = defaults.object(forKey: Key.sweetFades) as? Bool ?? true
        beatMatchedFades = defaults.bool(forKey: Key.beatMatchedFades)
        equalizerPreamp = defaults.object(forKey: Key.equalizerPreamp) as? Float ?? 0
        presetName = defaults.string(forKey: Key.preset) ?? Preset.flat.name

        if let data = defaults.data(forKey: Key.profiles),
           let stored = try? JSONDecoder().decode(EqualizerProfiles.self, from: data) {
            profiles = stored
        } else {
            profiles = EqualizerProfiles()
        }

        if let data = defaults.data(forKey: Key.custom),
           let stored = try? JSONDecoder().decode([Preset].self, from: data) {
            customPresets = stored
        } else {
            customPresets = []
        }

        if let stored = defaults.array(forKey: Key.bands) as? [Float],
           stored.count == Equalizer.bandCount {
            bands = stored
            equalizer = defaults.bool(forKey: Key.equalizer)
        } else if let legacy = defaults.array(forKey: Key.legacyGains) as? [Float] {
            // The old five bands, interpolated onto the new ten, and switched on only if
            // the old EQ was both on and actually shaping something.
            let carried = Equalizer.resample(legacy, from: [60, 250, 1_000, 4_000, 12_000])
            bands = carried
            equalizer = defaults.bool(forKey: Key.legacyEnabled) && carried.contains { abs($0) > 0.01 }
            presetName = Preset.match(carried, among: Preset.builtIn)?.name ?? Preset.custom
        } else {
            bands = Array(repeating: 0, count: Equalizer.bandCount)
            equalizer = defaults.bool(forKey: Key.equalizer)
        }

        publish()
    }

    // MARK: - Equaliser

    var isFlat: Bool {
        bands.allSatisfy { abs($0) < 0.01 }
    }

    var allPresets: [Preset] { Preset.builtIn + customPresets }

    func setGain(_ value: Float, forBand index: Int) {
        guard bands.indices.contains(index) else { return }
        bands[index] = min(max(value, Equalizer.gainRange.lowerBound), Equalizer.gainRange.upperBound)
        // Any hand adjustment stops claiming to be a named preset.
        presetName = Preset.match(bands, among: allPresets)?.name ?? Preset.custom
        publish()
    }

    func apply(_ preset: Preset) {
        bands = preset.gains
        // A saved curve brings its own preamp (an AutoEQ correction's matters); the built-in
        // ones leave it where it is.
        if let preamp = preset.preamp { equalizerPreamp = preamp }
        presetName = preset.name
        publish()
    }

    /// Saves the current curve, and its preamp, under `name`, replacing a custom preset of
    /// the same name.
    func saveCurrent(as name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !Preset.builtIn.contains(where: { $0.name == trimmed }) else { return }
        customPresets.removeAll { $0.name == trimmed }
        customPresets.append(Preset(name: trimmed, gains: bands, preamp: equalizerPreamp))
        presetName = trimmed
        log("saved preset \"\(trimmed)\": \(Self.describe(bands)), preamp \(String(format: "%.1f", equalizerPreamp)) dB")
    }

    func deleteCustom(_ preset: Preset) {
        customPresets.removeAll { $0.name == preset.name }
        if presetName == preset.name { presetName = Preset.custom }
        log("deleted preset \"\(preset.name)\"")
    }

    // MARK: - Import and export

    /// A curve read from text (`EqualizerImport`): set, with its preamp, and switched on.
    /// Nil when nothing in the text is a curve. Saving it under a name is the caller's next
    /// step, so it can ask for one.
    @discardableResult
    func importCurve(_ text: String, from source: String) -> EqualizerImport.Curve? {
        guard let curve = EqualizerImport.parse(text) else {
            log("import from \(source): no curve in \(text.count) characters")
            return nil
        }
        bands = curve.bands
        if let preamp = curve.preamp { equalizerPreamp = min(max(preamp, -12), 6) }
        presetName = Preset.match(bands, among: allPresets)?.name ?? Preset.custom
        equalizer = true
        publish()
        log("imported \(curve.format) from \(source): \(Self.describe(bands))"
            + (curve.preamp.map { String(format: ", preamp %.1f dB", $0) } ?? ""))
        return curve
    }

    /// The curve as text another app, or this one, can read back: AutoEQ's FixedBandEQ.
    var curveText: String {
        EqualizerImport.text(bands: bands, preamp: equalizerPreamp)
    }

    /// For the log: the curve copied, shared or saved to a file.
    func noteExported(_ how: String) {
        log("\(how) \"\(presetName)\": \(Self.describe(bands)), preamp \(String(format: "%.1f", equalizerPreamp)) dB")
    }

    // MARK: - Each output's own

    /// The platform's word that the sound now goes to `device`: what was set is kept as the
    /// last output's, and `device`'s own curve put in its place (`EqualizerProfiles`).
    func outputChanged(to device: OutputDevice) {
        guard device != output else { return }
        guard device.id != output?.id else {
            // Renamed, nothing more.
            output = device
            rememberForOutput()
            return
        }
        let previous = output
        let (curve, isNew) = profiles.switching(from: previous, current: currentCurve, to: device)
        output = device
        isSwitchingOutput = true
        equalizer = curve.isOn
        bands = curve.bands
        equalizerPreamp = curve.preamp
        presetName = curve.presetName
        isSwitchingOutput = false
        publish()
        let what = curve.isOn ? "\"\(curve.presetName)\" \(Self.describe(curve.bands)), preamp \(String(format: "%.1f", curve.preamp)) dB" : "off"
        let whose = !isNew ? "its own" : previous == nil ? "the one already set" : "new here, so off"
        log("output now \(device.name) (was \(previous?.name ?? "not known yet")): \(whose), \(what)")
    }

    private var currentCurve: EqualizerCurve {
        EqualizerCurve(isOn: equalizer, bands: bands, preamp: equalizerPreamp, presetName: presetName)
    }

    private func rememberForOutput() {
        guard !isSwitchingOutput, let output else { return }
        profiles.remember(currentCurve, for: output)
    }

    private func log(_ line: String) {
        Task { await Diagnostics.shared.record("eq", line) }
    }

    private static func describe(_ bands: [Float]) -> String {
        "[" + bands.map { String(format: "%g", $0) }.joined(separator: " ") + "]"
    }

    // MARK: - Publishing

    /// Pushes everything into the store the audio thread reads. Called after any change;
    /// cheap, and coalescing it would only add a way for the two to disagree.
    func publish() {
        let leveling = loudnessLeveling
        let preamp = preamp
        let limiter = limiter
        let equalizer = equalizer
        let equalizerPreamp = equalizerPreamp
        var lanes = SIMD16<Float>(repeating: 0)
        for (index, gain) in bands.enumerated() where index < 16 { lanes[index] = gain }

        dsp.update { parameters in
            parameters.loudnessLeveling = leveling
            parameters.preamp = preamp
            parameters.limiter = limiter
            parameters.equalizer = equalizer
            parameters.bands = lanes
            parameters.equalizerPreamp = equalizerPreamp
        }
    }

    private func save(_ value: Any, _ key: String) {
        UserDefaults.standard.set(value, forKey: key)
        publish()
    }

    // MARK: - Presets

    struct Preset: Codable, Identifiable, Hashable, Sendable {
        let name: String
        let gains: [Float]
        /// A saved curve's own preamp; nil for the built-in ones and those saved before
        /// presets kept it.
        var preamp: Float? = nil

        var id: String { name }

        static let custom = "Custom"

        static let flat = Preset(name: "Flat", gains: Array(repeating: 0, count: Equalizer.bandCount))

        /// Gentle on purpose. Heavy-handed presets clip on loud masters; the limiter
        /// catches that, but a curve that never needs it sounds better.
        static let builtIn: [Preset] = [
            flat,
            Preset(name: "Bass Boost", gains: [6, 5, 4, 2, 0, 0, 0, 0, 0, 0]),
            Preset(name: "Bass Reduce", gains: [-5, -4, -3, -1, 0, 0, 0, 0, 0, 0]),
            Preset(name: "Treble Boost", gains: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6]),
            Preset(name: "Vocal", gains: [-2, -2, -1, 0, 2, 3, 4, 3, 1, 0]),
            Preset(name: "Loudness", gains: [5, 4, 2, 0, -1, -1, 0, 2, 3, 4]),
            Preset(name: "Warm", gains: [3, 3, 2, 1, 0, 0, -1, -2, -3, -3]),
            Preset(name: "Late Night", gains: [-3, -2, -1, 0, 1, 2, 2, 1, 0, -1]),
        ]

        static func match(_ gains: [Float], among presets: [Preset]) -> Preset? {
            presets.first { preset in
                preset.gains.count == gains.count
                    && zip(preset.gains, gains).allSatisfy { abs($0 - $1) < 0.01 }
            }
        }
    }
}
