@testable import StringPhone
import XCTest

final class ListeningStatsTests: XCTestCase {
    /// The document String on the PC sends (`phone_link/stats.rs`), cut down to one period.
    private let pc = #"""
        {"v":1,"since":"2025-03-01","streak":3,"weekStart":"sun","periods":[
          {"kind":"week","from":"2026-11-29","to":"2026-12-05","total":7260.5,"previous":null,"phone":600,
           "spotify":0,"units":[{"from":"2026-11-29","seconds":0},{"from":"2026-11-30","seconds":7260.5}],
           "current":1,"hours":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,7260.5,0,0],
           "artists":[{"name":"Lantern Choir","key":"lantern choir","seconds":7000},{"name":"Gone","seconds":260.5}],
           "songs":[{"id":"s1","title":"Ember","artist":"Lantern Choir","seconds":7000},
                    {"title":"Old song","artist":"Gone","seconds":260.5}]}]}
        """#

    func test_readsWhatThePCSends() throws {
        let stats = try JSONDecoder().decode(ListeningStats.self, from: Data(pc.utf8))
        XCTAssertEqual(stats.streak, 3)
        XCTAssertEqual(stats.weekStart, "sun")
        let week = try XCTUnwrap(stats.period(.week))
        XCTAssertNil(stats.period(.day))
        XCTAssertEqual(week.total, 7260.5)
        XCTAssertNil(week.previous)
        XCTAssertEqual(week.units.map(\.seconds), [0, 7260.5])
        XCTAssertNil(week.units[0].hour)
        XCTAssertEqual(week.current, 1)
        XCTAssertEqual(week.artists.map(\.key), ["lantern choir", nil])
        XCTAssertEqual(week.songs.map(\.id), ["s1", nil])
    }

    func test_headingAsThePCWritesIt() {
        var stats = ListeningStats(v: 1, since: "2025-03-01", streak: 5, weekStart: "mon", periods: [])
        XCTAssertEqual(stats.heading, "Since Mar 1, 2025 · 5-day streak")
        stats.streak = 1
        XCTAssertEqual(stats.heading, "Since Mar 1, 2025")
        stats.since = nil
        XCTAssertEqual(stats.heading, "Time spent listening, counted as you play")
    }

    func test_weekdays() {
        XCTAssertEqual(ListeningStats.day("2026-12-05")?.weekday, 5)  // a Saturday
        XCTAssertEqual(ListeningStats.day("2026-11-30")?.weekday, 0)  // a Monday
        XCTAssertEqual(ListeningStats.day("2024-02-29")?.weekday, 3)  // a Thursday
        XCTAssertEqual(ListeningStats.day("2000-01-01")?.weekday, 5)
        XCTAssertNil(ListeningStats.day("2026-13-01"))
        XCTAssertNil(ListeningStats.day("soon"))
    }

    func test_readsLastWeeksRecap() throws {
        let json = #"""
            {"v":1,"streak":0,"weekStart":"mon","periods":[],
             "lastWeek":{"from":"2026-11-23","to":"2026-11-29","total":1300,"previous":60,
               "artists":[{"name":"Artist","key":"artist","seconds":1300}],
               "songs":[{"id":"s1","title":"One","artist":"Artist","seconds":900},
                        {"title":"Gone","artist":"Artist","seconds":400}],
               "days":[0,900,0,0,0,400,0],"busiestDay":1,"busiestHour":21,
               "newSong":{"title":"Gone","artist":"Artist","seconds":400},"seen":false}}
            """#
        let stats = try JSONDecoder().decode(ListeningStats.self, from: Data(json.utf8))
        let week = try XCTUnwrap(stats.lastWeek)
        XCTAssertEqual(week.from, "2026-11-23")
        XCTAssertEqual(week.days, [0, 900, 0, 0, 0, 400, 0])
        XCTAssertEqual(week.busiestDay, 1)
        XCTAssertEqual(week.songs.map(\.id), ["s1", nil])
        XCTAssertEqual(week.newSong?.title, "Gone")
        XCTAssertFalse(week.seen)
        XCTAssertEqual(week.dates, "Nov 23 – 29")
        // An older PC sends none.
        XCTAssertNil(try JSONDecoder().decode(ListeningStats.self, from: Data(pc.utf8)).lastWeek)
    }

    func test_lastWeekIsTheMondayToSundayBeforeThisOne() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        func monday(_ y: Int, _ m: Int, _ d: Int) throws -> String {
            let date = try XCTUnwrap(calendar.date(from: DateComponents(year: y, month: m, day: d, hour: 12)))
            return ListeningStats.lastFullWeek(date, calendar: calendar)
        }
        XCTAssertEqual(try monday(2026, 12, 5), "2026-11-23")  // a Saturday
        XCTAssertEqual(try monday(2026, 11, 30), "2026-11-23")  // a Monday
        XCTAssertEqual(try monday(2026, 12, 6), "2026-11-23")  // a Sunday
        XCTAssertEqual(try monday(2026, 12, 7), "2026-11-30")
        XCTAssertEqual(try monday(2027, 1, 3), "2026-12-21")
    }

    func test_aCopyIsCurrentOnlyOnTheDayItWasCounted() throws {
        let stats = try JSONDecoder().decode(ListeningStats.self, from: Data(pc.utf8))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let saturday = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 12, day: 5, hour: 12)))
        // No day period: never current.
        XCTAssertFalse(stats.isCurrent(on: saturday, calendar: calendar))
        let sample = ListeningStats.sample(SampleLibrary.library)
        XCTAssertTrue(sample.isCurrent(on: saturday, calendar: calendar))
        XCTAssertFalse(sample.isCurrent(on: saturday.addingTimeInterval(86_400), calendar: calendar))
    }

    func test_anOldCopyNamesItsPeriodsByTheirDates() throws {
        let sample = ListeningStats.sample(SampleLibrary.library)
        func name(_ kind: ListeningStats.Kind) throws -> String {
            ListeningStats.name(try XCTUnwrap(sample.period(kind)), kind: kind)
        }
        XCTAssertEqual(try name(.day), "Sat, Dec 5")
        XCTAssertEqual(try name(.week), "Week of Nov 30")
        XCTAssertEqual(try name(.month), "December 2026")
        XCTAssertEqual(try name(.year), "2026")
        XCTAssertEqual(try XCTUnwrap(sample.period(.week)).withoutNow.current, nil)
    }

    func test_barLabelsAsThePCWritesThem() {
        typealias U = ListeningStats.Unit
        let label = ListeningStats.label
        XCTAssertEqual(label(U(from: "2026-12-05", hour: 0, seconds: 0), 0, .day), "12a")
        XCTAssertEqual(label(U(from: "2026-12-05", hour: 5, seconds: 0), 5, .day), "")
        XCTAssertEqual(label(U(from: "2026-12-05", hour: 18, seconds: 0), 18, .day), "6p")
        XCTAssertEqual(label(U(from: "2026-12-05", hour: nil, seconds: 0), 5, .week), "Sat")
        XCTAssertEqual(label(U(from: "2026-12-01", hour: nil, seconds: 0), 0, .month), "1")
        XCTAssertEqual(label(U(from: "2026-12-03", hour: nil, seconds: 0), 2, .month), "")
        XCTAssertEqual(label(U(from: "2026-12-10", hour: nil, seconds: 0), 9, .month), "10")
        XCTAssertEqual(label(U(from: "2026-12-01", hour: nil, seconds: 0), 11, .year), "D")
        XCTAssertEqual(label(U(from: "2025-03-01", hour: nil, seconds: 0), 0, .all), "Mar '25")
        XCTAssertEqual(label(U(from: "2026-01-01", hour: nil, seconds: 0), 10, .all), "Jan '26")
        XCTAssertEqual(label(U(from: "2026-02-01", hour: nil, seconds: 0), 11, .all), "F")
    }

    func test_longLabelsForATappedBar() {
        typealias U = ListeningStats.Unit
        let long = ListeningStats.long
        XCTAssertEqual(long(U(from: "2026-12-05", hour: 21, seconds: 0), .day), "9 PM")
        XCTAssertEqual(long(U(from: "2026-12-05", hour: 0, seconds: 0), .day), "12 AM")
        XCTAssertEqual(long(U(from: "2026-12-03", hour: nil, seconds: 0), .week), "Thursday, Dec 3")
        XCTAssertEqual(long(U(from: "2026-12-03", hour: nil, seconds: 0), .month), "Thu, Dec 3")
        XCTAssertEqual(long(U(from: "2026-12-01", hour: nil, seconds: 0), .year), "December 2026")
    }

    /// The PC's `scale`: minutes up to an hour and a half, hours after, at most four lines.
    func test_chartScale() {
        XCTAssertTrue(ListeningStats.scale(0) == (60, 60, true))
        XCTAssertTrue(ListeningStats.scale(200) == (60, 240, true))
        XCTAssertTrue(ListeningStats.scale(1_000) == (300, 1_200, true))
        XCTAssertTrue(ListeningStats.scale(5_000) == (1_800, 5_400, true))
        XCTAssertTrue(ListeningStats.scale(12_600) == (3_600, 14_400, false))
        XCTAssertTrue(ListeningStats.scale(300_000) == (86_400, 345_600, false))
        XCTAssertTrue(ListeningStats.scale(5_000_000) == (1_296_000, 5_184_000, false))
        XCTAssertEqual(ListeningStats.tick(0, minutes: true), "0")
        XCTAssertEqual(ListeningStats.tick(900, minutes: true), "15m")
        XCTAssertEqual(ListeningStats.tick(7_200, minutes: false), "2h")
    }

    func test_theSampleIsWholeAndAddsUp() throws {
        let stats = ListeningStats.sample(SampleLibrary.library)
        XCTAssertEqual(stats.periods.map(\.kind), ListeningStats.Kind.allCases.map(\.rawValue))
        for period in stats.periods {
            XCTAssertEqual(period.total, period.units.reduce(0) { $0 + $1.seconds }, accuracy: 0.001, period.kind)
            XCTAssertEqual(period.hours.count, 24)
            XCTAssertTrue(period.current.map { period.units.indices.contains($0) } ?? false, period.kind)
            XCTAssertEqual(period.hours.reduce(0, +), period.total, accuracy: 0.001, period.kind)
            XCTAssertFalse(period.artists.isEmpty)
        }
        let week = try XCTUnwrap(stats.period(.week))
        XCTAssertEqual(week.units.count, 7)
        XCTAssertEqual(week.units[5].from, "2026-12-05")
        XCTAssertEqual(try XCTUnwrap(stats.period(.month)).units.count, 31)
        XCTAssertEqual(try XCTUnwrap(stats.period(.all)).units.last?.from, "2026-12-01")
    }

    func test_fetchAsksWithTheToken() async throws {
        defer { StubProtocol.reset() }
        StubProtocol.answer(200, pc)
        let client = HubClient(host: "fd7a:115c::1", port: 47533, session: StubProtocol.session())
        let stats = try await client.stats(token: "tok")
        XCTAssertEqual(stats.streak, 3)
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.httpMethod, "GET")
        XCTAssertEqual(request.url?.absoluteString, "http://[fd7a:115c::1]:47533/v1/stats")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer tok")
    }

    /// A failed ask isn't repeated every minute (Try again still asks), and another profile's listening never shows.
    @MainActor
    func test_aFailedAskWaitsUnlessAskedAgainAndProfilesStayApart() async throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "stats-\(UUID()).json")
        defer { try? FileManager.default.removeItem(at: file) }
        let store = StatsStore(file: file, session: StubProtocol.session())
        let home = Pairing(host: "100.101.102.103", port: 47533, token: "tok", phone: "phone-1", scope: "a")
        StubProtocol.fail(.cannotConnectToHost)
        store.refresh(pairing: home)
        for _ in 0..<500 where store.state == .loading { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        guard case .away = store.state else { return XCTFail("says why: \(store.state)") }
        store.refresh(pairing: home)
        XCTAssertEqual(StubProtocol.requests.count, 1, "not asked again a moment later")
        let body = try JSONEncoder().encode(ListeningStats.sample(SampleLibrary.library))
        StubProtocol.answer(200, String(decoding: body, as: UTF8.self))
        store.refresh(pairing: home, fresh: 0)
        for _ in 0..<500 where store.state == .loading { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(StubProtocol.requests.count, 1, "Try again asks")
        XCTAssertEqual(store.state, .idle)
        XCTAssertNotNil(store.stats)
        var other = home
        other.scope = "b"
        store.refresh(pairing: other)
        XCTAssertNil(store.stats, "another profile's listening goes at once")
        store.cancel()
        XCTAssertEqual(store.state, .idle)
    }

    /// A copy kept by an older version (by the PC's address alone) can't say whose listening it is: it goes.
    @MainActor
    func test_anOlderCopyKeptByAddressAloneGoes() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "stats-\(UUID()).json")
        defer { try? FileManager.default.removeItem(at: file) }
        let old = #"{"at":0,"host":"100.101.102.103","stats":{"v":1,"streak":0,"weekStart":"mon","periods":[]}}"#
        try Data(old.utf8).write(to: file)
        let store = StatsStore(file: file)
        XCTAssertNil(store.stats)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    func test_anOlderPCSaysSo() async {
        defer { StubProtocol.reset() }
        StubProtocol.answer(404, "")
        let client = HubClient(host: "100.101.102.103", port: 47533, session: StubProtocol.session())
        do throws(HubError) {
            _ = try await client.stats(token: "tok")
            XCTFail("an older String has no Stats")
        } catch {
            XCTAssertEqual(error, .unexpected(404))
            XCTAssertEqual(
                StatsStore.words(error),
                "String on your PC is older than this app: update it there to see your listening here.")
        }
    }
}
