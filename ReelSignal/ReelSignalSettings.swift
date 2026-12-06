import AppKit
import AuthenticationServices
import SwiftUI

@MainActor
final class ReelSignalSettingsWindow {
    private var window: NSWindow?

    func show(presence: PresenceModel) {
        let settingsWindow: NSWindow
        if let window {
            settingsWindow = window
        } else {
            let controller = NSHostingController(rootView: ReelSignalSettings(presence: presence))
            settingsWindow = NSWindow(contentViewController: controller)
            settingsWindow.title = "ReelSignal Settings"
            settingsWindow.styleMask = [.titled, .closable]
            settingsWindow.isReleasedWhenClosed = false
            settingsWindow.center()
            window = settingsWindow
        }

        // A menu bar app needs to activate before bringing its window in front.
        NSApplication.shared.activate()
        settingsWindow.makeKeyAndOrderFront(nil)
    }
}

private struct ReelSignalSettings: View {
    let presence: PresenceModel

    @Environment(\.webAuthenticationSession) private var webAuthentication
    @AppStorage("TraktClientID") private var traktClientID = ""
    @AppStorage("MovieDiscordApplicationID") private var movieApplicationID = DiscordApplication.movieID
    @AppStorage("SeriesDiscordApplicationID") private var seriesApplicationID = DiscordApplication.seriesID
    @State private var signingIn = false
    @State private var errorMessage: String?
    @State private var metadata = MediaMetadataClient.Credentials()
    @State private var savedMetadata = MediaMetadataClient.Credentials()
    @State private var metadataError: String?

    var body: some View {
        Form {
            Section("Trakt") {
                TextField("Client ID", text: $traktClientID)
                    .disabled(presence.isConnected || signingIn)
                if presence.isConnected {
                    Button("Disconnect Trakt") { disconnect() }
                } else {
                    LabeledContent("Development redirect URI") {
                        Text(TraktClient.SignIn.redirect).textSelection(.enabled)
                    }
                    Button(signingIn ? "Connecting…" : "Connect Trakt") { signIn() }
                        .disabled(signingIn || clientID.isEmpty)
                }
                if let errorMessage {
                    Text(errorMessage).foregroundStyle(.red)
                }
            }
            Section("Artwork and Ratings") {
                SecureField("OMDb API key", text: $metadata.omdbKey)
                SecureField("TMDB API key or Read Access Token", text: $metadata.tmdbKey)
                Text("OMDb supplies IMDb ratings. TMDB supplies movie posters, season posters, and episode images.")
                    .foregroundStyle(.secondary)
                Button("Save Metadata Keys") { saveMetadata() }
                    .disabled(metadata.omdbKey == savedMetadata.omdbKey && metadata.tmdbKey == savedMetadata.tmdbKey)
                if let metadataError {
                    Text(metadataError).foregroundStyle(.red)
                } else if let artworkIssue = presence.artworkIssue {
                    Text(artworkIssue).foregroundStyle(.secondary)
                }
            }
            Section("Discord") {
                TextField("Movie application ID", text: $movieApplicationID)
                TextField("TV application ID", text: $seriesApplicationID)
            }
            Section("Credits") {
                Text("ReelSignal uses Trakt but is not endorsed or certified by Trakt.")
                Link(destination: URL(string: "https://www.themoviedb.org")!) {
                    Image("TMDBLogo")
                        .resizable()
                        .scaledToFit()
                        .frame(width: 88)
                        .accessibilityLabel("The Movie Database")
                }
                Text("This product uses the TMDB API but is not endorsed or certified by TMDB.")
            }
        }
        .formStyle(.grouped)
        .frame(width: 530, height: 600)
        .onAppear { loadMetadata() }
    }

    private var clientID: String { traktClientID.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func signIn() {
        let clientID = clientID
        let flow = TraktClient.SignIn()
        signingIn = true
        errorMessage = nil
        Task {
            defer { signingIn = false }
            do {
                let callback = try await webAuthentication.authenticate(
                    using: flow.url(clientID: clientID), callbackURLScheme: TraktClient.SignIn.scheme
                )
                try await presence.connect(clientID: clientID, code: flow.code(from: callback), verifier: flow.verifier)
            } catch let error as ASWebAuthenticationSessionError where error.code == .canceledLogin {
                return
            } catch {
                errorMessage = error.localizedDescription
            }
        }
    }

    private func loadMetadata() {
        do {
            let credentials = try Keychain.load(MediaMetadataClient.Credentials.self,
                                                account: MediaMetadataClient.Credentials.account) ?? .init()
            metadata = credentials
            savedMetadata = credentials
            metadataError = nil
        } catch {
            metadataError = error.localizedDescription
        }
    }

    private func saveMetadata() {
        let credentials = MediaMetadataClient.Credentials(
            omdbKey: metadata.omdbKey.trimmingCharacters(in: .whitespacesAndNewlines),
            tmdbKey: metadata.tmdbKey.trimmingCharacters(in: .whitespacesAndNewlines)
        )
        do {
            if credentials.omdbKey.isEmpty && credentials.tmdbKey.isEmpty {
                try Keychain.delete(account: MediaMetadataClient.Credentials.account)
            } else {
                try Keychain.save(credentials, account: MediaMetadataClient.Credentials.account)
            }
            metadata = credentials
            savedMetadata = credentials
            metadataError = nil
            presence.restart()
        } catch {
            metadataError = error.localizedDescription
        }
    }

    private func disconnect() {
        do {
            try presence.disconnect(clientID: clientID)
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
