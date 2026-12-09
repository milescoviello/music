import Foundation
#if canImport(Darwin)
import Darwin
#if canImport(UIKit)
import UIKit
#endif

/// What the app costs the device, for the log's report: the memory it holds and the most it
/// has held, how far it is from the system's limit, the processor time it has used (all of
/// it, and its share since the report before), how warm the device is, and its battery.
/// Without it, "how much does the app use" had no answer in the logs.
@MainActor
enum ResourceUse {
    private struct Reading {
        var cpuSeconds: Double
        var at: Date
    }

    /// The reading the last report was made from: the processor's share is since then.
    private static var last: Reading?
    /// When this process started, from the kernel's record of it. A time taken on first use
    /// was the first snapshot's, and every report said "since launch (0 s ago)". Nil when the
    /// kernel does not say.
    private static let launchedAt: Date? = {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&name, u_int(name.count), &info, &size, nil, 0) == 0 else { return nil }
        let start = info.kp_proc.p_un.__p_starttime
        guard start.tv_sec > 0 else { return nil }
        return Date(timeIntervalSince1970: Double(start.tv_sec) + Double(start.tv_usec) / 1_000_000)
    }()

    static func rows() -> [LogReport.Row] {
        var rows: [LogReport.Row] = []
        let megabytes = { (bytes: UInt64) in "\(bytes / 1_048_576) MB" }
        if let memory = memory() {
            var value = megabytes(memory.footprint)
            if memory.peak > 0 { value += ", the most \(megabytes(memory.peak))" }
            if let left = memory.headroom { value += ", \(megabytes(left)) before the system's limit" }
            rows.append(.init(label: "Memory", value: value))
        }
        let cpu = cpuSeconds()
        let now = Date.now
        var value = "\(format(cpu)) s of processor time since launch"
        if let launchedAt { value += " (\(duration(now.timeIntervalSince(launchedAt))) ago)" }
        if let last, now.timeIntervalSince(last.at) > 1 {
            let share = (cpu - last.cpuSeconds) / now.timeIntervalSince(last.at) * 100
            value += "; \(format(share))% of one core over the last \(duration(now.timeIntervalSince(last.at)))"
        }
        rows.append(.init(label: "Processor", value: value))
        last = Reading(cpuSeconds: cpu, at: now)
        rows.append(.init(label: "Heat", value: thermal()))
        #if canImport(UIKit)
        let device = UIDevice.current
        device.isBatteryMonitoringEnabled = true
        if device.batteryLevel >= 0 {
            let state: String
            switch device.batteryState {
            case .charging: state = "charging"
            case .full: state = "full"
            case .unplugged: state = "on battery"
            default: state = "unknown"
            }
            let low = ProcessInfo.processInfo.isLowPowerModeEnabled ? ", Low Power Mode" : ""
            rows.append(.init(label: "Battery", value: "\(Int((device.batteryLevel * 100).rounded()))%, \(state)\(low)"))
        }
        #endif
        return rows
    }

    /// One line for the log itself, every report: the same numbers, short.
    static func line() -> String {
        var parts: [String] = []
        if let memory = memory() { parts.append("memory \(memory.footprint / 1_048_576) MB (most \(memory.peak / 1_048_576) MB)") }
        parts.append("processor \(format(cpuSeconds())) s since launch")
        parts.append("heat \(thermal())")
        return parts.joined(separator: ", ")
    }

    private static func thermal() -> String {
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: return "normal"
        case .fair: return "warm"
        case .serious: return "hot"
        case .critical: return "critical"
        @unknown default: return "unknown"
        }
    }

    /// User and system time together, in seconds.
    private static func cpuSeconds() -> Double {
        var usage = rusage()
        guard getrusage(RUSAGE_SELF, &usage) == 0 else { return 0 }
        let seconds = { (time: timeval) in Double(time.tv_sec) + Double(time.tv_usec) / 1_000_000 }
        return seconds(usage.ru_utime) + seconds(usage.ru_stime)
    }

    #if canImport(Darwin)
    /// This task's port, asked for once (`mach_task_self_` is a global Swift 6 will not read).
    private static let task: mach_port_t = task_self_trap()

    /// What iOS counts against the app: its footprint now, the most it has been, and, on
    /// the phone, how much more it may take before the system ends it.
    private static func memory() -> (footprint: UInt64, peak: UInt64, headroom: UInt64?)? {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(task, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return nil }
        var headroom: UInt64?
        #if os(iOS)
        headroom = UInt64(os_proc_available_memory())
        #endif
        return (info.phys_footprint, UInt64(max(info.ledger_phys_footprint_peak, 0)), headroom)
    }
    #else
    private static func memory() -> (footprint: UInt64, peak: UInt64, headroom: UInt64?)? { nil }
    #endif

    private static func format(_ value: Double) -> String {
        value < 10 ? String(format: "%.1f", value) : String(format: "%.0f", value)
    }

    private static func duration(_ seconds: TimeInterval) -> String {
        let minutes = Int(seconds / 60)
        if minutes < 1 { return "\(Int(seconds)) s" }
        if minutes < 120 { return "\(minutes) min" }
        return "\(minutes / 60) h \(minutes % 60) min"
    }
}
#else
/// Off Apple's systems (the old Swift desktop build): nothing read.
enum ResourceUse {
    static func rows() -> [LogReport.Row] { [] }
    static func line() -> String { "not read on this system" }
}
#endif
