import SwiftUI

/// What this copy of String is, and who made its logo.
struct AboutScreen: View {
    private var version: String {
        let info = Bundle.main.infoDictionary ?? [:]
        let short = info["CFBundleShortVersionString"] as? String ?? "?"
        let build = info["CFBundleVersion"] as? String ?? "?"
        return "Version \(short) (\(build))"
    }

    var body: some View {
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            VStack(spacing: 14) {
                Image("Logo")
                    .resizable()
                    .frame(width: 96, height: 96)
                    .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                Text("String")
                    .font(.system(size: 28, weight: .semibold))
                    .foregroundStyle(Palette.text.color)
                Text(version)
                    .font(.system(size: 15))
                    .foregroundStyle(Palette.muted.color)
                Text("Logo by awepollyon")
                    .font(.system(size: 13))
                    .foregroundStyle(Palette.faint.color)
            }
        }
    }
}
