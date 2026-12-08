// Opens the panel, presses the button whose name starts with the given words, waits, and prints
// the heading and the Pause or Resume button afterwards, and which app is then in front.
import AppKit
import ApplicationServices
func attr(_ e: AXUIElement, _ n: String) -> AnyObject? { var v: AnyObject?; return AXUIElementCopyAttributeValue(e, n as CFString, &v) == .success ? v : nil }
func kids(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }
func all(_ e: AXUIElement, _ role: String) -> [AXUIElement] { ((attr(e, kAXRoleAttribute) as? String) == role ? [e] : []) + kids(e).flatMap { all($0, role) } }
func said(_ e: AXUIElement) -> String { [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap { attr(e, $0) as? String }.first { !$0.isEmpty } ?? "" }
let app = NSWorkspace.shared.runningApplications.first { $0.bundleURL?.lastPathComponent == "Harness.app" }!
let ax = AXUIElementCreateApplication(app.processIdentifier)
let item = kids(attr(ax, "AXExtrasMenuBar") as! AXUIElement).first!
// Pressing the item toggles the panel, so it is pressed only while no panel is on screen. The
// app keeps listing a closed panel as a window, so the screen's own list is asked, after a
// pause that lets a panel that is still closing finish.
func shown() -> Bool {
    ((CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? []).contains {
        ($0[kCGWindowOwnerPID as String] as? Int32) == app.processIdentifier
            && (($0[kCGWindowBounds as String] as? [String: CGFloat])?["Height"] ?? 0) > 100
    }
}
Thread.sleep(forTimeInterval: 2)
for _ in 0..<3 where !shown() {
    AXUIElementPerformAction(item, kAXPressAction as CFString)
    Thread.sleep(forTimeInterval: 4)
}
let windows = (attr(ax, kAXWindowsAttribute) as? [AXUIElement]) ?? []
guard let w = windows.first, let b = all(w, "AXButton").first(where: { said($0).hasPrefix(CommandLine.arguments[1]) }) else { print("button not found"); exit(4) }
AXUIElementPerformAction(b, kAXPressAction as CFString)
Thread.sleep(forTimeInterval: 4)
let after = (attr(ax, kAXWindowsAttribute) as? [AXUIElement])?.first ?? w
print("heading:", all(after, "AXStaticText").first.map(said) ?? "", "| buttons:", all(after, "AXButton").map(said).filter { $0 == "Pause" || $0 == "Resume" })
print("menu-bar item:", said(item))
print("app in front:", NSWorkspace.shared.frontmostApplication?.localizedName ?? "none")
AXUIElementPerformAction(item, kAXPressAction as CFString)
