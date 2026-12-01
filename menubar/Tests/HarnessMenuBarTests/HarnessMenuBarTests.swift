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

    /// A stand-in `harness` in a temp folder: prints the status fixture, shows its PATH for
    /// `proposals`, and fails for anything else.
    private func fakeHarness() throws -> String {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        let script = """
            #!/bin/sh
            case "$1" in
              status) cat '\(try fixtureURL("status").path)' ;;
              proposals) echo "$PATH" ;;
              *) echo "stand-in: no $1" >&2; exit 2 ;;
            esac

            """
        let path = dir.appendingPathComponent("harness").path
        try script.write(toFile: path, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: path)
        return path
    }

    func test_status_decodes_what_the_cli_prints() throws {
        let s = try status()
        XCTAssertEqual(s.daemon, .running)
        XCTAssertEqual([s.waiting, s.due, s.retrying, s.runsToday, s.dailyCap], [2, 1, 1, 3, 20])
        XCTAssertEqual(s.costTodayUsd, 0.42)
        XCTAssertEqual(s.lastRun?.said, "filed: orders-tests-need-db-feature")
        XCTAssertEqual(s.lastRun?.at, Date(timeIntervalSince1970: 1_796_206_440))
        XCTAssertEqual(s.warnings, [])
        XCTAssertNil(s.nightlyLast)
        XCTAssertEqual(s.nightlyActions, [])
    }

    func test_proposals_decode_what_the_cli_prints() throws {
        let p = try proposals()
        XCTAssertEqual(p.proposals.map(\.url.absoluteString), ["https://github.com/acme/shop/pull/14"])
        XCTAssertEqual(p.proposals.first?.kind, "agents-rule-add")
        XCTAssertEqual(p.proposals.first?.sessions, 2)
        XCTAssertEqual(p.problems, [.init(repo: "acme/docs", detail: "gh pr list: gh failed: gh: boom")])
        XCTAssertNil(p.note)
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
        let glance = { (s: Result<Status, Harness.Failed>?, p: Result<Proposals, Harness.Failed>?) in
            Glance(status: s, proposals: p)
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
    }

    func test_running_harness_returns_what_it_printed_or_says_why_it_failed() throws {
        let env = ["HARNESS_BIN": try fakeHarness(), "PATH": "/usr/bin:/bin"]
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
}
