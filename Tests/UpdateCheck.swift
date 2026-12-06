import Foundation
import os

final class ReleaseProtocol: URLProtocol, @unchecked Sendable {
    static let fixture = OSAllocatedUnfairLock(initialState: (status: 404, tag: ""))

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let url = request.url!
        precondition(url.host == "api.github.com")
        precondition(url.path == "/repos/Valhalla-Development/ReelSignal/releases/latest")
        precondition(request.value(forHTTPHeaderField: "Authorization") == nil)
        let fixture = Self.fixture.withLock { $0 }
        let response = HTTPURLResponse(url: url, statusCode: fixture.status, httpVersion: nil, headerFields: nil)!
        let payload = try! JSONEncoder().encode(["tag_name": fixture.tag])
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: payload)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

@main
struct UpdateCheck {
    static func main() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ReleaseProtocol.self]
        let releases = ReleaseClient(session: URLSession(configuration: config))

        let noRelease = try await releases.check(installedVersion: "0.1.0")
        precondition(noRelease == .noRelease)

        ReleaseProtocol.fixture.withLock { $0 = (200, "v0.10.0") }
        let newer = try await releases.check(installedVersion: "0.9.9")
        guard case .available(let release) = newer else { fatalError("Expected a newer release") }
        precondition(release.url.absoluteString == "https://github.com/Valhalla-Development/ReelSignal/releases/tag/v0.10.0")

        let current = try await releases.check(installedVersion: "0.10.0")
        let ahead = try await releases.check(installedVersion: "0.10.1")
        precondition(current == .upToDate && ahead == .upToDate)

        ReleaseProtocol.fixture.withLock { $0 = (200, "v0.11.0-beta") }
        do {
            _ = try await releases.check(installedVersion: "0.10.0")
            fatalError("An invalid stable version was accepted")
        } catch let error as URLError {
            precondition(error.code == .cannotParseResponse)
        }

        ReleaseProtocol.fixture.withLock { $0 = (429, "") }
        do {
            _ = try await releases.check(installedVersion: "0.10.0")
            fatalError("A rate limit was interpreted as a release")
        } catch let error as URLError {
            precondition(error.code == .badServerResponse)
        }
        print("Update fixtures passed: no release, newer and older versions, invalid tags and rate limits")
    }
}
