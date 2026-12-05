import SwiftUI

/// A question in a panel over the screen, as String asks on the PC: a title, a sentence, Cancel and the strong button
/// that does it. Drawn in String's own greys, where iOS's dialog would be red and blue. A tap on the dimmed screen
/// cancels.
struct AskPanel: View {
    let title: String
    let text: String
    let yes: String
    var confirm: () -> Void
    var cancel: () -> Void

    var body: some View {
        ZStack {
            Color.black.opacity(0.62)
                .ignoresSafeArea()
                .onTapGesture(perform: cancel)
            VStack(alignment: .leading, spacing: 14) {
                HeadingText(title, size: 12)
                Text(text)
                    .font(Typeface.ui(14))
                    .foregroundStyle(Palette.secondary.color)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 10) {
                    Spacer()
                    OutlineButton(title: "Cancel", action: cancel)
                    OutlineButton(title: yes, strong: true, action: confirm)
                }
                .padding(.top, 2)
            }
            .padding(20)
            .background(Palette.panel.color)
            .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
            .padding(.horizontal, 26)
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(.isModal)
        }
    }
}
