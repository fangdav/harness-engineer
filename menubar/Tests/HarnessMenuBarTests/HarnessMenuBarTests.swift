import SwiftUI
import XCTest
@testable import HarnessMenuBar

final class HarnessMenuBarTests: XCTestCase {
    private func fixtureURL(_ name: String) throws -> URL {
        try XCTUnwrap(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
    }

    private func fixture(_ name: String) throws -> Data {
        try Data(contentsOf: fixtureURL(name))
    }

    private func status() throws -> Status {
        try Harness.decode(Status.self, from: fixture("status"))
    }

    private func proposals() throws -> Proposals {
        try Harness.decode(Proposals.self, from: fixture("proposals"))
    }

    private func status(with edits: [String: Any]) throws -> Status {
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture("status")) as? [String: Any])
        edits.forEach { json[$0] = $1 }
        return try Harness.decode(Status.self, from: JSONSerialization.data(withJSONObject: json))
    }

    /// A stand-in `harness` in a temp folder. It writes each command it is given to `calls`,
    /// prints the status fixture, shows its PATH for `proposals`, and fails for anything else.
    /// `cases` are more `case` arms, tried first.
    private func fakeHarness(_ cases: String = "") throws -> (env: [String: String], calls: () -> [String]) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        let script = """
            #!/bin/sh
            echo "$1" >> '\(dir.path)/calls'
            case "$1" in
              \(cases)
              status) cat '\(try fixtureURL("status").path)' ;;
              proposals) echo "$PATH" ;;
              *) echo "stand-in: no $1" >&2; exit 2 ;;
            esac

            """
        let path = dir.appendingPathComponent("harness").path
        try script.write(toFile: path, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: path)
        let calls = {
            ((try? String(contentsOfFile: "\(dir.path)/calls", encoding: .utf8)) ?? "")
                .split(separator: "\n").map(String.init)
        }
        return (["HARNESS_BIN": path, "PATH": "/usr/bin:/bin"], calls)
    }

    /// `count` proposals in the shape of the fixture's one, as a file the stand-in can print.
    private func manyProposals(_ count: Int, title: String) throws -> String {
        let rows = (1...count).map { n in
            ["repo": "acme/shop", "number": n, "title": title, "kind": "agents-rule-add", "sessions": 2,
             "url": "https://github.com/acme/shop/pull/\(n)"] as [String: Any]
        }
        let json: [String: Any] = ["proposals": rows, "problems": [], "note": NSNull()]
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).json")
        addTeardownBlock { try? FileManager.default.removeItem(at: file) }
        try JSONSerialization.data(withJSONObject: json).write(to: file)
        return file.path
    }

    func test_status_decodes_what_the_cli_prints() throws {
        let s = try status()
        XCTAssertEqual(s.daemon, .running)
        XCTAssertEqual([s.waiting, s.due, s.retrying, s.runsToday, s.dailyCap], [2, 1, 1, 3, 20])
        XCTAssertEqual(s.costTodayUsd, 0.42)
        XCTAssertEqual(s.lastRun?.said, "filed: orders-tests-need-db-feature")
        XCTAssertEqual(s.lastRun?.at, Date(timeIntervalSince1970: 1_796_206_440))
        XCTAssertEqual(s.warnings, [])
        XCTAssertEqual(s.nightlyLast, "2026-12-02")
        XCTAssertEqual(s.nightlyActions.map(\.what), ["effect", "skipped"])
        XCTAssertEqual(s.nightlyActions.first?.detail, "#14: helped (failed in 3 of 5 sessions before the merge, 0 of 10 after)")
    }

    func test_proposals_decode_what_the_cli_prints() throws {
        let p = try proposals()
        XCTAssertEqual(p.proposals.map(\.link?.absoluteString), ["https://github.com/acme/shop/pull/14"])
        XCTAssertEqual(p.proposals.first?.kind, "agents-rule-add")
        XCTAssertEqual(p.proposals.first?.sessions, 2)
        XCTAssertEqual(p.problems, [.init(repo: "acme/docs", detail: "gh pr list: gh failed: gh: boom")])
        XCTAssertNil(p.note)
    }

    func test_a_proposal_with_an_empty_link_still_decodes() throws {
        let json = String(decoding: try fixture("proposals"), as: UTF8.self)
            .replacingOccurrences(of: "https://github.com/acme/shop/pull/14", with: "")
        let p = try Harness.decode(Proposals.self, from: Data(json.utf8))
        XCTAssertEqual(p.proposals.map(\.number), [14])
    }

    func test_a_click_opens_only_an_https_page_on_github() {
        let link = { (url: String) in
            Proposals.Proposal(repo: "acme/shop", number: 14, title: "t", kind: "k", sessions: 0, url: url).link
        }
        XCTAssertEqual(link("https://github.com/acme/shop/pull/14")?.absoluteString, "https://github.com/acme/shop/pull/14")
        XCTAssertNil(link(""))
        XCTAssertNil(link("http://github.com/acme/shop/pull/14"))
        XCTAssertNil(link("https://github.com.evil.example/acme/shop/pull/14"))
        XCTAssertNil(link("https://evil.example/github.com/acme/shop/pull/14"))
        XCTAssertNil(link("file:///Applications/Calculator.app"))
        XCTAssertNil(link("x-apple.systempreferences:com.apple.preference.security"))
    }

    func test_json_in_another_shape_is_a_plain_failure() {
        XCTAssertThrowsError(try Harness.decode(Status.self, from: Data("{}".utf8))) { error in
            XCTAssertEqual(
                (error as? Harness.Failed)?.message,
                "harness printed JSON this app does not understand. Rebuild both from the same commit.")
        }
    }

    func test_the_binary_is_found_without_a_shell_path() {
        let home = NSHomeDirectory()
        XCTAssertEqual(Harness.binary([:]) { $0 == "/opt/homebrew/bin/harness" }, "/opt/homebrew/bin/harness")
        XCTAssertEqual(Harness.binary([:]) { _ in true }, "\(home)/.cargo/bin/harness")
        XCTAssertEqual(Harness.binary(["HARNESS_BIN": "/tmp/fake"]) { _ in false }, "/tmp/fake")
        XCTAssertNil(Harness.binary([:]) { _ in false })
    }

    func test_the_glance_shows_failure_pause_and_the_count() throws {
        let ok = try status()
        let none = Proposals(proposals: [], problems: [], note: nil)
        let now = Date(timeIntervalSince1970: 1_796_206_440)
        let glance = { (s: Result<Status, Harness.Failed>?, p: Result<Proposals, Harness.Failed>?) in
            Glance(status: s, statusAt: now, proposals: p, now: now)
        }
        XCTAssertEqual(glance(nil, nil).icon, Tokens.Icon.unknown)
        XCTAssertEqual(glance(.success(ok), .success(none)).icon, Tokens.Icon.ok)
        XCTAssertEqual(glance(.success(ok), .success(try proposals())).waiting, 1)
        XCTAssertEqual(glance(.success(ok), .success(try proposals())).icon, Tokens.Icon.failure, "a repo GitHub could not be asked about")
        XCTAssertEqual(glance(.success(try status(with: ["daemon": "paused", "paused": true])), .success(none)).icon, Tokens.Icon.paused)
        XCTAssertEqual(glance(.success(try status(with: ["daemon": "not_running", "paused": true])), .success(none)).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.success(try status(with: ["warnings": ["condensed output is far smaller than usual"]])), .success(none)).icon, Tokens.Icon.failure)
        let failedRun: [String: Any] = ["at": "2026-12-02T10:14:00Z", "project": "acme-shop", "ok": false, "said": "HTTP 403"]
        XCTAssertEqual(glance(.success(try status(with: ["last_run": failedRun])), .success(none)).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.failure(.init(message: "x")), .success(none)).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.success(ok), .failure(.init(message: "x"))).icon, Tokens.Icon.failure)
        for what in ["failed", "refused", "merge stopped"] {
            let night: [[String: Any]] = [["project": "acme-shop", "what": what, "detail": "x", "level": "trouble"]]
            XCTAssertEqual(
                glance(.success(try status(with: ["nightly_actions": night])), .success(none)).icon,
                Tokens.Icon.failure, "a nightly run that \(what)")
        }

        XCTAssertEqual(glance(.failure(.init(message: "x")), nil).icon, Tokens.Icon.failure, "before GitHub has answered")
        XCTAssertEqual(glance(.success(try status(with: ["daemon": "not_running"])), nil).icon, Tokens.Icon.failure)
        XCTAssertEqual(glance(.success(ok), nil).icon, Tokens.Icon.unknown)

        let aged = { (seconds: TimeInterval) in
            Glance(status: .success(ok), statusAt: now.addingTimeInterval(-seconds), proposals: .success(none), now: now)
        }
        XCTAssertEqual(aged(120).icon, Tokens.Icon.ok)
        XCTAssertEqual(aged(121).icon, Tokens.Icon.failure, "a status nobody has refreshed for two minutes")
        XCTAssertEqual(aged(121).spoken, "Harness: needs attention")
        XCTAssertEqual(aged(0).spoken, "Harness: running")
    }

    func test_running_harness_returns_what_it_printed_or_says_why_it_failed() throws {
        let env = try fakeHarness().env
        XCTAssertEqual(try Harness.decode(Status.self, from: Harness.run(["status", "--json"], env: env)), try status())
        XCTAssertEqual(
            String(decoding: try Harness.run(["proposals", "--json"], env: env), as: UTF8.self),
            "\(NSHomeDirectory())/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin\n",
            "harness runs gh by name, so it gets the folders a Finder-started app lacks")
        XCTAssertThrowsError(try Harness.run(["pause"], env: env)) { error in
            XCTAssertEqual((error as? Harness.Failed)?.message, "harness pause failed: stand-in: no pause")
        }
        XCTAssertThrowsError(try Harness.run(["status"], env: ["HARNESS_BIN": "/nonexistent/harness"])) { error in
            let message = (error as? Harness.Failed)?.message ?? ""
            XCTAssertTrue(message.hasPrefix("Could not start /nonexistent/harness: "), message)
        }
    }

    func test_a_harness_that_complains_at_length_is_still_read_to_the_end() throws {
        let env = try fakeHarness("loud) head -c 300000 /dev/zero | tr '\\0' 'e' >&2; echo done ;;").env
        XCTAssertEqual(String(decoding: try Harness.run(["loud"], env: env), as: UTF8.self), "done\n")
    }

    func test_a_harness_that_never_finishes_is_stopped() throws {
        let env = try fakeHarness("hang) exec sleep 30 ;;").env
        let started = Date()
        XCTAssertThrowsError(try Harness.run(["hang"], env: env, timeout: 1)) { error in
            XCTAssertEqual(
                (error as? Harness.Failed)?.message, "harness hang did not finish in 1 seconds, so it was stopped.")
        }
        XCTAssertLessThan(Date().timeIntervalSince(started), 5)
        XCTAssertGreaterThan(Harness.limit(for: ["proposals", "--json"]), Harness.limit(for: ["status", "--json"]))
    }

    @MainActor
    func test_two_refreshes_at_once_make_one_call() async throws {
        let (env, calls) = try fakeHarness("status) sleep 0.3; cat '\(try fixtureURL("status").path)' ;;")
        let model = Model(env: env)
        async let first: Void = model.refreshStatus()
        async let second: Void = model.refreshStatus()
        _ = await (first, second)
        XCTAssertEqual(calls(), ["status"])
        XCTAssertEqual(try model.status?.get(), try status())
        XCTAssertNotNil(model.statusAt)
        await model.refreshStatus()
        XCTAssertEqual(calls(), ["status", "status"])
    }

    @MainActor
    func test_a_slow_github_does_not_hold_back_status() async throws {
        let (env, calls) = try fakeHarness("proposals) sleep 3 ;;")
        // macOS can take over half a second to start a script it has not seen; that first start
        // must not come out of the time measured below.
        _ = try Harness.run(["status"], env: env)
        let model = Model(env: env)
        let loop = Task { await model.keepFresh(every: 0.2) }
        try await Task.sleep(nanoseconds: 1_500_000_000)
        loop.cancel()
        XCTAssertGreaterThanOrEqual(calls().filter { $0 == "status" }.count, 4, "\(calls())")
        XCTAssertEqual(calls().filter { $0 == "proposals" }.count, 1)
        XCTAssertNil(model.proposals)
        XCTAssertEqual(try model.status?.get(), try status())
    }

    @MainActor
    func test_a_failed_pause_keeps_the_status_and_says_why() async throws {
        let model = Model(env: try fakeHarness().env)
        await model.refreshStatus()
        await model.setPaused(true)
        XCTAssertEqual(try model.status?.get(), try status())
        XCTAssertEqual(model.lastGood, try status())
        XCTAssertEqual(model.actionFailed, "harness pause failed: stand-in: no pause")
    }

    @MainActor
    func test_a_pause_that_works_reloads_status_and_clears_the_last_error() async throws {
        let (env, calls) = try fakeHarness("resume) ;;")
        let model = Model(env: env)
        await model.setPaused(true)
        XCTAssertEqual(model.actionFailed, "harness pause failed: stand-in: no pause")
        await model.setPaused(false)
        XCTAssertNil(model.actionFailed)
        XCTAssertEqual(calls(), ["pause", "resume", "status"])
    }

    /// Sizes the panel the way a menu-bar window does: it offers no room and takes what the view
    /// asks for. Saves a picture when `HARNESS_PANEL_PICTURES` names a folder.
    @MainActor
    private func panelHeight(_ model: Model, picture: String, dark: Bool = false) -> CGFloat {
        let controller = NSHostingController(
            rootView: Panel(model: model).background(dark ? Color(white: 0.13) : Color.white)
                .environment(\.colorScheme, dark ? .dark : .light))
        controller.view.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        // Never put on screen: a window only so the view lays out and draws as it would in one.
        let window = NSWindow(
            contentRect: .zero, styleMask: .borderless, backing: .buffered, defer: true)
        window.contentViewController = controller
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let size = controller.sizeThatFits(in: .zero)
        window.setContentSize(size)
        window.layoutIfNeeded()
        let host = controller.view
        if let folder = ProcessInfo.processInfo.environment["HARNESS_PANEL_PICTURES"],
           let image = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: image)
            try? image.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: "\(folder)/\(picture).png"))
        }
        return size.height
    }

    @MainActor
    func test_the_panel_stays_short_enough_to_keep_its_buttons_on_screen() async throws {
        let few = Model(env: try fakeHarness("proposals) cat '\(try fixtureURL("proposals").path)' ;;").env)
        await few.refreshStatus()
        await few.refreshProposals()
        let short = panelHeight(few, picture: "few")
        XCTAssertGreaterThan(short, 150)
        XCTAssertLessThan(short, Tokens.Space.reportMax, "a short report is not padded out to the full height")

        let long = String(repeating: "A very long title that somebody pushed. ", count: 5)
        let many = Model(env: try fakeHarness("proposals) cat '\(try manyProposals(40, title: long))' ;;").env)
        await many.refreshStatus()
        await many.refreshProposals()
        XCTAssertEqual(try many.proposals?.get().proposals.count, 40)
        let tall = panelHeight(many, picture: "many")
        XCTAssertGreaterThan(tall, Tokens.Space.reportMax)
        XCTAssertLessThan(tall, 600, "only the buttons sit below a full report (04 spec, decision 15)")
    }

    /// The fixture with some keys changed, as a file the stand-in can print.
    private func edited(_ name: String, _ edits: [String: Any]) throws -> String {
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: fixture(name)) as? [String: Any])
        edits.forEach { json[$0] = $1 }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).json")
        addTeardownBlock { try? FileManager.default.removeItem(at: file) }
        try JSONSerialization.data(withJSONObject: json).write(to: file)
        return file.path
    }

    /// Every state a person can meet draws at a sensible height, in light and in dark. The
    /// pictures (saved when `HARNESS_PANEL_PICTURES` names a folder) are what a person checks.
    @MainActor
    func test_the_panel_draws_every_state() async throws {
        let nothing = try edited("proposals", ["proposals": [Any](), "problems": [Any]()])
        let action = { (what: String, level: String, detail: String) in
            ["project": "acme-shop", "what": what, "level": level, "detail": detail]
        }
        let trouble = try edited("status", [
            "last_run": ["at": "2026-12-02T10:14:00Z", "project": "acme-shop", "ok": false, "said": "HTTP 403"],
            "warnings": ["condensed output is far smaller than usual; run `harness doctor`"],
            "nightly_actions": [
                action("failed", "trouble", "gh pr list: gh could not confirm its login (logged out, or GitHub could not be reached)"),
                action("effect", "news", "#14: did not help (failed in 3 of 5 sessions before the merge, 6 of 10 after)"),
                action("opened", "news", "https://github.com/acme/shop/pull/15"),
                action("counts", "other", "agents-rule-add: 1 open, 1 merged, 0 closed unmerged, 0 reverted"),
            ],
        ])
        let quiet = try edited("status", [
            "waiting": 0, "due": 0, "retrying": 0, "runs_today": 0, "cost_today_usd": 0,
            "nightly_last": NSNull(), "nightly_actions": [Any](),
        ])
        // Both warnings at once: each is a line of its own.
        let unreadable = try edited("status", [
            "warnings": [
                "condensed output is far smaller than usual; run `harness doctor`",
                "a large transcript held too few readable prompts; run `harness doctor`",
            ],
        ])
        let paused = try edited("status", ["daemon": "paused", "paused": true])
        let stopped = try edited("status", ["daemon": "not_running"])
        let states: [(String, String)] = [
            ("paused", "status) cat '\(paused)' ;;"),
            ("not-running", "status) cat '\(stopped)' ;;"),
            ("status-failed", "status) echo 'config.toml: invalid type at line 3' >&2; exit 1 ;;"),
            ("trouble", "status) cat '\(trouble)' ;;"),
            ("quiet", "status) cat '\(quiet)' ;;"),
            ("two-warnings", "status) cat '\(unreadable)' ;;"),
        ]
        // All well, with one proposal waiting: the picture the README shows.
        let well = Model(env: try fakeHarness(
            "status) cat '\(fixtureURL("status").path)' ;; proposals) cat '\(try edited("proposals", ["problems": [Any]()]))' ;;").env)
        await well.refreshStatus()
        await well.refreshProposals()
        for dark in [false, true] {
            XCTAssertGreaterThan(panelHeight(well, picture: dark ? "well-dark" : "well", dark: dark), 100)
        }
        for (name, statusCase) in states {
            let model = Model(env: try fakeHarness("\(statusCase) proposals) cat '\(nothing)' ;;").env)
            await model.refreshStatus()
            await model.refreshProposals()
            for dark in [false, true] {
                let height = panelHeight(model, picture: dark ? "\(name)-dark" : name, dark: dark)
                XCTAssertGreaterThan(height, 100, name)
                XCTAssertLessThan(height, Tokens.Space.reportMax + 100, name)
            }
        }
    }

    /// `harness` runs `gh`, and a helper `gh` leaves behind can hold the pipe open for as long
    /// as it lives.
    func test_a_command_in_backticks_is_drawn_as_code_and_nothing_else_is_markdown() {
        let line = Panel.codeSpans("too few prompts; run `harness doctor` **now**")
        XCTAssertEqual(String(line.characters), "too few prompts; run harness doctor **now**")
        let code = line.runs.filter { $0.inlinePresentationIntent == .code }
        XCTAssertEqual(code.map { String(line[$0.range].characters) }, ["harness doctor"])
        for kept in ["an odd ` mark", "unexpected token: ``", "one ` here\nand one ` there"] {
            XCTAssertEqual(String(Panel.codeSpans(kept).characters), kept)
        }
    }

    func test_a_day_from_the_cli_reads_like_the_panels_other_dates() throws {
        let day = try XCTUnwrap(
            Calendar(identifier: .gregorian).date(
                from: DateComponents(year: 2026, month: 12, day: 7)))
        XCTAssertEqual(spokenDay("2026-12-07"), day.formatted(date: .abbreviated, time: .omitted))
        XCTAssertFalse(spokenDay("2026-12-07").contains("-"))
        XCTAssertEqual(spokenDay("yesterday"), "yesterday")
        XCTAssertEqual(spokenDay("2026-12"), "2026-12")
    }

    func test_output_is_returned_although_something_still_holds_the_pipe() throws {
        let fake = try fakeHarness("status) (sleep 20 &) ; echo printed ;;")
        let started = Date()
        let got = try Harness.run(["status"], env: fake.env)
        XCTAssertEqual(String(decoding: got, as: UTF8.self), "printed\n")
        XCTAssertLessThan(Date().timeIntervalSince(started), 10)
    }

    func test_the_bundle_script_refuses_an_argument_and_deletes_nothing() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        let kept = dir.appendingPathComponent("kept.txt")
        try Data("mine".utf8).write(to: kept)
        let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../bundle.sh").standardizedFileURL
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = [script.path, dir.path]
        let err = Pipe()
        process.standardOutput = FileHandle.nullDevice
        process.standardError = err
        try process.run()
        let said = String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 2)
        XCTAssertEqual(said, "bundle.sh takes no argument: it always builds ~/Applications/Harness.app\n")
        XCTAssertEqual(try String(contentsOf: kept, encoding: .utf8), "mine")
    }
}
