import Foundation

/// What `harness status --json` prints.
struct Status: Decodable, Equatable {
    enum Daemon: String, Decodable {
        case running, paused
        case notRunning = "not_running"
    }
    struct LastRun: Decodable, Equatable {
        let at: Date
        let project: String
        let ok: Bool
        let said: String
    }
    /// One thing the last nightly run did. `what` is the run's own word for it, such as
    /// "effect" (whether a merged change helped), "opened", "merged", "failed" or "skipped".
    struct Action: Decodable, Equatable {
        let project: String
        let what: String
        let detail: String
        /// How much the line matters, decided by the CLI: `trouble`, `news` or `other`.
        let level: String
        var isTrouble: Bool { level == "trouble" }
    }
    let daemon: Daemon
    let paused: Bool
    let waiting: Int
    let due: Int
    let retrying: Int
    let runsToday: Int
    let dailyCap: Int
    let costTodayUsd: Double
    let lastRun: LastRun?
    let warnings: [String]
    let nightlyLast: String?
    let nightlyActions: [Action]
}

/// What `harness proposals --json` prints.
struct Proposals: Decodable, Equatable {
    struct Proposal: Decodable, Equatable {
        let repo: String
        let number: Int
        let title: String
        let kind: String
        let sessions: Int
        let url: String

        /// Where a click goes. `harness` already keeps only a pull request's own page (04 spec
        /// §4); the app still opens nothing but an https page on github.com.
        var link: URL? {
            guard let link = URL(string: url), link.scheme == "https", link.host == "github.com" else { return nil }
            return link
        }
    }
    struct Problem: Decodable, Equatable {
        let repo: String
        let detail: String
    }
    let proposals: [Proposal]
    let problems: [Problem]
    let note: String?
}

/// The only place the app runs a program. Everything it shows comes from `harness`.
enum Harness {
    struct Failed: Error, Equatable {
        let message: String
    }

    /// An app started from Finder or Login Items gets a short PATH with none of these on it.
    static let places = ["\(NSHomeDirectory())/.cargo/bin", "/opt/homebrew/bin", "/usr/local/bin"]

    static func binary(_ env: [String: String], isExecutable: (String) -> Bool) -> String? {
        if let set = env["HARNESS_BIN"] { return set }
        return places.map { "\($0)/harness" }.first(where: isExecutable)
    }

    static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        decoder.dateDecodingStrategy = .iso8601
        do {
            return try decoder.decode(type, from: data)
        } catch {
            throw Failed(message: "harness printed JSON this app does not understand. Rebuild both from the same commit.")
        }
    }

    /// How long a command may take before it is stopped. Only `proposals` goes to the network,
    /// and `harness` gives each `gh` call 120 s of its own.
    static func limit(for args: [String]) -> TimeInterval {
        args.first == "proposals" ? 150 : 20
    }

    /// Collects what a pipe carries as it arrives, so a child that fills one pipe is never left
    /// waiting while the app reads the other.
    private final class Drain: @unchecked Sendable {
        private var data = Data()
        private let lock = NSLock()
        private let ended = DispatchSemaphore(value: 0)
        private let handle: FileHandle

        init(_ pipe: Pipe) {
            handle = pipe.fileHandleForReading
            handle.readabilityHandler = { [self] handle in
                let chunk = handle.availableData
                if chunk.isEmpty {
                    handle.readabilityHandler = nil
                    ended.signal()
                } else {
                    lock.lock()
                    data.append(chunk)
                    lock.unlock()
                }
            }
        }

        /// Everything read so far. Called once the program has exited: the end of the pipe is
        /// waited for only briefly, because something the program started may hold it open
        /// long after.
        func all() -> Data {
            _ = ended.wait(timeout: .now() + Harness.pipeGrace)
            lock.lock()
            defer { lock.unlock() }
            return data
        }

        /// Stops reading, so a pipe that something still holds open is let go of.
        func stop() { handle.readabilityHandler = nil }
    }

    /// How long after a program exits its output is still waited for.
    static let pipeGrace: TimeInterval = 2

    static func run(
        _ args: [String],
        env: [String: String] = ProcessInfo.processInfo.environment,
        timeout: TimeInterval? = nil
    ) throws -> Data {
        var env = env
        let timeout = timeout ?? limit(for: args)
        let command = "harness \(args.joined(separator: " "))"
        guard let bin = binary(env, isExecutable: FileManager.default.isExecutableFile(atPath:)) else {
            throw Failed(message: "Could not find the harness command. Looked in \(places.joined(separator: ", ")).")
        }
        // `harness` runs `gh` by name, so it needs the same folders.
        env["PATH"] = (places + [env["PATH"] ?? "/usr/bin:/bin"]).joined(separator: ":")
        let process = Process()
        process.executableURL = URL(fileURLWithPath: bin)
        process.arguments = args
        process.environment = env
        let (out, err) = (Pipe(), Pipe())
        process.standardOutput = out
        process.standardError = err
        let exited = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in exited.signal() }
        do {
            try process.run()
        } catch {
            throw Failed(message: "Could not start \(bin): \(error.localizedDescription)")
        }
        let (printed, complaint) = (Drain(out), Drain(err))
        defer {
            printed.stop()
            complaint.stop()
        }
        guard exited.wait(timeout: .now() + timeout) == .success else {
            kill(process.processIdentifier, SIGKILL)
            // The pipes are not waited for: something `harness` started may still hold them.
            throw Failed(message: "\(command) did not finish in \(Int(timeout)) seconds, so it was stopped.")
        }
        guard process.terminationStatus == 0 else {
            let why = String(decoding: complaint.all().prefix(2000), as: UTF8.self)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failed(message: "\(command) failed: \(why)")
        }
        return printed.all()
    }

    static func load<T: Decodable & Sendable>(
        _ type: T.Type,
        _ args: [String],
        env: [String: String] = ProcessInfo.processInfo.environment
    ) async -> Result<T, Failed> {
        await Task.detached {
            do {
                return .success(try decode(type, from: try run(args, env: env)))
            } catch let failed as Failed {
                return .failure(failed)
            } catch {
                return .failure(Failed(message: error.localizedDescription))
            }
        }.value
    }
}

/// A day the CLI prints as `2026-12-07`, written the way the panel writes its other dates.
/// Anything else is shown as it came.
func spokenDay(_ day: String) -> String {
    let parts = day.split(separator: "-").compactMap { Int($0) }
    // The CLI's day is a Gregorian date, whatever calendar this Mac shows dates in.
    guard parts.count == 3,
        let date = Calendar(identifier: .gregorian).date(
            from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    else { return day }
    return date.formatted(date: .abbreviated, time: .omitted)
}
