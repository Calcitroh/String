import SwiftUI

/// Settings: pairing with String on the PC, the Navidrome login the songs come from, what's stored on the phone, and
/// this build with the logo's credit.
struct SettingsScreen: View {
    /// String on the PC; nil for the mockups.
    var hub: LibraryStore?
    var storage = Storage(onPhone: 0, total: 0, bytes: 0)
    var back: () -> Void = {}
    var pair: () -> Void = {}
    @State private var unpairAsked = false
    @State private var address = ""
    @State private var user = ""
    @State private var password = ""

    private var version: String {
        let info = Bundle.main.infoDictionary ?? [:]
        let short = info["CFBundleShortVersionString"] as? String ?? "?"
        let build = info["CFBundleVersion"] as? String ?? "?"
        return "Version \(short) (\(build))"
    }

    /// A test build stops opening 90 days after it was made.
    private var goodUntil: String {
        let made = Bundle.main.executableURL
            .flatMap { try? FileManager.default.attributesOfItem(atPath: $0.path)[.modificationDate] as? Date }
            ?? Date()
        let until = Calendar.current.date(byAdding: .day, value: 90, to: made) ?? made
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_GB")
        format.dateFormat = "d MMM yyyy"
        return format.string(from: until)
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
                            Fact(name: "Paired with", value: pairing.host)
                            Fact(
                                name: "Last synced",
                                value: hub.syncedAt.map { LibraryStore.when($0, now: Date()) } ?? "Not yet")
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
                HairlinePanel {
                    VStack(alignment: .leading, spacing: 12) {
                        PanelTitle(title: "Navidrome", note: "Where songs come from")
                        Field(label: "Address", prompt: "http://your-pc:4533", text: $address)
                        Field(label: "User", prompt: "Your Navidrome user", text: $user)
                        Field(label: "Password", prompt: "Your Navidrome password", text: $password, secret: true)
                    }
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
                            Text("\(version) · good until \(goodUntil)")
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
        .confirmationDialog("Unpair this phone?", isPresented: $unpairAsked, titleVisibility: .visible) {
            Button("Unpair", role: .destructive) {
                hub?.unpair()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Your library stays on this phone. To sync again, pair with a new code from String on your PC.")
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
        bytes == 0 ? "None" : bytes.formatted(.byteCount(style: .file))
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
