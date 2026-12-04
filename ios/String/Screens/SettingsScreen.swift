import SwiftUI

/// Settings: pairing with String on the PC, the Navidrome login the songs come from, what's stored on the phone, and
/// this build with the logo's credit.
struct SettingsScreen: View {
    var back: () -> Void = {}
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
                        Text("Not paired yet. Turn on Settings → Phone in String on your PC.")
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.secondary.color)
                            .fixedSize(horizontal: false, vertical: true)
                        OutlineButton(title: "Scan the code")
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
                        Fact(name: "Songs on this phone", value: "38 of 45")
                        Fact(name: "Space used", value: "312 MB")
                        GeometryReader { geo in
                            ZStack(alignment: .leading) {
                                Rectangle().fill(Palette.hair2.color)
                                Rectangle().fill(Palette.secondary.color).frame(width: geo.size.width * 38 / 45)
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
    }
}

/// A panel's name in capitals, with a short note on the right in mono, as the PC's Settings panels have.
private struct PanelTitle: View {
    let title: String
    let note: String

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            HeadingText(title, size: 12)
            Spacer(minLength: 8)
            Text(note)
                .font(Typeface.mono(10.5))
                .foregroundStyle(Palette.faint.color)
                .lineLimit(1)
        }
    }
}

/// A labelled box to type in.
private struct Field: View {
    let label: String
    let prompt: String
    @Binding var text: String
    var secret = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HeadingText(label, size: 10, color: Palette.faint)
            Group {
                if secret {
                    SecureField("", text: $text, prompt: Text(prompt).foregroundStyle(Palette.faint.color))
                } else {
                    TextField("", text: $text, prompt: Text(prompt).foregroundStyle(Palette.faint.color))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }
            }
            .font(Typeface.mono(13))
            .foregroundStyle(Palette.text.color)
            .padding(.horizontal, 12)
            .frame(height: 40)
            .background(Palette.bg2.color)
            .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
        }
    }
}

/// A name and its value in mono, on one line.
private struct Fact: View {
    let name: String
    let value: String

    var body: some View {
        HStack {
            Text(name)
                .font(Typeface.ui(14))
                .foregroundStyle(Palette.secondary.color)
            Spacer()
            Text(value)
                .font(Typeface.mono(12))
                .foregroundStyle(Palette.text.color)
        }
    }
}
