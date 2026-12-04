import SwiftUI

enum Tab: CaseIterable {
    case home, library, search

    var title: String {
        switch self {
        case .home: "Home"
        case .library: "Library"
        case .search: "Search"
        }
    }

    var symbol: String {
        switch self {
        case .home: "house"
        case .library: "square.grid.2x2"
        case .search: "magnifyingglass"
        }
    }
}

/// String's own tab bar: a hairline above, capitals in the heading face, the current tab lit in the tint with a soft
/// glow and the others muted.
struct TabBar: View {
    @Binding var tab: Tab
    var tint: Tint = .mono

    var body: some View {
        VStack(spacing: 0) {
            Rule(color: Palette.hair)
            HStack(spacing: 0) {
                ForEach(Tab.allCases, id: \.self) { t in
                    let lit = t == tab
                    Button {
                        tab = t
                    } label: {
                        VStack(spacing: 5) {
                            Image(systemName: t.symbol)
                                .font(.system(size: 18, weight: lit ? .semibold : .regular))
                            Text(t.title.uppercased())
                                .font(Typeface.heading.font(10.5))
                                .tracking(2)
                        }
                        .foregroundStyle((lit ? tint.rgba : Palette.faint).color)
                        .shadow(color: lit ? tint.rgba.color.opacity(0.55) : .clear, radius: 6)
                        .frame(maxWidth: .infinity)
                        .padding(.top, 10)
                        .padding(.bottom, 4)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .background(Palette.deep.color.ignoresSafeArea(edges: .bottom))
    }
}
