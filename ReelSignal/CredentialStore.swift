#if os(Linux)
import Glibc
#else
import Darwin
#endif
import Foundation

struct CredentialStore: Sendable {
    #if os(Linux)
    static let standard = CredentialStore(directory: {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let dataHome = ProcessInfo.processInfo.environment["XDG_DATA_HOME"]
        let base = dataHome.flatMap { $0.hasPrefix("/") ? URL(fileURLWithPath: $0) : nil }
            ?? home.appendingPathComponent(".local/share")
        return base.appendingPathComponent("reelsignal")
    }())
    #else
    static let standard = CredentialStore(directory: URL.applicationSupportDirectory.appendingPathComponent("ReelSignal"))
    #endif
    private static let filename = "local-secrets.json"
    let directory: URL

    private struct Failure: LocalizedError {
        let detail: String
        var errorDescription: String? { "Couldn’t access ReelSignal’s credentials. " + detail }
    }

    func load<Value: Decodable>(_ type: Value.Type, account: String) throws -> Value? {
        try withDirectory { fd in
            guard let entry = try readEntries(fd)[account] else { return nil }
            let data = try JSONSerialization.data(withJSONObject: entry, options: [.fragmentsAllowed])
            return try JSONDecoder().decode(type, from: data)
        }
    }

    func save<Value: Encodable>(_ value: Value, account: String) throws {
        let entry = try JSONSerialization.jsonObject(with: JSONEncoder().encode(value), options: [.fragmentsAllowed])
        try withDirectory { fd in
            var entries = try readEntries(fd)
            entries[account] = entry
            try write(entries, to: fd)
        }
    }

    func delete(account: String) throws {
        try withDirectory { fd in
            var entries = try readEntries(fd)
            if entries.removeValue(forKey: account) != nil {
                try write(entries, to: fd)
            }
        }
    }

    private func withDirectory<Value>(_ operation: (Int32) throws -> Value) throws -> Value {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let fd = open(directory.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { throw systemFailure() }
        defer { close(fd) }
        try secure(fd, mode: 0o700, type: S_IFDIR)

        // A lock on the directory stays valid when the JSON file is replaced.
        guard flock(fd, LOCK_EX) == 0 else { throw systemFailure() }
        defer { flock(fd, LOCK_UN) }
        return try operation(fd)
    }

    private func readEntries(_ directoryFD: Int32) throws -> [String: Any] {
        let fd = openat(directoryFD, Self.filename, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK)
        if fd < 0 && errno == ENOENT { return [:] }
        guard fd >= 0 else { throw systemFailure() }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? file.close() }
        try secure(fd, mode: 0o600, type: S_IFREG)
        guard let data = try file.readToEnd(),
              let entries = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure(detail: "The saved file has an invalid format.")
        }
        return entries
    }

    private func write(_ entries: [String: Any], to directoryFD: Int32) throws {
        let data = try JSONSerialization.data(withJSONObject: entries, options: [.prettyPrinted, .sortedKeys])
        let temporary = ".local-secrets-" + UUID().uuidString
        let fd = openat(directoryFD, temporary, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw systemFailure() }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { unlinkat(directoryFD, temporary, 0) }
        defer { try? file.close() }
        try secure(fd, mode: 0o600, type: S_IFREG)
        try file.write(contentsOf: data)
        try file.synchronize()
        guard renameat(directoryFD, temporary, directoryFD, Self.filename) == 0 else { throw systemFailure() }
    }

    private func secure(_ fd: Int32, mode: mode_t, type: mode_t) throws {
        var details = stat()
        guard fstat(fd, &details) == 0 else { throw systemFailure() }
        guard details.st_uid == geteuid(), details.st_mode & S_IFMT == type,
              type != S_IFREG || details.st_nlink == 1 else {
            throw Failure(detail: "The saved path isn’t an ordinary file owned by your user.")
        }
        if details.st_mode & 0o777 != mode {
            guard fchmod(fd, mode) == 0 else { throw systemFailure() }
        }
    }

    private func systemFailure() -> Failure {
        let code = errno
        return Failure(detail: String(cString: strerror(code)))
    }
}
