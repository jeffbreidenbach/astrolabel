import Foundation

/// One line per frame to Documents/telemetry.log, in debug builds only;
/// release builds write nothing. Fetch it from a phone with
/// `ios/pull-logs.sh`.
enum Telemetry {
    #if DEBUG
    static let enabled = true
    #else
    static let enabled = false
    #endif

    static let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    /// Kept across launches; rotated to telemetry.old.log past this size.
    private static let maxBytes = 40 << 20
    private static let queue = DispatchQueue(label: "telemetry", qos: .utility)
    private static var out: FileHandle?
    private static let stamp: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "HH:mm:ss.SSS"
        return f
    }()

    static func line(_ text: @autoclosure () -> String) {
        guard enabled else { return }
        let (now, t) = (Date(), text())
        queue.async {
            if out == nil { open(now) }
            out?.write(Data("\(stamp.string(from: now)) \(t)\n".utf8))
        }
    }

    private static func open(_ now: Date) {
        let fm = FileManager.default
        let (f, old) = (dir.appendingPathComponent("telemetry.log"), dir.appendingPathComponent("telemetry.old.log"))
        if let n = try? f.resourceValues(forKeys: [.fileSizeKey]).fileSize, n > maxBytes {
            try? fm.removeItem(at: old)
            try? fm.moveItem(at: f, to: old)
        }
        if !fm.fileExists(atPath: f.path) { fm.createFile(atPath: f.path, contents: nil) }
        out = try? FileHandle(forWritingTo: f)
        _ = try? out?.seekToEnd()
        out?.write(Data("\(now) launch \(AppInfo.version)\n".utf8))
    }
}

enum AppInfo {
    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?"
}
