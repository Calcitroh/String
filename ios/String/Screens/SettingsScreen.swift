import SwiftUI

/// Settings: pairing with String on the PC, the Navidrome login the songs come from, what's stored on the phone, and
/// this build with the logo's credit.
struct SettingsScreen: View {
    /// String on the PC; nil for the mockups.
    var hub: LibraryStore?
    var storage = Storage(onPhone: 0, total: 0, bytes: 0)
    var back: () -> Void = {}
    var pair: () -> Void = {}
    var navidromeSaved: () -> Void = {}
    @State private var unpairAsked = false
    @State private var loginAttempt = 0
    @State private var loginSaveFailed = false

    /// The version and build, and for a TestFlight build the day it was made and the day it stops opening.
    private var version: String {
        let info = Bundle.main.infoDictionary ?? [:]
        return BuildLife.versionLine(
            version: info["CFBundleShortVersionString"] as? String ?? "?",
            build: info["CFBundleVersion"] as? String ?? "?", life: BuildLife.current)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                BackButton(action: back)
                HeadingText("Settings", size: 22)
                    .padding(.bottom, 4)
                HairlinePanel {
                    VStack(alignment: .leading, spacing: 12) {
                        PanelTitle(title: "String on your PC", note: "Your library")
                        if let hub, let pairing = hub.pairing {
                            Fact(name: "Paired with", value: hub.pcName ?? pairing.shownAddress)
                            Fact(
                                name: "Last synced",
                                value: hub.syncedAt.map { LibraryStore.when($0, now: Date()) } ?? "Not yet")
                            if hub.changes.unsaved, let message = hub.changesLine { Words(message) }
                            if let line = hub.awayLine {
                                Words(line)
                            }
                            HStack(spacing: 10) {
                                OutlineButton(title: "Sync now") {
                                    Task { await hub.sync() }
                                }
                                OutlineButton(title: "Unpair") {
                                    unpairAsked = true
                                }
                            }
                        } else {
                            Words(
                                hub?.status == .forgotten
                                    ? "String on your PC forgot this phone. Pair again to keep your library in step."
                                    : "Not paired yet. In String on your PC, open Settings → Phone and press Pair a phone.")
                            OutlineButton(title: "Pair", action: pair)
                        }
                    }
                }
                NavidromePanel()
                    .id(loginAttempt)
                    .onReceive(NotificationCenter.default.publisher(for: KeychainNavidromeLoginStore.didSave)) { _ in
                        loginSaveFailed = false
                        navidromeSaved()
                    }
                    .onReceive(NotificationCenter.default.publisher(for: KeychainNavidromeLoginStore.saveFailed)) { _ in
                        loginAttempt += 1
                        loginSaveFailed = true
                    }
                if loginSaveFailed {
                    Words("This phone couldn't save the Navidrome login in Keychain. Try again after unlocking it.")
                }
                HairlinePanel {
                    VStack(alignment: .leading, spacing: 12) {
                        PanelTitle(title: "Storage", note: "On this phone")
                        Fact(name: "Songs on this phone", value: "\(storage.onPhone) of \(storage.total)")
                        Fact(name: "Space used", value: storage.space)
                        GeometryReader { geo in
                            ZStack(alignment: .leading) {
                                Rectangle().fill(Palette.hair2.color)
                                Rectangle().fill(Palette.secondary.color)
                                    .frame(width: geo.size.width * storage.share)
                            }
                        }
                        .frame(height: 2)
                    }
                }
                HairlinePanel {
                    HStack(spacing: 14) {
                        Image("Logo")
                            .resizable()
                            .frame(width: 52, height: 52)
                            .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                        VStack(alignment: .leading, spacing: 4) {
                            Text("String")
                                .font(Typeface.ui(16, .semibold))
                                .foregroundStyle(Palette.text.color)
                            Text(version)
                                .font(Typeface.mono(11))
                                .foregroundStyle(Palette.muted.color)
                            Text("Logo by awepollyon")
                                .font(Typeface.ui(12))
                                .foregroundStyle(Palette.faint.color)
                        }
                    }
                }
            }
            .padding(.horizontal, 18)
            .padding(.top, 6)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
        .overlay {
            if unpairAsked {
                AskPanel(
                    title: "Unpair this phone?",
                    text: "Your library stays on this phone. To sync again, pair with a new code from String on your PC.",
                    yes: "Unpair",
                    confirm: {
                        unpairAsked = false
                        hub?.unpair()
                    },
                    cancel: { unpairAsked = false })
            }
        }
    }
}

/// What's kept on the phone: how many of the library's songs, and the space they take.
struct Storage {
    let onPhone: Int
    let total: Int
    let bytes: Int64

    var share: CGFloat {
        total == 0 ? 0 : CGFloat(onPhone) / CGFloat(total)
    }

    var space: String {
        bytes == 0 ? "None" : size(bytes)
    }
}

/// A sentence in a panel, in the secondary grey, wrapping as needed.
private struct Words: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(Typeface.ui(14))
            .foregroundStyle(Palette.secondary.color)
            .fixedSize(horizontal: false, vertical: true)
    }
}
