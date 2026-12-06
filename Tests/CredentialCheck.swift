import Foundation

@main
struct CredentialCheck {
    private struct Example: Codable, Equatable {
        let value: String
    }

    static func main() async throws {
        let fixture = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let directory = fixture.appendingPathComponent("ReelSignal")
        defer { try? FileManager.default.removeItem(at: fixture) }
        let store = CredentialStore(directory: directory)
        let file = directory.appendingPathComponent("local-secrets.json")
        let current = Example(value: "fixture-current")

        let empty = try store.load(Example.self, account: "Trakt")
        precondition(empty == nil)
        try store.save(current, account: "Trakt")
        let reopened = try CredentialStore(directory: directory).load(Example.self, account: "Trakt")
        precondition(reopened == current)

        try await withThrowingTaskGroup(of: Void.self) { group in
            for number in 0..<12 {
                group.addTask { try store.save(current, account: "concurrent-\(number)") }
            }
            try await group.waitForAll()
        }
        for number in 0..<12 {
            let saved = try store.load(Example.self, account: "concurrent-\(number)")
            precondition(saved == current)
        }

        try store.delete(account: "Trakt")
        let removed = try store.load(Example.self, account: "Trakt")
        precondition(removed == nil)
        try verifyMode(directory, 0o700)
        try verifyMode(file, 0o600)

        let outside = fixture.appendingPathComponent("other.json")
        let encoded = try JSONEncoder().encode(Example(value: "outside"))
        try encoded.write(to: outside)
        try FileManager.default.removeItem(at: file)
        try FileManager.default.createSymbolicLink(at: file, withDestinationURL: outside)
        do {
            try store.save(current, account: "Trakt")
            fatalError("Followed a symlink to a credential file")
        } catch {
            let unchanged = try Data(contentsOf: outside)
            precondition(unchanged == encoded)
        }
        print("Credential fixtures passed: permissions, restart, concurrent writes, disconnect and symlink rejection")
    }

    private static func verifyMode(_ url: URL, _ expected: Int) throws {
        let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
        precondition((attrs[.posixPermissions] as? NSNumber)?.intValue == expected)
    }
}
