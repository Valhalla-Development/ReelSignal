import AuthenticationServices
import ServiceManagement
import SwiftUI

struct ReelSignalSettings: View {
    let presence: PresenceModel

    @Environment(\.webAuthenticationSession) private var webAuthentication
    @AppStorage("MovieDiscordApplicationID") private var movieApplicationID = DiscordApplication.movieID
    @AppStorage("SeriesDiscordApplicationID") private var seriesApplicationID = DiscordApplication.seriesID
    @State private var traktClientOverride = ""
    @State private var showingTrakt = false
    @State private var editingTrakt = false
    @State private var signingIn = false
    @State private var errorMessage: String?
    @State private var metadata = MediaMetadataClient.Credentials()
    @State private var savedMetadata = MediaMetadataClient.Credentials()
    @State private var metadataError: String?
    @State private var editingDiscord = false
    @State private var loginStatus = SMAppService.Status.notRegistered
    @State private var loginError: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            connections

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
                Toggle("Launch at Login", isOn: Binding(
                    get: { loginStatus == .enabled },
                    set: { setLaunchAtLogin($0) }
                ))
                .toggleStyle(.switch)
                .controlSize(.small)
                if loginStatus == .requiresApproval {
                    Button("Allow in Login Items…") { SMAppService.openSystemSettingsLoginItems() }
                } else if let loginError {
                    Text(loginError).foregroundStyle(.red)
                }
            }

            Divider()

            DisclosureGroup("Discord application IDs", isExpanded: $editingDiscord) {
                VStack(spacing: 6) {
                    LabeledContent("Movies") {
                        TextField("Movie application ID", text: $movieApplicationID)
                    }
                    LabeledContent("TV shows") {
                        TextField("TV application ID", text: $seriesApplicationID)
                    }
                }
                .padding(.top, 6)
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
        .onAppear {
            showingTrakt = presence.traktStatus == .signedOut
            let savedOverride = UserDefaults.standard.string(forKey: TraktClient.clientIDPreference)
            traktClientOverride = savedOverride == TraktClient.defaultClientID ? "" : savedOverride ?? ""
            loadMetadata()
            loginStatus = SMAppService.mainApp.status
        }
    }

    private var connections: some View {
        VStack(alignment: .leading, spacing: 7) {
            Text("Connections").font(.headline)
            DisclosureGroup(isExpanded: $showingTrakt) {
                VStack(alignment: .leading, spacing: 8) {
                    Divider()
                    if presence.hasTraktSession {
                        Button("Disconnect Trakt", role: .destructive) { disconnect() }
                    } else {
                        Button(signingIn ? "Connecting…" : "Connect Trakt") { signIn() }
                            .disabled(signingIn)
                        DisclosureGroup("Advanced", isExpanded: $editingTrakt) {
                            LabeledContent("Client ID") {
                                TextField("Use ReelSignal’s default", text: $traktClientOverride)
                            }
                            LabeledContent("Redirect URI") {
                                Text(TraktClient.SignIn.redirect).textSelection(.enabled)
                            }
                        }
                        .disabled(signingIn)
                    }
                    if let errorMessage {
                        Text(errorMessage).foregroundStyle(.red)
                    }
                }
                .padding(.top, 8)
            } label: {
                HStack(spacing: 9) {
                    Image(systemName: "play.rectangle.fill")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.white)
                        .frame(width: 26, height: 26)
                        .background(.red.gradient, in: RoundedRectangle(cornerRadius: 7))
                        .accessibilityHidden(true)
                    Text("Trakt").fontWeight(.medium)
                    Spacer(minLength: 8)
                    Text(presence.traktStatus.rawValue)
                        .font(.caption)
                        .foregroundStyle(presence.traktStatus == .connected ? Color.green : Color.secondary)
                }
            }
            .padding(10)
            .background(.quaternary.opacity(0.55), in: RoundedRectangle(cornerRadius: 9))
        }
    }

    private func setLaunchAtLogin(_ enabled: Bool) {
        let service = SMAppService.mainApp
        loginError = nil
        if enabled && service.status == .requiresApproval {
            SMAppService.openSystemSettingsLoginItems()
        } else {
            do {
                if enabled { try service.register() } else { try service.unregister() }
            } catch {
                loginError = error.localizedDescription
            }
        }
        loginStatus = service.status
    }

    private func signIn() {
        let clientID = TraktClient.resolvedClientID(traktClientOverride)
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
            try presence.disconnect()
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
