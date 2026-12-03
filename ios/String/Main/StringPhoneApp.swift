import SwiftUI

@main
struct StringPhoneApp: App {
    private let route = ScreenRoute.from(arguments: ProcessInfo.processInfo.arguments)

    var body: some Scene {
        WindowGroup {
            Group {
                switch route {
                case .home:
                    HomePlaceholder()
                case .about:
                    AboutScreen()
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}
