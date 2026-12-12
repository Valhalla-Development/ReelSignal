import Foundation

enum DiagnosticLog {
    static var directory: URL {
        #if os(Linux)
        let state = ProcessInfo.processInfo.environment["XDG_STATE_HOME"].flatMap {
            $0.hasPrefix("/") ? URL(fileURLWithPath: $0) : nil
        } ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/state")
        return state.appendingPathComponent("reelsignal")
        #else
        return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Logs/ReelSignal")
        #endif
    }

    static var current: URL { directory.appendingPathComponent("reelsignal.log") }
    static var previous: URL { directory.appendingPathComponent("reelsignal.old.log") }
    private static let limit = 512 * 1024
    private static let lock = NSLock()

    // Callers provide diagnostic events, never raw responses, URLs or credentials.
    static func record(_ category: String, _ message: String) {
        lock.withLock {
            let files = FileManager.default
            let line = Data("\(Date.now.ISO8601Format()) [\(category)] \(message)\n".utf8)
            do {
                try files.createDirectory(at: directory, withIntermediateDirectories: true,
                                          attributes: [.posixPermissions: 0o700])
                if let size = try? files.attributesOfItem(atPath: current.path)[.size] as? Int,
                   size + line.count > limit {
                    if files.fileExists(atPath: previous.path) { try files.removeItem(at: previous) }
                    try files.moveItem(at: current, to: previous)
                }
                if !files.fileExists(atPath: current.path) {
                    guard files.createFile(atPath: current.path, contents: nil,
                                           attributes: [.posixPermissions: 0o600]) else { return }
                }
                let handle = try FileHandle(forWritingTo: current)
                defer { try? handle.close() }
                try handle.seekToEnd()
                try handle.write(contentsOf: line)
            } catch {
                // A logging failure must not interrupt playback.
            }
        }
    }

    static func reason(_ error: Error) -> String {
        if let urlError = error as? URLError { return "network error \(urlError.errorCode)" }
        return String(describing: type(of: error))
    }
}
