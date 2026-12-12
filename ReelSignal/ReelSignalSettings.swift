import AppKit
import AuthenticationServices
import ServiceManagement
import SwiftUI

struct ReelSignalSettings: View {
    let presence: PresenceModel
    let updates: AppUpdates

    @Environment(\.webAuthenticationSession) private var webAuthentication
    @AppStorage("MovieDiscordApplicationID") private var movieApplicationID = DiscordApplication.movieID
    @AppStorage("SeriesDiscordApplicationID") private var seriesApplicationID = DiscordApplication.seriesID
    @State private var traktClientOverride = ""
    @State var showingConnections = false
    @State private var contentHeight: CGFloat = 410
    @State private var showingMetadata = false
    @State private var editingJellyfin = false
    @State private var jellyfinServer = ""
    @State private var jellyfinUsesPassword = false
    @State private var jellyfinUsername = ""
    @State private var jellyfinPassword = ""
    @State private var editingPlex = false
    @State private var connectingPlex = false
    @State private var plexServer = ""
    @State private var plexUsername = ""
    @State private var plexToken = ""
    @State private var plexError: String?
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
        // Keep one scroll view mounted as disclosure rows change the content height.
        ScrollView {
            settingsContent
                .onGeometryChange(for: CGFloat.self) { proxy in
                    proxy.size.height
                } action: { height in
                    contentHeight = height
                }
        }
        .defaultScrollAnchor(.top)
        .frame(height: min(contentHeight, 410))
    }

    private var settingsContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            connections

            if presence.connectedSources.count > 1 {
                Picker("Presence Source", selection: Binding(
                    get: { presence.selectedSource },
                    set: { presence.selectSource($0) }
                )) {
                    Text("Automatic").tag(nil as PlaybackSource?)
                    ForEach(presence.connectedSources, id: \.self) { source in
                        Text(source.rawValue).tag(Optional(source))
                    }
                }
                .pickerStyle(.menu)
                .help("Automatic shares the first active source. Select a service to share only its playback.")
            }

            Divider()

            DisclosureGroup(isExpanded: $showingMetadata) {
                LabeledContent("OMDb API key") {
                    SecureField("OMDb API key", text: $metadata.omdbKey)
                }
                LabeledContent("TMDB API key") {
                    SecureField(MediaMetadataClient.bundledTMDBKey.isEmpty ? "TMDB API key" : "Using ReelSignal’s default",
                                text: $metadata.tmdbKey)
                }
                Button("Save Metadata Keys") { saveMetadata() }
                    .disabled(metadata.omdbKey == savedMetadata.omdbKey && metadata.tmdbKey == savedMetadata.tmdbKey)
                if let metadataError {
                    Text(metadataError).foregroundStyle(.red)
                } else if let artworkIssue = presence.artworkIssue {
                    Text(artworkIssue).foregroundStyle(.secondary)
                }
            } label: {
                Label("Artwork and Ratings", systemImage: "photo.on.rectangle")
            }

            Divider()

            DisclosureGroup(isExpanded: $editingDiscord) {
                VStack(spacing: 6) {
                    LabeledContent("Movies") {
                        TextField("Movie application ID", text: $movieApplicationID)
                    }
                    LabeledContent("TV shows") {
                        TextField("TV application ID", text: $seriesApplicationID)
                    }
                }
                .padding(.top, 6)
            } label: {
                Label("Discord Application IDs", systemImage: "slider.horizontal.3")
            }

            Divider()

            Toggle("Share on Discord", isOn: Binding(
                get: { !presence.isPaused },
                set: { share in
                    if share { presence.resume() } else { presence.pause() }
                }
            ))
            .toggleStyle(.switch)
            .controlSize(.small)
            .disabled(!presence.hasPlaybackSource)

            Divider()

            HStack(spacing: 8) {
                Button(updates.isChecking ? "Checking…" : "Check for Updates") {
                    Task { await updates.check() }
                }
                .disabled(updates.isChecking)
                Spacer(minLength: 0)
                if let release = updates.available {
                    if updates.canInstallUpdates {
                        Button("Update available") { updates.installUpdate() }
                            .help("Install \(release.tag)")
                    } else {
                        Link("Update available", destination: release.url)
                            .help("Download \(release.tag)")
                    }
                } else if let message = updates.statusMessage {
                    Text(message).foregroundStyle(.secondary)
                }
            }
            .font(.caption)

            Divider()

            Button {
                DiagnosticLogWindow.show()
            } label: {
                Label("View Log", systemImage: "doc.text")
            }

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
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .textFieldStyle(.roundedBorder)
        .onAppear {
            let savedOverride = UserDefaults.standard.string(forKey: TraktClient.clientIDPreference)
            traktClientOverride = savedOverride == TraktClient.defaultClientID ? "" : savedOverride ?? ""
            loadMetadata()
            loginStatus = SMAppService.mainApp.status
        }
    }

    private var connections: some View {
        DisclosureGroup(isExpanded: $showingConnections) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    Image("TraktMark")
                        .resizable().scaledToFit()
                        .frame(width: 26, height: 26)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Trakt").fontWeight(.semibold)
                        Text(presence.traktStatus.rawValue)
                            .font(.caption)
                            .foregroundStyle(presence.traktStatus == .connected ? Color.green : Color.secondary)
                    }
                    Spacer()
                    if presence.hasTraktSession {
                        Button("Disconnect", role: .destructive) { disconnect() }
                    } else {
                        Button(signingIn ? "Connecting…" : "Connect") { signIn() }
                            .disabled(signingIn)
                    }
                }
                .controlSize(.small)
                .padding(9)
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))

                if !presence.hasTraktSession {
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
                plexConnection
                jellyfinConnection
            }
            .padding(.top, 6)
        } label: {
            Label("Connections", systemImage: "link")
        }
    }

    private var plexConnection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Image("PlexMark").resizable().scaledToFit()
                    .frame(width: 26, height: 26)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Plex").fontWeight(.semibold)
                    Text(presence.plexStatus.rawValue)
                        .font(.caption)
                        .foregroundStyle(presence.plexStatus == .connected ? Color.green : Color.secondary)
                }
                Spacer()
                if presence.hasPlexSession {
                    Button("Disconnect", role: .destructive) {
                        do {
                            try presence.disconnectPlex()
                            plexError = nil
                        } catch {
                            plexError = error.localizedDescription
                        }
                    }
                } else {
                    Button(editingPlex ? "Cancel" : "Connect") {
                        editingPlex.toggle()
                        plexError = nil
                        if !editingPlex { plexToken = "" }
                    }
                    .disabled(connectingPlex)
                }
            }
            .controlSize(.small)
            .padding(9)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))

            if editingPlex {
                Group {
                    LabeledContent("Server URL") {
                        TextField("http://plex.local:32400", text: $plexServer)
                    }
                    LabeledContent("Plex username") {
                        TextField("Username", text: $plexUsername)
                    }
                    LabeledContent("Plex token") {
                        SecureField("X-Plex-Token", text: $plexToken)
                    }
                    Button(connectingPlex ? "Connecting…" : "Save Plex Connection") { connectPlex() }
                }
                .disabled(connectingPlex)
            }
            if let plexError {
                Text(plexError).font(.caption).foregroundStyle(.red)
            }
        }
    }

    private func connectPlex() {
        do {
            let credentials = try PlexClient.Credentials(server: plexServer, token: plexToken, username: plexUsername)
            connectingPlex = true
            plexError = nil
            Task {
                defer { connectingPlex = false }
                do {
                    try await presence.connectPlex(credentials)
                    plexToken = ""
                    editingPlex = false
                } catch {
                    plexError = error.localizedDescription
                }
            }
        } catch {
            plexError = error.localizedDescription
        }
    }

    private var jellyfinConnection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Image("JellyfinMark").resizable().scaledToFit()
                    .frame(width: 26, height: 26)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Jellyfin").fontWeight(.semibold)
                    Text(presence.jellyfinStatus.rawValue)
                        .font(.caption)
                        .foregroundStyle(presence.jellyfinStatus == .connected ? Color.green : Color.secondary)
                }
                Spacer()
                if presence.hasJellyfinSession {
                    Button("Disconnect", role: .destructive) { presence.disconnectJellyfin() }
                } else if editingJellyfin || presence.connectingJellyfin {
                    Button("Cancel") {
                        presence.cancelJellyfinSignIn()
                        editingJellyfin = false
                        jellyfinPassword = ""
                    }
                } else {
                    Button("Connect") { editingJellyfin = true }
                }
            }
            .controlSize(.small)
            .padding(9)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))

            if let code = presence.jellyfinCode {
                VStack(alignment: .leading, spacing: 4) {
                    Text(code).font(.title2.monospaced()).textSelection(.enabled)
                    Text("Enter this code in Quick Connect in a signed-in Jellyfin app.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } else if presence.connectingJellyfin {
                Text("Connecting…").font(.caption)
            } else if editingJellyfin && !presence.hasJellyfinSession {
                LabeledContent("Server") {
                    TextField("jellyfin.example.com", text: $jellyfinServer)
                }
                Picker("Sign-in method", selection: $jellyfinUsesPassword) {
                    Text("Quick Connect").tag(false)
                    Text("Username and password").tag(true)
                }
                if jellyfinUsesPassword {
                    TextField("Username", text: $jellyfinUsername)
                    SecureField("Password", text: $jellyfinPassword)
                }
                Button(jellyfinUsesPassword ? "Sign In" : "Get Quick Connect Code") {
                    let username = jellyfinUsername.trimmingCharacters(in: .whitespacesAndNewlines)
                    presence.connectJellyfin(server: jellyfinServer, username: jellyfinUsesPassword ? username : nil,
                                             password: jellyfinUsesPassword ? jellyfinPassword : "")
                    jellyfinPassword = ""
                }
                .disabled(jellyfinServer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ||
                          (jellyfinUsesPassword && jellyfinUsername.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))
            }
            if let error = presence.jellyfinError {
                Text(error).font(.caption).foregroundStyle(.red)
            }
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
            let credentials = try CredentialStore.standard.load(MediaMetadataClient.Credentials.self,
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
                try CredentialStore.standard.delete(account: MediaMetadataClient.Credentials.account)
            } else {
                try CredentialStore.standard.save(credentials, account: MediaMetadataClient.Credentials.account)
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

@MainActor
private enum DiagnosticLogWindow {
    private static var window: NSWindow?

    static func show() {
        if window == nil {
            let controller = NSHostingController(rootView: DiagnosticLogView())
            let newWindow = NSWindow(contentViewController: controller)
            newWindow.title = "ReelSignal Log"
            newWindow.setContentSize(NSSize(width: 680, height: 400))
            newWindow.isReleasedWhenClosed = false
            newWindow.center()
            window = newWindow
        }
        NSApp.activate()
        window?.makeKeyAndOrderFront(nil)
    }
}

private struct DiagnosticLogView: View {
    @State private var previous = false
    @State private var contents = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Picker("Log", selection: $previous) {
                    Text("Current").tag(false)
                    Text("Previous").tag(true)
                }
                .pickerStyle(.segmented)
                .frame(width: 220)
                Spacer()
                Button("Refresh", action: reload)
                Button("Copy") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(contents, forType: .string)
                }
                .disabled(contents.isEmpty)
            }
            ScrollView([.vertical, .horizontal]) {
                Text(contents.isEmpty ? "No entries in this log." : contents)
                    .font(.system(.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
            }
            .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
        }
        .padding()
        .frame(minWidth: 480, minHeight: 260)
        .onAppear(perform: reload)
        .onChange(of: previous) { reload() }
    }

    private func reload() {
        let url = previous ? DiagnosticLog.previous : DiagnosticLog.current
        contents = (try? String(contentsOf: url, encoding: .utf8)) ?? ""
    }
}
