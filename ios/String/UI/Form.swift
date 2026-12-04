import SwiftUI
import UIKit

/// A panel's name in capitals, with a short note on the right in mono, as the PC's Settings panels have.
struct PanelTitle: View {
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
struct Field: View {
    let label: String
    let prompt: String
    @Binding var text: String
    var secret = false
    var keyboard: UIKeyboardType = .default
    /// Typed in capitals, as String's pairing codes are.
    var capitals = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HeadingText(label, size: 10, color: Palette.faint)
            Group {
                if secret {
                    SecureField("", text: $text, prompt: Text(prompt).foregroundStyle(Palette.faint.color))
                } else {
                    TextField("", text: $text, prompt: Text(prompt).foregroundStyle(Palette.faint.color))
                        .textInputAutocapitalization(capitals ? .characters : .never)
                        .autocorrectionDisabled()
                        .keyboardType(keyboard)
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
struct Fact: View {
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
