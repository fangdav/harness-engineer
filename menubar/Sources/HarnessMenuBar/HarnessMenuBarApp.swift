import SwiftUI

@MainActor
final class Model: ObservableObject {
    @Published var status: Result<Status, Harness.Failed>?
    @Published var proposals: Result<Proposals, Harness.Failed>?

    func refreshStatus() async {
        status = await Harness.load(Status.self, ["status", "--json"])
    }

    func refreshProposals() async {
        proposals = await Harness.load(Proposals.self, ["proposals", "--json"])
    }

    /// Status every 30 s; proposals every 10 minutes, because that call goes to GitHub.
    func keepFresh() async {
        var tick = 0
        while !Task.isCancelled {
            await refreshStatus()
            if tick % 20 == 0 { await refreshProposals() }
            tick += 1
            try? await Task.sleep(nanoseconds: 30_000_000_000)
        }
    }

    func setPaused(_ paused: Bool) async {
        let failed: Harness.Failed? = await Task.detached {
            do {
                _ = try Harness.run([paused ? "pause" : "resume"])
                return nil
            } catch {
                return (error as? Harness.Failed) ?? Harness.Failed(message: error.localizedDescription)
            }
        }.value
        if let failed {
            status = .failure(failed)
        } else {
            await refreshStatus()
        }
    }
}

/// What the menu bar shows without being opened: one icon, and how many proposals wait.
struct Glance: Equatable {
    let icon: String
    let waiting: Int

    init(status: Result<Status, Harness.Failed>?, proposals: Result<Proposals, Harness.Failed>?) {
        waiting = (try? proposals?.get().proposals.count) ?? 0
        guard let status, let proposals else {
            icon = Tokens.Icon.unknown
            return
        }
        guard case .success(let s) = status, case .success(let p) = proposals else {
            icon = Tokens.Icon.failure
            return
        }
        let failing = s.daemon == .notRunning || s.lastRun?.ok == false || !s.warnings.isEmpty || !p.problems.isEmpty
        icon = failing ? Tokens.Icon.failure : s.paused ? Tokens.Icon.paused : Tokens.Icon.ok
    }
}

struct Panel: View {
    @ObservedObject var model: Model
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: Tokens.Space.section) {
            statusSection
            Divider()
            proposalsSection
            Divider()
            HStack {
                if case .success(let s) = model.status {
                    Button(s.paused ? "Resume" : "Pause") {
                        Task { await model.setPaused(!s.paused) }
                    }
                }
                Spacer()
                Button("Quit") { NSApplication.shared.terminate(nil) }
            }
        }
        .font(Tokens.TextStyle.body)
        .foregroundStyle(Tokens.Colour.text)
        .padding(Tokens.Space.section)
        .frame(width: Tokens.Space.panelWidth, alignment: .leading)
        .task {
            await model.refreshStatus()
            await model.refreshProposals()
        }
    }

    @ViewBuilder private var statusSection: some View {
        switch model.status {
        case nil:
            Text("Checking…").foregroundStyle(Tokens.Colour.quiet)
        case .failure(let failed):
            Text(failed.message).foregroundStyle(Tokens.Colour.failure)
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
                Text(s.waiting == 0
                    ? "Queue: 0 waiting"
                    : "Queue: \(s.waiting) waiting (\(s.due) due now, \(s.retrying) retrying after a failure)")
                Text("Today: \(s.runsToday) of \(s.dailyCap) runs, reported cost $\(String(format: "%.2f", s.costTodayUsd))")
                if let last = s.lastRun {
                    Text("Last run: \(last.at.formatted(date: .abbreviated, time: .shortened)), \(last.project), \(last.ok ? "ok" : "failed")")
                        .foregroundStyle(last.ok ? Tokens.Colour.text : Tokens.Colour.failure)
                    Text(last.said).font(Tokens.TextStyle.detail)
                        .foregroundStyle(last.ok ? Tokens.Colour.quiet : Tokens.Colour.failure)
                }
                ForEach(s.warnings, id: \.self) { warning in
                    Text(warning).foregroundStyle(Tokens.Colour.warning)
                }
                if s.nightlyLast != nil || !s.nightlyActions.isEmpty {
                    Text(s.nightlyLast.map { "Nightly: last started by the daemon on \($0)" }
                        ?? "Nightly: not started by the daemon yet")
                    ForEach(Array(s.nightlyActions.enumerated()), id: \.offset) { action in
                        Text(action.element).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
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
            Text(failed.message).foregroundStyle(Tokens.Colour.failure)
        case .success(let p):
            VStack(alignment: .leading, spacing: Tokens.Space.row) {
                Text(p.proposals.isEmpty ? "No proposals waiting" : "Proposals waiting for review (\(p.proposals.count))")
                    .font(Tokens.TextStyle.heading)
                ForEach(p.proposals) { proposal in
                    Button {
                        openURL(proposal.url)
                    } label: {
                        VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                            Text(proposal.sessions == 0
                                ? "\(proposal.repo) #\(proposal.number)"
                                : "Seen in \(proposal.sessions) sessions · \(proposal.repo) #\(proposal.number)")
                                .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                            Text(proposal.title).multilineTextAlignment(.leading)
                            Text(proposal.kind).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("Open the pull request. Its page shows the evidence and how to undo it.")
                }
                if let note = p.note {
                    Text(note).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                ForEach(p.problems, id: \.repo) { problem in
                    Text(problem.repo.isEmpty ? problem.detail : "\(problem.repo): \(problem.detail)")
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
            let glance = Glance(status: model.status, proposals: model.proposals)
            HStack(spacing: Tokens.Space.tight) {
                Image(systemName: glance.icon)
                if glance.waiting > 0 { Text("\(glance.waiting)") }
            }
            .task { await model.keepFresh() }
        }
        .menuBarExtraStyle(.window)
    }
}
