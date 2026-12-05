import SwiftUI
import UIKit

/// Pairing with String on the PC: what to do there, then the address and code String shows, typed here or filled in
/// from its QR code (the iPhone's Camera opens the code's link in this app, which pairs at once).
struct PairScreen: View {
    let hub: LibraryStore?
    let link: PairLink?
    var back: () -> Void = {}
    var done: () -> Void = {}
    @State private var address: String
    @State private var code: String
    @State private var problem: String?
    @State private var pairing = false

    init(hub: LibraryStore?, link: PairLink?, back: @escaping () -> Void = {}, done: @escaping () -> Void = {}) {
        self.hub = hub
        self.link = link
        self.back = back
        self.done = done
        _address = State(initialValue: link?.shownAddress ?? "")
        _code = State(initialValue: link?.shownCode ?? "")
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                BackButton(action: back)
                HeadingText("Pair with String", size: 22)
                    .padding(.bottom, 4)
                HairlinePanel {
                    VStack(alignment: .leading, spacing: 12) {
                        PanelTitle(title: "On your PC", note: "First time only")
                        PairStep(number: 1, text: "Open String and go to Settings → Phone.")
                        PairStep(number: 2, text: "Turn on Let my phone connect, then press Pair a phone.")
                        PairStep(number: 3, text: "Scan the code it shows with your iPhone's Camera, or type it below.")
                    }
                }
                HairlinePanel {
                    VStack(alignment: .leading, spacing: 12) {
                        PanelTitle(title: "Type it", note: "As String shows it")
                        Field(label: "Address", prompt: "100.64.0.1", text: $address, keyboard: .numbersAndPunctuation)
                        Field(label: "Code", prompt: "ABCD-2345", text: $code, capitals: true)
                        if let problem {
                            Text(problem)
                                .font(Typeface.ui(14))
                                .foregroundStyle(Palette.secondary.color)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        HStack(spacing: 12) {
                            OutlineButton(title: pairing ? "Pairing…" : "Pair") {
                                Task { await pair() }
                            }
                            .disabled(pairing || hub == nil)
                            if pairing {
                                ProgressView()
                                    .tint(Palette.muted.color)
                            }
                        }
                    }
                }
                Text("Your phone and PC both need Tailscale on. Only your own devices can reach String.")
                    .font(Typeface.ui(12.5))
                    .foregroundStyle(Palette.faint.color)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 18)
            .padding(.top, 6)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
        .scrollDismissesKeyboard(.interactively)
        .task {
            if link != nil {
                await pair()
            }
        }
    }

    private func pair() async {
        guard let hub, !pairing else {
            return
        }
        guard let typed = PairLink.typed(address: address, code: code) else {
            problem = address.trimmingCharacters(in: .whitespaces).isEmpty
                ? "Type your PC's address, as String shows it."
                : "Check the address and the code. The code is eight letters and numbers, like ABCD-2345."
            return
        }
        problem = nil
        pairing = true
        let error = await hub.pair(typed, name: UIDevice.current.name)
        pairing = false
        if let error {
            problem = LibraryStore.pairingProblem(error)
        } else {
            done()
        }
    }
}

/// One step of what to do on the PC: its number in mono, then the words.
private struct PairStep: View {
    let number: Int
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(verbatim: "\(number)")
                .font(Typeface.mono(12))
                .foregroundStyle(Palette.faint.color)
            Text(text)
                .font(Typeface.ui(14))
                .foregroundStyle(Palette.secondary.color)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
