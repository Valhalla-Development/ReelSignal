import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Observation
#if canImport(Sparkle)
import Sparkle
#endif

struct ReleaseClient: Sendable {
    struct Release: Equatable, Sendable {
        let tag: String

        var url: URL {
            URL(string: "https://github.com/Valhalla-Development/ReelSignal/releases/tag")!
                .appendingPathComponent(tag)
        }
    }

    enum Result: Equatable, Sendable {
        case noRelease, upToDate, available(Release)
    }

    private struct GitHubRelease: Decodable {
        let tag_name: String
    }

    var session: URLSession = .shared

    func check(installedVersion: String) async throws -> Result {
        let endpoint = URL(string: "https://api.github.com/repos/Valhalla-Development/ReelSignal/releases/latest")!
        var request = URLRequest(url: endpoint, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        if http.statusCode == 404 { return .noRelease }
        guard http.statusCode == 200 else { throw URLError(.badServerResponse) }
        let release = try JSONDecoder().decode(GitHubRelease.self, from: data)
        guard release.tag_name.hasPrefix("v"),
              let latest = versionComponents(String(release.tag_name.dropFirst())),
              let installed = versionComponents(installedVersion) else {
            throw URLError(.cannotParseResponse)
        }
        if installed.lexicographicallyPrecedes(latest) {
            return .available(Release(tag: release.tag_name))
        }
        return .upToDate
    }

    private func versionComponents(_ version: String) -> [Int]? {
        let parts = version.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3 else { return nil }
        let numbers = parts.compactMap { part -> Int? in
            guard !part.isEmpty, part.utf8.allSatisfy({ (48...57).contains($0) }) else { return nil }
            return Int(part)
        }
        return numbers.count == 3 ? numbers : nil
    }
}

@MainActor
@Observable
final class AppUpdates {
    private(set) var available: ReleaseClient.Release?
    private(set) var isChecking = false
    private(set) var statusMessage: String?

    #if canImport(Sparkle)
    private let sparkle: SPUStandardUpdaterController? = {
        guard let feed = Bundle.main.object(forInfoDictionaryKey: "SUFeedURL") as? String,
              URL(string: feed)?.scheme == "https",
              let key = Bundle.main.object(forInfoDictionaryKey: "SUPublicEDKey") as? String,
              Data(base64Encoded: key)?.count == 32 else { return nil }

        return SPUStandardUpdaterController(updaterDelegate: nil, userDriverDelegate: nil)
    }()
    #endif

    var canInstallUpdates: Bool {
        #if canImport(Sparkle)
        return sparkle != nil
        #else
        return false
        #endif
    }

    func installUpdate() {
        #if canImport(Sparkle)
        sparkle?.checkForUpdates(nil)
        #endif
    }

    func monitor() {
        Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await check()
                do { try await Task.sleep(for: .seconds(24 * 60 * 60)) }
                catch { return }
            }
        }
    }

    func check() async {
        guard !isChecking else { return }
        isChecking = true
        statusMessage = nil
        defer { isChecking = false }
        do {
            let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
            switch try await ReleaseClient().check(installedVersion: version) {
            case .noRelease:
                available = nil
                statusMessage = "No releases available yet."
            case .upToDate:
                available = nil
                statusMessage = "You’re up to date."
            case .available(let release):
                available = release
            }
        } catch {
            statusMessage = "Couldn’t check for updates. Try again later."
        }
    }
}
