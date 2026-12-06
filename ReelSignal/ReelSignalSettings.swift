import AuthenticationServices
import SwiftUI

struct ReelSignalSettings: View {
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
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Trakt").font(.headline)
                LabeledContent("Client ID") {
                    TextField("Trakt client ID", text: $traktClientID)
                        .disabled(presence.hasTraktSession || signingIn)
                }
                if presence.hasTraktSession {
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

            Divider()

            VStack(alignment: .leading, spacing: 6) {
                Text("Artwork and Ratings").font(.headline)
                LabeledContent("OMDb API key") {
                    SecureField("OMDb API key", text: $metadata.omdbKey)
                }
                LabeledContent("TMDB API key") {
                    SecureField("TMDB API key", text: $metadata.tmdbKey)
                }
                Button("Save Metadata Keys") { saveMetadata() }
                    .disabled(metadata.omdbKey == savedMetadata.omdbKey && metadata.tmdbKey == savedMetadata.tmdbKey)
                if let metadataError {
                    Text(metadataError).foregroundStyle(.red)
                } else if let artworkIssue = presence.artworkIssue {
                    Text(artworkIssue).foregroundStyle(.secondary)
                }
            }

            Divider()

            VStack(alignment: .leading, spacing: 6) {
                Text("Discord").font(.headline)
                LabeledContent("Movie application ID") {
                    TextField("Movie Discord application ID", text: $movieApplicationID)
                }
                LabeledContent("TV application ID") {
                    TextField("TV Discord application ID", text: $seriesApplicationID)
                }
            }

            Divider()

            HStack {
                Link("Trakt", destination: URL(string: "https://trakt.tv")!)
                    .help("ReelSignal uses Trakt but is not endorsed or certified by Trakt.")
                Link("OMDb", destination: URL(string: "https://www.omdbapi.com")!)
                Link("TMDB", destination: URL(string: "https://www.themoviedb.org")!)
                    .help("This product uses the TMDB API but is not endorsed or certified by TMDB.")
            }
            .font(.caption)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Credits")
        }
        .textFieldStyle(.roundedBorder)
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
