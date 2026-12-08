import SwiftUI

/// Every colour, font, distance and icon the app uses. Only system colours and text styles, so
/// light mode, dark mode and increased contrast follow the system with no second table.
enum Tokens {
    enum Colour {
        static let text = Color.primary
        static let quiet = Color.secondary
        static let accent = Color.accentColor
        static let ok = Color.green
        static let warning = Color.orange
        static let failure = Color.red
        /// Behind a tile or a row. Made from the text colour, so it is dark on light and light
        /// on dark.
        static let fill = Color.primary.opacity(0.06)
        static let hover = Color.primary.opacity(0.12)
    }
    enum TextStyle {
        static let title = Font.title3.weight(.semibold)
        static let heading = Font.headline
        static let body = Font.body
        static let detail = Font.caption
        static let label = Font.caption2.weight(.medium)
        static let figure = Font.title3.weight(.medium).monospacedDigit()
    }
    enum Space {
        static let hair: CGFloat = 2
        static let tight: CGFloat = 4
        static let row: CGFloat = 8
        static let card: CGFloat = 10
        static let section: CGFloat = 12
        /// How wide every small picture beside a line is, so the lines start in one column.
        static let mark: CGFloat = 16
        static let indent: CGFloat = 24
        static let radius: CGFloat = 8
        static let panelWidth: CGFloat = 360
        static let reportMax: CGFloat = 520
    }
    /// How much of a line someone else wrote the panel shows, so the buttons stay on screen.
    enum Limit {
        static let proposals = 8
        static let lines = 3
        /// How far a figure may shrink to stay on one line of its tile.
        static let shrink: CGFloat = 0.7
    }
    enum Icon {
        static let ok = "checkmark.circle"
        static let paused = "pause.circle"
        static let failure = "exclamationmark.triangle.fill"
        static let unknown = "circle.dotted"
        static let running = "checkmark.circle.fill"
        static let pausedFill = "pause.circle.fill"
        static let runOk = "checkmark.circle.fill"
        static let runFailed = "xmark.octagon.fill"
        static let night = "moon.stars"
        static let open = "arrow.up.right"
        static let pause = "pause.fill"
        static let resume = "play.fill"
        /// The nightly lines that say something went wrong or was stopped.
        static let nightlyTrouble: Set<String> = ["failed", "refused", "merge stopped"]
        /// The nightly lines a person acts on, by the run's own word for them. Any other line
        /// is bookkeeping and sits behind one click.
        static let nightly = [
            "failed": "xmark.octagon.fill",
            "refused": "hand.raised.fill",
            "merge stopped": "hand.raised.fill",
            "effect": "arrow.left.arrow.right",
            "opened": "arrow.triangle.pull",
            "merged": "arrow.triangle.merge",
            "would open": "arrow.triangle.pull",
        ]
    }
}
