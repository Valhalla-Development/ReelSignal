import AppKit
import SwiftUI

@main
struct ReelSignalApp: App {
    @State private var presence: PresenceModel
    @State private var updates: AppUpdates

    init() {
        let model = PresenceModel()
        _presence = State(initialValue: model)
        model.restart()
        let updater = AppUpdates()
        _updates = State(initialValue: updater)
        updater.monitor()
    }

    var body: some Scene {
        MenuBarExtra {
            ReelSignalMenu(presence: presence, updates: updates)
                .task { await presence.monitorDiscord() }
        } label: {
            Label(updates.available == nil ? "ReelSignal" : "ReelSignal update available",
                  systemImage: updates.available == nil ? "play.tv" : "arrow.down.circle")
        }
        .menuBarExtraStyle(.window)
    }
}

struct ReelSignalMenu: View {
    let presence: PresenceModel
    let updates: AppUpdates
    @State private var openConnections = false
    @State private var showingSettings = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                if showingSettings {
                    Button { showingSettings = false } label: {
                        Image(systemName: "chevron.left")
                    }
                    .keyboardShortcut(.escape, modifiers: [])
                    .accessibilityLabel("Back")
                    Text("Settings").font(.headline)
                } else {
                    Image(systemName: "play.tv.fill")
                        .symbolRenderingMode(.hierarchical)
                        .foregroundStyle(.secondary)
                    Text("ReelSignal").font(.headline)
                    Spacer()
                    Button { openConnections = false; showingSettings = true } label: {
                        Image(systemName: "gearshape").frame(width: 24, height: 24)
                    }
                    .keyboardShortcut(",")
                    .accessibilityLabel("Settings")
                    .help("Settings")
                }
            }
            .buttonStyle(.borderless)
            .padding(.horizontal, 16)
            .frame(height: 44)

            if showingSettings {
                Divider()
                ReelSignalSettings(presence: presence, updates: updates, showingConnections: openConnections)
            } else {
                if let release = updates.available {
                    Link(destination: release.url) {
                        Label("Update available: \(release.tag)", systemImage: "arrow.down.circle")
                    }
                    .font(.subheadline.weight(.medium))
                    .padding(.horizontal, 16)
                    .padding(.bottom, 10)
                    .help("Open the release on GitHub")
                }
                PlaybackCard(playback: presence.nowPlaying, metadata: presence.metadata,
                             status: presence.playbackStatus, message: presence.status)
                    .padding(.horizontal, 12)

                if presence.playbackStatus == .signedOut {
                    Button { showingSettings = true; openConnections = true } label: {
                        Label("Connect a service…", systemImage: "link.badge.plus")
                    }
                        .padding(.horizontal, 16)
                        .frame(height: 45)
                } else {
                    Color.clear.frame(height: 10)
                }
            }

            Divider()
            HStack(spacing: 12) {
                if showingSettings {
                    Text(Self.versionLabel)
                        .font(.caption)
                        .monospacedDigit()
                } else {
                    ServiceIndicator(name: "Trakt", status: presence.traktStatus)
                    if presence.hasPlexSession {
                        ServiceIndicator(name: "Plex", status: presence.plexStatus)
                    }
                    if presence.hasJellyfinSession {
                        ServiceIndicator(name: "Jellyfin", status: presence.jellyfinStatus)
                    }
                    ServiceIndicator(name: "Discord", status: presence.discordStatus)
                }
                Spacer()
                Button { presence.quit { NSApplication.shared.terminate(nil) } } label: {
                    Image(systemName: "power").frame(width: 22, height: 22)
                }
                .buttonStyle(.borderless)
                .keyboardShortcut("q")
                .help("Quit ReelSignal")
                .accessibilityLabel("Quit ReelSignal")
            }
            .padding(.horizontal, 16)
            .frame(height: 33)
            .foregroundStyle(.secondary)
        }
        .frame(width: 360)
        .background(MenuDismissalObserver { showingSettings = false })
    }

    private static var versionLabel: String {
        let bundle = Bundle.main
        let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        let build = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        return "Version \(version) (\(build))"
    }
}

private struct MenuDismissalObserver: NSViewRepresentable {
    let onDismiss: () -> Void

    func makeNSView(context: Context) -> WindowObserver {
        WindowObserver()
    }

    func updateNSView(_ view: WindowObserver, context: Context) {
        view.onDismiss = onDismiss
    }

    final class WindowObserver: NSView {
        var onDismiss: (() -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self)
            let workspace = NSWorkspace.shared.notificationCenter
            workspace.removeObserver(self)
            guard let window else { return }

            // MenuBarExtra keeps its content mounted when it hides the panel.
            center.addObserver(self, selector: #selector(didResignKey),
                               name: NSWindow.didResignKeyNotification, object: window)
            workspace.addObserver(self, selector: #selector(didActivateApplication(_:)),
                                  name: NSWorkspace.didActivateApplicationNotification, object: nil)
        }

        @objc private func didActivateApplication(_ notification: Notification) {
            guard let app = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                  app != NSRunningApplication.current,
                  let window, window.isVisible else { return }
            onDismiss?()
            window.close()
        }

        @objc private func didResignKey() {
            onDismiss?()
        }
    }
}

private struct ServiceIndicator: View {
    let name: String
    let status: ServiceStatus

    var body: some View {
        HStack(spacing: 4) {
            switch status {
            case .connected: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            case .offline: Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.orange)
            case .signedOut: Image(systemName: "minus.circle")
            case .checking: Image(systemName: "ellipsis.circle")
            }
            Text(name)
        }
        .font(.caption)
        .help("\(name) · \(status.rawValue)")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(name), \(status.rawValue)")
    }
}

private struct PlaybackCard: View {
    let playback: Playback?
    let metadata: MediaMetadata?
    let status: ServiceStatus
    let message: String

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            if let playback {
                Link(destination: playback.link) {
                    HStack(alignment: .center, spacing: 13) {
                        poster
                        VStack(alignment: .leading, spacing: 5) {
                            Text("Now watching").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                            Text(playback.title)
                                .font(.title3.weight(.semibold))
                                .lineLimit(3)
                            Text(subtitle(playback))
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "arrow.up.right")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Open \(playback.linkService)")
                .accessibilityLabel("Open \(playback.title) on \(playback.linkService)")
                HStack(spacing: 10) {
                    ProgressView(timerInterval: playback.startedAt...playback.endsAt, countsDown: false) {
                        EmptyView()
                    } currentValueLabel: {
                        EmptyView()
                    }
                    .progressViewStyle(.linear)
                    .tint(.accentColor)
                    .accessibilityLabel("Playback progress")
                    HStack(spacing: 1) {
                        Text("−").accessibilityHidden(true)
                        Text(timerInterval: playback.startedAt...playback.endsAt, countsDown: true)
                    }
                    .monospacedDigit()
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .fixedSize()
                    .accessibilityElement(children: .combine)
                    .accessibilityHint("Time remaining")
                }
            } else {
                HStack(spacing: 13) {
                    Image(systemName: emptySymbol)
                        .font(.title2)
                        .symbolRenderingMode(.hierarchical)
                        .frame(width: 44, height: 48)
                        .foregroundStyle(.secondary)
                    Text(emptyTitle)
                        .font(.headline)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(minHeight: 44)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
        .overlay {
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(.separator.opacity(0.55), lineWidth: 0.5)
                .allowsHitTesting(false)
        }
    }

    private var emptySymbol: String {
        switch status {
        case .connected: "play.tv"
        case .checking: "clock"
        case .signedOut: "link"
        case .offline: "wifi.exclamationmark"
        }
    }

    private var emptyTitle: String {
        switch status {
        case .connected: "Nothing playing"
        case .checking: "Checking playback…"
        case .signedOut: "No playback service connected"
        case .offline: message
        }
    }

    private var poster: some View {
        let url = metadata?.assets?.large_image.flatMap(URL.init(string:))
        return AsyncImage(url: url?.scheme == "https" ? url : nil) { phase in
            if let image = phase.image {
                image.resizable().scaledToFill()
            } else {
                ZStack {
                    Color.secondary.opacity(0.12)
                    Image(systemName: "film").foregroundStyle(.secondary)
                }
            }
        }
        .frame(width: 64, height: 96)
        .clipShape(RoundedRectangle(cornerRadius: 5))
        .accessibilityHidden(true)
    }

    private func subtitle(_ item: Playback) -> String {
        switch item.content {
        case .movie:
            var parts = [item.year.map(String.init) ?? "Movie"]
            if let rating = metadata?.imdbRating {
                parts.append("★ " + rating.formatted(.number.precision(.fractionLength(1))))
            }
            return parts.joined(separator: "   ·   ")
        case let .episode(season, number, title):
            return ["S\(season) E\(number)", title].compactMap { $0 }.joined(separator: " · ")
        }
    }
}
