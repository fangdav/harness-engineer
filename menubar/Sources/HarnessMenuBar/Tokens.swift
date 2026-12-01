import SwiftUI

/// Every colour, font and distance the app uses. Only system colours and text styles, so light
/// mode, dark mode, increased contrast and larger text follow the system with no second table.
enum Tokens {
    enum Colour {
        static let text = Color.primary
        static let quiet = Color.secondary
        static let warning = Color.orange
        static let failure = Color.red
    }
    enum TextStyle {
        static let heading = Font.headline
        static let body = Font.body
        static let detail = Font.caption
    }
    enum Space {
        static let tight: CGFloat = 4
        static let row: CGFloat = 8
        static let section: CGFloat = 12
        static let panelWidth: CGFloat = 360
        static let panelHeight: CGFloat = 600
    }
    /// How much of a line someone else wrote the panel shows, so the buttons stay on screen.
    enum Limit {
        static let proposals = 8
        static let lines = 3
    }
    enum Icon {
        static let ok = "checkmark.circle"
        static let paused = "pause.circle"
        static let failure = "exclamationmark.triangle.fill"
        static let unknown = "circle.dotted"
    }
}
