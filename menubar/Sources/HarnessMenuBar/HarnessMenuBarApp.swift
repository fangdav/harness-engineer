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

    /// Something a running daemon reports that a person should look at.
    static func troubled(_ s: Status) -> Bool {
        s.lastRun?.ok == false || !s.warnings.isEmpty
            || s.nightlyActions.contains(where: \.isTrouble)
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
              s.daemon != .notRunning, !Glance.troubled(s)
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
    @State private var showsBookkeeping = false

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
            HStack(spacing: Tokens.Space.row) {
                if let s = model.lastGood {
                    Button {
                        Task { await model.setPaused(!s.paused) }
                    } label: {
                        Label(s.paused ? "Resume" : "Pause", systemImage: s.paused ? Tokens.Icon.resume : Tokens.Icon.pause)
                    }
                    .help(s.paused
                        ? "Start filing lessons from queued sessions again."
                        : "Stop starting runs. Sessions keep queuing, so nothing is lost.")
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

    /// `text` with each span between two backticks drawn as code, without the backticks. Nothing
    /// else in it is read as markdown. Text whose backticks do not pair up around something on
    /// one line is left as it is, so no backtick that carries meaning is hidden.
    static func codeSpans(_ text: String) -> AttributedString {
        let parts = text.split(separator: "`", omittingEmptySubsequences: false)
        let code = parts.enumerated().filter { $0.offset % 2 == 1 }.map(\.element)
        guard parts.count % 2 == 1, code.allSatisfy({ !$0.isEmpty && !$0.contains("\n") }) else {
            return AttributedString(text)
        }
        return parts.enumerated().reduce(into: AttributedString()) { line, part in
            var piece = AttributedString(String(part.element))
            if part.offset % 2 == 1 { piece.inlinePresentationIntent = .code }
            line += piece
        }
    }

    /// A line someone else wrote: never read as markdown, bar a command in backticks, and never
    /// taller than a few lines.
    private func external(_ text: String) -> some View {
        // Without the fixed height, a line beside a picture is cut to one line where three fit.
        // The whole of a line that was cut is in its tooltip, and a right-click copies it.
        Text(Self.codeSpans(text)).lineLimit(Tokens.Limit.lines).multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .help(text)
            .contextMenu {
                Button("Copy") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                }
            }
    }

    private func asOf(_ at: Date?, stale: Bool = false) -> some View {
        let time = at?.formatted(date: .omitted, time: .shortened) ?? ""
        return Text(verbatim: stale ? "as of \(time), and not refreshed since" : "as of \(time)")
            .font(Tokens.TextStyle.detail)
            .foregroundStyle(stale ? Tokens.Colour.failure : Tokens.Colour.quiet)
    }

    /// A picture beside words that already say the same thing, so VoiceOver skips it.
    private func mark(_ name: String, _ colour: Color) -> some View {
        Image(systemName: name).foregroundStyle(colour)
            .frame(width: Tokens.Space.mark).accessibilityHidden(true)
    }

    /// Something that went wrong, with the words someone else wrote for it.
    private func trouble(_ text: String, _ colour: Color = Tokens.Colour.failure) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
            mark(Tokens.Icon.failure, colour)
            external(text).foregroundStyle(colour)
        }
    }

    private func checking(_ text: String) -> some View {
        HStack(spacing: Tokens.Space.row) {
            ProgressView().controlSize(.small).accessibilityHidden(true)
            Text(text).foregroundStyle(Tokens.Colour.quiet)
        }
    }

    /// One number with the word for it above, and below it either what it counts or, for a
    /// number with a limit, how much of the limit is used.
    private func tile(_ name: String, _ figure: String, _ unit: String, share: Double? = nil) -> some View {
        VStack(alignment: .leading, spacing: Tokens.Space.tight) {
            Text(name).font(Tokens.TextStyle.label).foregroundStyle(Tokens.Colour.quiet)
            Text(verbatim: figure).font(Tokens.TextStyle.figure).lineLimit(1).minimumScaleFactor(Tokens.Limit.shrink)
            // The bar takes the room of the line it replaces, so the three tiles stay one height.
            Text(unit).font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                .opacity(share == nil ? 1 : 0)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlay {
                    if let share {
                        ProgressView(value: min(max(share, 0), 1))
                            .tint(share >= 1 ? Tokens.Colour.warning : Tokens.Colour.accent)
                    }
                }
        }
        .padding(Tokens.Space.card)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(Tokens.Colour.fill, in: RoundedRectangle(cornerRadius: Tokens.Space.radius))
        .accessibilityElement(children: .combine)
    }

    private func heading(_ s: Status) -> some View {
        let (icon, colour, title, more): (String, Color, String, String?) = switch s.daemon {
        // The menu-bar icon warns for these, so the heading does not answer it with a green tick.
        case .running where Glance.troubled(s): (
            Tokens.Icon.failure, Tokens.Colour.warning, "Running", "Something below needs a look.")
        case .running: (Tokens.Icon.running, Tokens.Colour.ok, "Running", nil)
        case .paused: (
            Tokens.Icon.pausedFill, Tokens.Colour.quiet, "Paused",
            "No runs start until you resume. Sessions keep queuing.")
        case .notRunning: (
            Tokens.Icon.failure, Tokens.Colour.failure, "Not running",
            "Run `harness setup` in a terminal to start it.")
        }
        return VStack(alignment: .leading, spacing: Tokens.Space.tight) {
            HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
                mark(icon, colour).font(Tokens.TextStyle.title)
                Text(title).font(Tokens.TextStyle.title)
                    .foregroundStyle(s.daemon == .notRunning ? Tokens.Colour.failure : Tokens.Colour.text)
                Spacer()
                asOf(model.statusAt, stale: Glance.isStale(model.statusAt, now: model.now))
            }
            if let more {
                // Our own words, so their `code` is drawn as code; outside text never is.
                Text(LocalizedStringKey(more)).font(Tokens.TextStyle.detail)
                    .foregroundStyle(s.daemon == .notRunning ? Tokens.Colour.failure : Tokens.Colour.quiet)
            }
        }
    }

    @ViewBuilder private var statusSection: some View {
        switch model.status {
        case nil:
            checking("Checking…")
        case .failure(let failed):
            trouble(failed.message)
            asOf(model.statusAt)
        case .success(let s):
            VStack(alignment: .leading, spacing: Tokens.Space.row) {
                heading(s)
                HStack(spacing: Tokens.Space.row) {
                    tile("Queue", "\(s.waiting)", "waiting")
                    tile(
                        "Runs today", "\(s.runsToday) of \(s.dailyCap)", "runs",
                        share: s.dailyCap > 0 ? Double(s.runsToday) / Double(s.dailyCap) : nil)
                    tile("Cost today", "$\(String(format: "%.2f", s.costTodayUsd))", "reported")
                }
                if s.waiting > 0 {
                    Text("\(s.due) due now, \(s.retrying) retrying after a failure")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                if let last = s.lastRun {
                    HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
                        mark(
                            last.ok ? Tokens.Icon.runOk : Tokens.Icon.runFailed,
                            last.ok ? Tokens.Colour.ok : Tokens.Colour.failure)
                        VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                            external("Last run: \(last.at.formatted(date: .abbreviated, time: .shortened)), \(last.project), \(last.ok ? "ok" : "failed")")
                                .foregroundStyle(last.ok ? Tokens.Colour.text : Tokens.Colour.failure)
                            external(last.said).font(Tokens.TextStyle.detail)
                                .foregroundStyle(last.ok ? Tokens.Colour.quiet : Tokens.Colour.failure)
                        }
                    }
                }
                ForEach(Array(s.warnings.enumerated()), id: \.offset) { warning in
                    trouble(warning.element, Tokens.Colour.warning)
                }
                if s.nightlyLast != nil || !s.nightlyActions.isEmpty {
                    nightly(s)
                }
            }
        }
    }

    /// What the last nightly run did. What a person acts on is always shown; the bookkeeping
    /// lines sit behind one click.
    private func nightly(_ s: Status) -> some View {
        let news = s.nightlyActions.filter { $0.level != "other" }
        let bookkeeping = s.nightlyActions.filter { $0.level == "other" }
        return VStack(alignment: .leading, spacing: Tokens.Space.tight) {
            HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
                mark(Tokens.Icon.night, Tokens.Colour.quiet)
                external(s.nightlyLast.map { "Nightly: last started by the daemon on \(spokenDay($0))" }
                    ?? "Nightly: not started by the daemon yet")
            }
            ForEach(Array(news.enumerated()), id: \.offset) { row in
                let action = row.element
                HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
                    mark(
                        Tokens.Icon.nightly[action.what] ?? Tokens.Icon.unknown,
                        action.isTrouble ? Tokens.Colour.failure : Tokens.Colour.quiet)
                    external("\(action.project) \(action.what): \(action.detail)")
                        .font(Tokens.TextStyle.detail)
                        .foregroundStyle(action.isTrouble ? Tokens.Colour.failure : Tokens.Colour.text)
                }
                .padding(.leading, Tokens.Space.indent)
            }
            if !bookkeeping.isEmpty {
                DisclosureGroup(isExpanded: $showsBookkeeping) {
                    VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                        ForEach(Array(bookkeeping.enumerated()), id: \.offset) { row in
                            external("\(row.element.project) \(row.element.what): \(row.element.detail)")
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, Tokens.Space.tight)
                } label: {
                    Text(bookkeeping.count == 1 ? "1 more line" : "\(bookkeeping.count) more lines")
                }
                .font(Tokens.TextStyle.detail)
                .foregroundStyle(Tokens.Colour.quiet)
                .padding(.leading, Tokens.Space.indent)
            }
        }
    }

    @ViewBuilder private var proposalsSection: some View {
        switch model.proposals {
        case nil:
            checking("Checking GitHub…")
        case .failure(let failed):
            trouble(failed.message)
            asOf(model.proposalsAt)
        case .success(let p):
            VStack(alignment: .leading, spacing: Tokens.Space.row) {
                HStack(alignment: .firstTextBaseline, spacing: Tokens.Space.row) {
                    // With a repo unread, an empty list does not mean nothing waits.
                    Text(!p.proposals.isEmpty ? "Proposals waiting for review (\(p.proposals.count))"
                        : p.problems.isEmpty ? "No proposals waiting" : "Proposals could not be checked")
                        .font(Tokens.TextStyle.heading)
                    Spacer()
                    asOf(model.proposalsAt)
                }
                if p.proposals.isEmpty && p.problems.isEmpty {
                    Text("Harness opens a pull request when the same friction comes back in several sessions.")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                }
                ForEach(Array(p.proposals.prefix(Tokens.Limit.proposals).enumerated()), id: \.offset) { row in
                    ProposalRow(proposal: row.element) { openURL($0) }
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
                    trouble(problem.repo.isEmpty ? problem.detail : "\(problem.repo): \(problem.detail)")
                }
            }
        }
    }
}

/// One pull request: why it was made, then what it does, in the order its own page uses.
private struct ProposalRow: View {
    let proposal: Proposals.Proposal
    let open: (URL) -> Void
    @State private var hovered = false

    var body: some View {
        Button {
            if let link = proposal.link { open(link) }
        } label: {
            HStack(alignment: .center, spacing: Tokens.Space.row) {
                VStack(alignment: .leading, spacing: Tokens.Space.tight) {
                    line(proposal.sessions == 0
                        ? "\(proposal.repo) #\(proposal.number)"
                        : "Seen in \(proposal.sessions) sessions · \(proposal.repo) #\(proposal.number)")
                        .font(Tokens.TextStyle.detail).foregroundStyle(Tokens.Colour.quiet)
                    line(proposal.title)
                    line(proposal.kind)
                        .font(Tokens.TextStyle.label)
                        .padding(.horizontal, Tokens.Space.row)
                        .padding(.vertical, Tokens.Space.hair)
                        .background(Tokens.Colour.fill, in: Capsule())
                        .foregroundStyle(Tokens.Colour.quiet)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: Tokens.Icon.open)
                    .foregroundStyle(hovered ? Tokens.Colour.accent : Tokens.Colour.quiet)
                    .accessibilityHidden(true)
            }
            .padding(Tokens.Space.card)
            .background(
                hovered ? Tokens.Colour.hover : Tokens.Colour.fill,
                in: RoundedRectangle(cornerRadius: Tokens.Space.radius))
            .contentShape(RoundedRectangle(cornerRadius: Tokens.Space.radius))
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel(
            "Open pull request \(proposal.number) of \(proposal.repo): \(proposal.title). \(proposal.kind)"
                + (proposal.sessions == 0 ? "" : ", seen in \(proposal.sessions) sessions"))
        .help("Open the pull request. Its page shows the evidence and how to undo it.")
    }

    private func line(_ text: String) -> some View {
        Text(verbatim: text).lineLimit(Tokens.Limit.lines).multilineTextAlignment(.leading)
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
                if glance.waiting > 0 {
                    Text("\(glance.waiting)").accessibilityLabel("\(glance.waiting) proposals waiting")
                }
            }
            .task { await model.keepFresh() }
        }
        .menuBarExtraStyle(.window)
    }
}
