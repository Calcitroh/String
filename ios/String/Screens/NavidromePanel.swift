import SwiftUI

/// Settings' Navidrome panel: the login the songs come from. Check asks Navidrome; once it says yes, the login is kept
/// in the Keychain.
struct NavidromePanel: View {
    var store = KeychainNavidromeLoginStore()
    /// Called once a login Navidrome took is kept, so the songs can start coming over.
    var saved: () -> Void = {}
    @State private var address = ""
    @State private var user = ""
    @State private var password = ""
    @State private var checking = false
    @State private var result: String?

    var body: some View {
        HairlinePanel {
            VStack(alignment: .leading, spacing: 12) {
                PanelTitle(title: "Navidrome", note: "Where songs come from")
                Field(label: "Address", prompt: "http://your-pc:4533", text: $address, keyboard: .URL)
                Field(label: "User", prompt: "Your Navidrome user", text: $user)
                Field(label: "Password", prompt: "Your Navidrome password", text: $password, secret: true)
                HStack(spacing: 14) {
                    OutlineButton(title: "Check") {
                        Task { await check() }
                    }
                    .disabled(checking || address.isEmpty || user.isEmpty || password.isEmpty)
                    if checking {
                        ProgressView()
                            .tint(Palette.muted.color)
                    }
                }
                if let result {
                    Text(result)
                        .font(Typeface.ui(14))
                        .foregroundStyle(Palette.secondary.color)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .onAppear {
            if let saved = store.load() {
                (address, user, password) = (saved.address, saved.user, saved.password)
            }
        }
    }

    private func check() async {
        let login = NavidromeLogin(address: address, user: user, password: password)
        checking = true
        defer { checking = false }
        do {
            try await NavidromeClient(login: login, session: HubClient.session()).ping()
            try? store.save(login)
            result = "Navidrome said yes. Songs will come from here."
            saved()
        } catch {
            result = error.words
        }
    }
}
