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
            Section("Discord") {
                TextField("Movie application ID", text: $movieApplicationID)
                TextField("TV application ID", text: $seriesApplicationID)
            }
        }
        .formStyle(.grouped)
        .frame(width: 490)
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

    private func disconnect() {
        do {
            try presence.disconnect(clientID: clientID)
            errorMessage = nil
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
