/// The accent String draws with, picked on the PC: Mono, Arc or Ember (native/string-app/src/theme.rs).
enum Tint: Equatable, Sendable {
    case mono, arc, ember

    /// The PC's `tint` setting: "arc" or "ember", anything else is Mono.
    init(setting: String?) {
        switch setting {
        case "arc": self = .arc
        case "ember": self = .ember
        default: self = .mono
        }
    }

    var rgba: RGBA {
        switch self {
        case .mono: RGBA(236, 238, 242)
        case .arc: RGBA(120, 220, 255)
        case .ember: RGBA(255, 190, 112)
        }
    }
}
