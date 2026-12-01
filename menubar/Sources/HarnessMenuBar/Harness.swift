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
    let nightlyActions: [String]
}

/// What `harness proposals --json` prints.
struct Proposals: Decodable, Equatable {
    struct Proposal: Decodable, Equatable, Identifiable {
        let repo: String
        let number: Int
        let title: String
        let kind: String
        let sessions: Int
        let url: URL
        var id: URL { url }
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

    static func run(_ args: [String], env: [String: String] = ProcessInfo.processInfo.environment) throws -> Data {
        var env = env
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
        do {
            try process.run()
        } catch {
            throw Failed(message: "Could not start \(bin): \(error.localizedDescription)")
        }
        // stdout is read first: a `harness` error is a line or two, far below a pipe's buffer.
        let printed = out.fileHandleForReading.readDataToEndOfFile()
        let complaint = String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            let why = complaint.trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failed(message: "harness \(args.joined(separator: " ")) failed: \(why)")
        }
        return printed
    }

    static func load<T: Decodable & Sendable>(_ type: T.Type, _ args: [String]) async -> Result<T, Failed> {
        await Task.detached {
            do {
                return .success(try decode(type, from: try run(args)))
            } catch let failed as Failed {
                return .failure(failed)
            } catch {
                return .failure(Failed(message: error.localizedDescription))
            }
        }.value
    }
}
