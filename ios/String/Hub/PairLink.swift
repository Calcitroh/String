import Foundation
import Network

/// Where String on the PC listens and the pairing code it shows. It comes from the link in String's QR code
/// (`string-phone://pair?h=<address>&p=<port>&c=<code>`, which the iPhone's Camera opens in this app) or from what the
/// person types.
struct PairLink: Hashable, Sendable {
    let host: String
    let port: Int
    /// Eight letters, without the dash.
    let code: String

    static let defaultPort = 47533
    /// The letters String's codes are made of (`phones.rs`): no I, L, O, 0 or 1.
    static let alphabet = Set("ABCDEFGHJKMNPQRSTUVWXYZ23456789")

    /// The address as a person would type it: the port only when it isn't String's own.
    var shownAddress: String {
        guard port != Self.defaultPort else {
            return host
        }
        return host.contains(":") ? "[\(host)]:\(port)" : "\(host):\(port)"
    }

    /// The code as String shows it: `ABCD-2345`.
    var shownCode: String {
        "\(code.prefix(4))-\(code.dropFirst(4))"
    }

    static func parse(_ url: URL) -> PairLink? {
        guard url.scheme == "string-phone", url.host() == "pair",
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        else {
            return nil
        }
        func value(_ name: String) -> String? {
            items.first { $0.name == name }?.value
        }
        guard let host = value("h"), validHost(host), let port = value("p").flatMap({ Int($0) }),
            (1...65535).contains(port), let code = normalCode(value("c") ?? "")
        else {
            return nil
        }
        return PairLink(host: host, port: port, code: code)
    }

    /// A link handed over at launch (`-open <link>`), as the screenshot run pairs: iOS asks before it passes a link
    /// from the simulator's tools to the app, and no script can answer.
    static func from(arguments: [String]) -> PairLink? {
        guard let flag = arguments.firstIndex(of: "-open"), flag + 1 < arguments.count,
            let url = URL(string: arguments[flag + 1])
        else {
            return nil
        }
        return parse(url)
    }

    /// What the person typed: an address with or without `:port` (IPv6 in brackets when it has a port), and the code
    /// in any case, with or without the dash or spaces.
    static func typed(address: String, code: String) -> PairLink? {
        guard let code = normalCode(code) else {
            return nil
        }
        var host = address.trimmingCharacters(in: .whitespaces)
        var port = defaultPort
        if host.hasPrefix("[") {
            guard let close = host.firstIndex(of: "]") else {
                return nil
            }
            let rest = host[host.index(after: close)...]
            if !rest.isEmpty {
                guard rest.hasPrefix(":"), let p = Int(rest.dropFirst()), (1...65535).contains(p) else {
                    return nil
                }
                port = p
            }
            host = String(host[host.index(after: host.startIndex)..<close])
            guard host.contains(":") else { return nil }
        } else if host.filter({ $0 == ":" }).count == 1 {
            let parts = host.split(separator: ":", omittingEmptySubsequences: false)
            guard let p = Int(parts[1]), (1...65535).contains(p) else {
                return nil
            }
            port = p
            host = String(parts[0])
        }
        guard validHost(host) else {
            return nil
        }
        return PairLink(host: host, port: port, code: code)
    }

    static func validHost(_ host: String) -> Bool {
        if host.contains(":") { return IPv6Address(host) != nil && !host.contains("%") }
        let domain = host.hasSuffix(".") ? host.dropLast() : host[...]
        guard !domain.isEmpty, host.utf8.count <= 253 else { return false }
        if domain.allSatisfy({ $0.isNumber || $0 == "." }) { return IPv4Address(host) != nil }
        return domain.split(separator: ".", omittingEmptySubsequences: false).allSatisfy { label in
            (1...63).contains(label.count) && label.first != "-" && label.last != "-" &&
                label.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }
        }
    }

    /// The code upper-cased with dashes and spaces dropped, if it is eight of String's letters.
    static func normalCode(_ text: String) -> String? {
        let code = text.uppercased().filter { $0 != "-" && !$0.isWhitespace }
        guard code.count == 8, code.allSatisfy({ alphabet.contains($0) }) else {
            return nil
        }
        return code
    }
}
