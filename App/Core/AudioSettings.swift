import Foundation
import Observation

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
        static let enhancement = "audio.enhance.enabled"
        static func enhancementLevel(_ part: SoundEnhancement.Part) -> String { "audio.enhance.\(part.rawValue)" }

        static let legacyEnabled = "audio.enhanced.enabled"
        static let legacyGains = "audio.eq.gains"
    }

    var loudnessLeveling: Bool {
        didSet {
            save(loudnessLeveling, Key.leveling)
            SettingsLog.changed("Loudness leveling", from: oldValue, to: loudnessLeveling)
        }
    }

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

    var sweetFades: Bool {
        didSet {
            save(sweetFades, Key.sweetFades)
            SettingsLog.changed("Sweet Fades", from: oldValue, to: sweetFades)
        }
    }

    var beatMatchedFades: Bool {
        didSet {
            save(beatMatchedFades, Key.beatMatchedFades)
            SettingsLog.changed("Beat-matched fades", from: oldValue, to: beatMatchedFades)
        }
    }

    var enhancement: SoundEnhancement {
        didSet {
            if enhancement.isOn != oldValue.isOn {
                SettingsLog.changed("Sound enhancement", from: oldValue.isOn, to: enhancement.isOn)
            }
            UserDefaults.standard.set(enhancement.isOn, forKey: Key.enhancement)
            for part in SoundEnhancement.Part.allCases {
                UserDefaults.standard.set(enhancement[part], forKey: Key.enhancementLevel(part))
            }
            onChange?()
        }
    }

    var onChange: (() -> Void)?

    var equalizer: Bool {
        didSet {
            save(equalizer, Key.equalizer)
            SettingsLog.changed("Equalizer", from: oldValue, to: equalizer)
            rememberForOutput()
        }
    }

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

    private(set) var output: OutputDevice?

    private(set) var profiles: EqualizerProfiles {
        didSet {
            let encoded = try? JSONEncoder().encode(profiles)
            UserDefaults.standard.set(encoded, forKey: Key.profiles)
        }
    }

    private var isSwitchingOutput = false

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
        var enhancement = SoundEnhancement(isOn: defaults.bool(forKey: Key.enhancement))
        for part in SoundEnhancement.Part.allCases {
            if let level = defaults.object(forKey: Key.enhancementLevel(part)) as? Double { enhancement[part] = level }
        }
        self.enhancement = enhancement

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
            let carried = Equalizer.resample(legacy, from: [60, 250, 1_000, 4_000, 12_000])
            bands = carried
            equalizer = defaults.bool(forKey: Key.legacyEnabled) && carried.contains { abs($0) > 0.01 }
            presetName = Preset.match(carried, among: Preset.builtIn)?.name ?? Preset.custom
        } else {
            bands = Array(repeating: 0, count: Equalizer.bandCount)
            equalizer = defaults.bool(forKey: Key.equalizer)
        }

    }

    var isFlat: Bool {
        bands.allSatisfy { abs($0) < 0.01 }
    }

    var allPresets: [Preset] { Preset.builtIn + customPresets }

    func setGain(_ value: Float, forBand index: Int) {
        guard bands.indices.contains(index) else { return }
        bands[index] = min(max(value, Equalizer.gainRange.lowerBound), Equalizer.gainRange.upperBound)
        presetName = Preset.match(bands, among: allPresets)?.name ?? Preset.custom
    }

    func apply(_ preset: Preset) {
        bands = preset.gains
        if let preamp = preset.preamp { equalizerPreamp = preamp }
        presetName = preset.name
    }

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
        log("imported \(curve.format) from \(source): \(Self.describe(bands))"
            + (curve.preamp.map { String(format: ", preamp %.1f dB", $0) } ?? ""))
        return curve
    }

    var curveText: String {
        EqualizerImport.text(bands: bands, preamp: equalizerPreamp)
    }

    func noteExported(_ how: String) {
        log("\(how) \"\(presetName)\": \(Self.describe(bands)), preamp \(String(format: "%.1f", equalizerPreamp)) dB")
    }

    func outputChanged(to device: OutputDevice) {
        guard device != output else { return }
        guard device.id != output?.id else {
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
        let what = curve.isOn ? "\"\(curve.presetName)\" \(Self.describe(curve.bands)), preamp \(String(format: "%.1f", curve.preamp)) dB" : "off"
        let whose = !isNew ? "its own" : previous == nil ? "the one already set" : "new here"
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

    private func save(_ value: Any, _ key: String) {
        UserDefaults.standard.set(value, forKey: key)
        onChange?()
    }

    struct Preset: Codable, Identifiable, Hashable, Sendable {
        let name: String
        let gains: [Float]
        var preamp: Float? = nil

        var id: String { name }

        static let custom = "Custom"

        static let flat = Preset(name: "Flat", gains: Array(repeating: 0, count: Equalizer.bandCount))

        /// Gentle on purpose: heavy-handed presets clip on loud masters.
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
