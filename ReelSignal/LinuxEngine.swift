import Dispatch
import Foundation
import Glibc

private struct Command: Decodable {
    let action: String
    var values: [String: String] = [:]
}

private enum EngineError: LocalizedError {
    case invalidCommand, missingSignIn

    var errorDescription: String? {
        switch self {
        case .invalidCommand: "ReelSignal received an invalid command."
        case .missingSignIn: "Start a new Trakt sign-in from ReelSignal."
        }
    }
}

@main
@MainActor
struct LinuxEngine {
    static func main() async {
        let presence = PresenceModel()
        presence.restart()
        let monitor = Task { await presence.monitorDiscord() }
        let ticker = Task {
            while !Task.isCancelled {
                report(presence)
                try? await Task.sleep(for: .seconds(1))
            }
        }
        let input = AsyncStream<String> { continuation in
            DispatchQueue.global().async {
                while let line = readLine() { continuation.yield(line) }
                continuation.finish()
            }
        }
        var signIn: (flow: TraktClient.SignIn, clientID: String)?
        for await line in input {
            do {
                let command = try JSONDecoder().decode(Command.self, from: Data(line.utf8))
                let values = command.values
                switch command.action {
                case "trakt":
                    let flow = TraktClient.SignIn()
                    let clientID = TraktClient.resolvedClientID(values["clientID"])
                    signIn = (flow, clientID)
                    send(["url": flow.url(clientID: clientID).absoluteString])
                case "callback":
                    guard let current = signIn, let value = values["url"], let url = URL(string: value) else {
                        throw EngineError.missingSignIn
                    }
                    let code = try current.flow.code(from: url)
                    signIn = nil
                    try await presence.connect(clientID: current.clientID, code: code, verifier: current.flow.verifier)
                case "disconnectTrakt": try presence.disconnect()
                case "plex":
                    let credentials = try PlexClient.Credentials(server: values["server"] ?? "",
                                                                token: values["token"] ?? "",
                                                                username: values["username"] ?? "")
                    try await presence.connectPlex(credentials)
                case "disconnectPlex": try presence.disconnectPlex()
                case "jellyfin": presence.connectJellyfin(server: values["server"] ?? "")
                case "cancelJellyfin": presence.cancelJellyfinSignIn()
                case "disconnectJellyfin": presence.disconnectJellyfin()
                case "pause": presence.pause()
                case "resume": presence.resume()
                case "source": presence.selectSource(values["source"].flatMap(PlaybackSource.init(rawValue:)))
                case "metadata":
                    let credentials = MediaMetadataClient.Credentials(
                        omdbKey: values["omdb"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
                        tmdbKey: values["tmdb"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    )
                    if credentials.omdbKey.isEmpty && credentials.tmdbKey.isEmpty {
                        try CredentialStore.standard.delete(account: MediaMetadataClient.Credentials.account)
                    } else {
                        try CredentialStore.standard.save(credentials, account: MediaMetadataClient.Credentials.account)
                    }
                    presence.restart()
                case "quit":
                    monitor.cancel()
                    ticker.cancel()
                    await shutdown(presence)
                    return
                default: throw EngineError.invalidCommand
                }
                report(presence)
            } catch {
                send(["error": error.localizedDescription])
            }
        }
        monitor.cancel()
        ticker.cancel()
        await shutdown(presence)
    }

    private static func shutdown(_ presence: PresenceModel) async {
        await withCheckedContinuation { continuation in
            presence.quit { continuation.resume() }
        }
    }

    private static func report(_ presence: PresenceModel) {
        var state: [String: Any] = [
            "status": presence.status, "discord": presence.discordStatus.rawValue,
            "trakt": presence.traktStatus.rawValue, "plex": presence.plexStatus.rawValue,
            "jellyfin": presence.jellyfinStatus.rawValue, "paused": presence.isPaused,
            "sources": presence.connectedSources.map(\.rawValue), "source": presence.selectedSource?.rawValue ?? "",
            "jellyfinPending": presence.connectingJellyfin
        ]
        if let error = presence.jellyfinError { state["jellyfinError"] = error }
        if let code = presence.jellyfinCode { state["code"] = code }
        if let item = presence.nowPlaying {
            state["title"] = item.title
            state["link"] = item.link.absoluteString
            state["remaining"] = max(0, Int(item.endsAt.timeIntervalSinceNow))
            switch item.content {
            case .movie:
                state["detail"] = item.year.map(String.init) ?? "Movie"
            case let .episode(season, episode, title):
                state["detail"] = ["S\(season) E\(episode)", title].compactMap { $0 }.joined(separator: " · ")
            }
        }
        send(["state": state])
    }

    private static func send(_ event: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: event) else { return }
        FileHandle.standardOutput.write(data + Data([10]))
    }
}
