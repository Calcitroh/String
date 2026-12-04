import SwiftUI

@main
struct StringPhoneApp: App {
    private let route = ScreenRoute.from(arguments: ProcessInfo.processInfo.arguments)

    var body: some Scene {
        WindowGroup {
            Group {
                switch route {
                case .fonts:
                    FontsScreen()
                default:
                    Shell(
                        route: route, library: SampleLibrary.library, now: SampleLibrary.nowPlaying,
                        recent: SampleLibrary.recent)
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}
