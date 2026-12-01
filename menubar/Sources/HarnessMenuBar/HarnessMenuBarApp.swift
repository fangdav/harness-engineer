import SwiftUI

@main
struct HarnessMenuBarApp: App {
    var body: some Scene {
        MenuBarExtra("Harness", systemImage: Tokens.Icon.unknown) { Text("Harness") }
    }
}
