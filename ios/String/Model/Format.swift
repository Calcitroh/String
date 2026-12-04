// Numbers in String's words, so the phone and the PC write them alike.

/// A song's time, as String on the PC writes it (`theme.rs` `time`): minutes and seconds, no hours, cut down to the
/// second. 3723 s is "62:03".
func clock(_ seconds: Double) -> String {
    let s = whole(seconds)
    let rest = s % 60
    return "\(s / 60):\(rest < 10 ? "0" : "")\(rest)"
}

/// A length in words, as String's Stats writes it (`screens/stats.rs` `duration`): "< 1 min", "47 min", "1 hr 12 min";
/// short: "<1m", "47m", "1h 12m". Rounded to the second first.
func length(_ seconds: Double, short: Bool) -> String {
    let s = whole(seconds.rounded())
    if s < 60 {
        switch (s > 0, short) {
        case (true, true): return "<1m"
        case (true, false): return "< 1 min"
        case (false, true): return "0m"
        case (false, false): return "0 min"
        }
    }
    let (h, m) = (s / 3600, s % 3600 / 60)
    let (hours, mins) = short ? ("h", "m") : (" hr", " min")
    switch (h, m) {
    case (0, _): return "\(m)\(mins)"
    case (_, 0): return "\(h)\(hours)"
    default: return "\(h)\(hours) \(m)\(mins)"
    }
}

/// "1 song", "12 songs".
func songCount(_ n: Int) -> String {
    n == 1 ? "1 song" : "\(n) songs"
}

/// A size as iPhone Storage writes it: "820 MB", "4.2 GB".
func size(_ bytes: Int64) -> String {
    guard bytes > 0 else { return "0 MB" }
    guard bytes >= 1_000_000 else { return "< 1 MB" }
    guard bytes >= 1_000_000_000 else { return "\(Int((Double(bytes) / 1e6).rounded())) MB" }
    let tenths = Int((Double(bytes) / 1e8).rounded())
    return tenths % 10 == 0 ? "\(tenths / 10) GB" : "\(tenths / 10).\(tenths % 10) GB"
}

/// Whole seconds, never below zero: a negative or unreadable time counts as none.
private func whole(_ seconds: Double) -> Int {
    guard seconds.isFinite, seconds > 0 else { return 0 }
    return Int(min(seconds, 1e15))
}
