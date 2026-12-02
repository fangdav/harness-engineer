import SwiftUI

@MainActor
final class Model: ObservableObject {
    /// The newest answer to each call and when it came. nil until the first one.
    @Published private(set) var status: Result<Status, Harness.Failed>?
    @Published private(set) var statusAt: Date?
    @Published private(set) var proposals: Result<Proposals, Harness.Failed>?
    @Published private(set) var proposalsAt: Date?
    /// The last status that loaded. Pause and Resume are drawn from it, so they stay in place
    /// when a later call fails.
    @Published private(set) var lastGood: Status?
    /// Why the last Pause or Resume did not happen.
    @Published private(set) var actionFailed: String?
    /// Moves on every tick, so the icon can tell an old status from a fresh one.
    @Published private(set) var now = Date()

    private let env: [String: String]
    private var statusLoad: Task<Void, Never>?
    private var proposalsLoad: Task<Void, Never>?
    private var acting = false

    init(env: [String: String] = ProcessInfo.processInfo.environment) {
        self.env = env
    }

    /// One call in flight at a time: a second caller waits for it, so an older answer can never
    /// land on top of a newer one.
    func refreshStatus() async {
        if statusLoad == nil {
            statusLoad = Task {
                let got = await Harness.load(Status.self, ["status", "--json"], env: env)
                status = got
                statusAt = Date()
                if case .success(let s) = got { lastGood = s }
                statusLoad = nil
            }
        }
        await statusLoad?.value
    }

    func refreshProposals() async {
        if proposalsLoad == nil {
            proposalsLoad = Task {
                proposals = await Harness.load(Proposals.self, ["proposals", "--json"], env: env)
                proposalsAt = Date()
                proposalsLoad = nil
            }
        }
        await proposalsLoad?.value
    }

    /// Status on every tick; proposals on every 20th, because that call goes to GitHub. Neither
    /// is waited for here, so a slow GitHub never delays status or the clock.
    func keepFresh(every seconds: Double = 30) async {
        var tick = 0
        while !Task.isCancelled {
            now = Date()
            Task { await refreshStatus() }
            if tick % 20 == 0 { Task { await refreshProposals() } }
            tick += 1
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
        }
    }

    func setPaused(_ paused: Bool) async {
        guard !acting else { return }
        acting = true
        defer { acting = false }
        let (command, env) = (paused ? "pause" : "resume", env)
        let failed: Harness.Failed? = await Task.detached {
            do {
                _ = try Harness.run([command], env: env)
                return nil
            } catch {
                return (error as? Harness.Failed) ?? Harness.Failed(message: error.localizedDescription)
            }
        }.value
        actionFailed = failed?.message
        guard failed == nil else { return }
        // A load that started before the change would draw the old state.
        await statusLoad?.value
        await refreshStatus()
    }
}

/// What the menu bar shows without being opened: one icon, and how many proposals wait.
struct Glance: Equatable {
    /// Status is asked for every 30 s. One this old means the asking itself has stopped.
    static let staleAfter: TimeInterval = 120

    let icon: String
    let waiting: Int

    static func isStale(_ at: Date?, now: Date) -> Bool {
        at.map { now.timeIntervalSince($0) > staleAfter } ?? true
    }

    /// A failure shows from status alone, without waiting for GitHub to answer.
    init(
        status: Result<Status, Harness.Failed>?,
        statusAt: Date?,
        proposals: Result<Proposals, Harness.Failed>?,
        now: Date
    ) {
        waiting = (try? proposals?.get().proposals.count) ?? 0
        guard let status else {
            icon = Tokens.Icon.unknown
            return
        }
        guard case .success(let s) = status, !Glance.isStale(statusAt, now: now),
              s.daemon != .notRunning, s.lastRun?.ok != false, s.warnings.isEmpty
        else {
            icon = Tokens.Icon.failure
            return
        }
        switch proposals {
        case nil: icon = Tokens.Icon.unknown
        case .failure: icon = Tokens.Icon.failure
        case .success(let p): icon = !p.problems.isEmpty ? Tokens.Icon.failure : s.paused ? Tokens.Icon.paused : Tokens.Icon.ok
        }
    }

    /// For VoiceOver, which cannot see the icon.
    var spoken: String {
        switch icon {
        case Tokens.Icon.ok: "Harness: running"
        case Tokens.Icon.paused: "Harness: paused"
        case Tokens.Icon.failure: "Harness: needs attention"
        default: "Harness: checking"
        }
    }
}

/// How tall the report is when nothing limits it.
private struct ReportHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

struct Panel: View {
    @ObservedObject var model: Model
    @Environment(\.openURL) private var openURL
    @State private var reportHeight: CGFloat = 0

    var body: some View {
        VStack(alignment: .leading, spacing: Tokens.Space.section) {
            // A menu-bar window offers its content no room and takes what it asks for, so the
            // report asks for its own height, up to a limit. Past the limit it scrolls, and the
            // buttons never leave the panel.
            ScrollView {
                report.background(GeometryReader { size in
                    Color.clear.preference(key: ReportHeight.self, value: size.size.height)
                })
            }
            .frame(height: min(reportHeight, Tokens.Space.reportMax))
            .onPreferenceChange(ReportHeight.self) { reportHeight = $0 }
            Divider()
            HStack {
                if let s = model.lastGood {
                    Button(s.paused ? "Resume" : "Pause") {
                        Task { await model.setPaused(!s.paused) }
                    }
                }
                if let failed = model.actionFailed {
                    external(failed).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.failure)
                }
                Spacer()
                Button("Quit") { NSApplication.shared.terminate(nil) }
            }
        }
        .font(Tokens.TextStyle.body)
        .foregroundStyle(Tokens.Colour.text)
        .padding(Tokens.Space.section)
        .frame(width: Tokens.Space.panelWidth, alignment: .leading)
        .task { await model.refreshStatus() }
        .task { await model.refreshProposals() }
    }

    private var report: some View {
        VStack(alignment: .leading, spacing: Tokens.Space.section) {
            statusSection
            Divider()
            proposalsSection
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// A line someone else wrote: shown as it is, never read as markdown, and never taller than
    /// a few lines.
    private func external(_ text: String) -> some View {
        Text(verbatim: text).lineLimit(Tokens.Limit.lines).multilineTextAlignment(.leading)
    }

    private func asOf(_ at: Date?, stale: Bool = false) -> some View {
        let time = at?.formatted(date: .omitted, time: .shortened) ?? ""
        return Text(verbatim: stale ? "as of \(time), and not refreshed since" : "as of \(time)")
            .font(Tokens.TextStyle.detail)
            .foregroundStyle(stale ? Tokens.Colour.failure : Tokens.Colour.quiet)
    }

    @ViewBuilder private var statusSection: some View {
        switch model.status {
        case nil:
            Text("Checking…").foregroundStyle(Tokens.Colour.quiet)
        case .failure(let failed):
            external(failed.message).foregroundStyle(Tokens.Colour.failure)
            asOf(model.statusAt)
        case .success(let s):
            VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                switch s.daemon {
                case .running:
                    Text("Running").font(Tokens.TextStyle.heading)
                case .paused:
                    Text("Paused").font(Tokens.TextStyle.heading)
                    Text("No runs start until you resume. Sessions keep queuing.")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                case .notRunning:
                    Text("Not running").font(Tokens.TextStyle.heading).foregroundStyle(Tokens.Colour.failure)
                    Text("Run `harness setup` in a terminal to start it.")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.failure)
                }
                asOf(model.statusAt, stale: Glance.isStale(model.statusAt, now: model.now))
                Text(s.waiting == 0
                    ? "Queue: 0 waiting"
                    : "Queue: \(s.waiting) waiting (\(s.due) due now, \(s.retrying) retrying after a failure)")
                Text("Today: \(s.runsToday) of \(s.dailyCap) runs, reported cost $\(String(format: "%.2f", s.costTodayUsd))")
                if let last = s.lastRun {
                    external("Last run: \(last.at.formatted(date: .abbreviated, time: .shortened)), \(last.project), \(last.ok ? "ok" : "failed")")
                        .foregroundStyle(last.ok ? Tokens.Colour.text : Tokens.Colour.failure)
                    external(last.said).font(Tokens.TextStyle.detail)
                        .foregroundStyle(last.ok ? Tokens.Colour.quiet : Tokens.Colour.failure)
                }
                ForEach(Array(s.warnings.enumerated()), id: \.offset) { warning in
                    external(warning.element).foregroundStyle(Tokens.Colour.warning)
                }
                if s.nightlyLast != nil || !s.nightlyActions.isEmpty {
                    external(s.nightlyLast.map { "Nightly: last started by the daemon on \($0)" }
                        ?? "Nightly: not started by the daemon yet")
                    ForEach(Array(s.nightlyActions.enumerated()), id: \.offset) { action in
                        external(action.element).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                    }
                }
            }
        }
    }

    @ViewBuilder private var proposalsSection: some View {
        switch model.proposals {
        case nil:
            Text("Checking GitHub…").foregroundStyle(Tokens.Colour.quiet)
        case .failure(let failed):
            external(failed.message).foregroundStyle(Tokens.Colour.failure)
            asOf(model.proposalsAt)
        case .success(let p):
            VStack(alignment: .leading, spacing: Tokens.Space.row) {
                Text(p.proposals.isEmpty ? "No proposals waiting" : "Proposals waiting for review (\(p.proposals.count))")
                    .font(Tokens.TextStyle.heading)
                asOf(model.proposalsAt)
                ForEach(Array(p.proposals.prefix(Tokens.Limit.proposals).enumerated()), id: \.offset) { row in
                    let proposal = row.element
                    Button {
                        if let link = proposal.link { openURL(link) }
                    } label: {
                        VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                            external(proposal.sessions == 0
                                ? "\(proposal.repo) #\(proposal.number)"
                                : "Seen in \(proposal.sessions) sessions · \(proposal.repo) #\(proposal.number)")
                                .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                            external(proposal.title)
                            external(proposal.kind).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Open pull request \(proposal.number) of \(proposal.repo): \(proposal.title)")
                    .help("Open the pull request. Its page shows the evidence and how to undo it.")
                }
                if p.proposals.count > Tokens.Limit.proposals {
                    Text("and \(p.proposals.count - Tokens.Limit.proposals) more")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                if let note = p.note {
                    external(note).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                ForEach(Array(p.problems.enumerated()), id: \.offset) { row in
                    let problem = row.element
                    external(problem.repo.isEmpty ? problem.detail : "\(problem.repo): \(problem.detail)")
                        .foregroundStyle(Tokens.Colour.failure)
                }
            }
        }
    }
}

@main
struct HarnessMenuBarApp: App {
    @StateObject private var model = Model()

    var body: some Scene {
        MenuBarExtra {
            Panel(model: model)
        } label: {
            let glance = Glance(
                status: model.status, statusAt: model.statusAt, proposals: model.proposals, now: model.now)
            HStack(spacing: Tokens.Space.tight) {
                Image(systemName: glance.icon).accessibilityLabel(glance.spoken)
                if glance.waiting > 0 { Text("\(glance.waiting)") }
            }
            .task { await model.keepFresh() }
        }
        .menuBarExtraStyle(.window)
    }
}
