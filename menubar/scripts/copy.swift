// Right-clicks the panel line that starts with the given words, picks Copy, and says whether the
// clipboard then holds that whole line. The clipboard's earlier text is put back and never printed;
// anything else it held (a picture, styled text) is lost, so do not run this over a clipboard
// that matters. Exits 1 when the clipboard does not hold the line.
import AppKit
import ApplicationServices
func attr(_ e: AXUIElement, _ n: String) -> AnyObject? { var v: AnyObject?; return AXUIElementCopyAttributeValue(e, n as CFString, &v) == .success ? v : nil }
func kids(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }
func find(_ e: AXUIElement, _ ok: (AXUIElement) -> Bool) -> AXUIElement? { if ok(e) { return e }; for k in kids(e) { if let f = find(k, ok) { return f } }; return nil }
func said(_ e: AXUIElement) -> String { (attr(e, kAXValueAttribute) as? String) ?? (attr(e, kAXDescriptionAttribute) as? String) ?? (attr(e, kAXTitleAttribute) as? String) ?? "" }
let start = CommandLine.arguments[1]
guard let app = NSWorkspace.shared.runningApplications.first(where: { $0.bundleURL?.lastPathComponent == "Harness.app" }) else { print("not running"); exit(3) }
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
guard let line = find(ax, { (attr($0, kAXRoleAttribute) as? String) == "AXStaticText" && said($0).hasPrefix(start) }) else { print("line not found"); exit(4) }
let whole = said(line)
let before = NSPasteboard.general.string(forType: .string)
// Emptied first, so that a line already on the clipboard cannot pass for a copy.
NSPasteboard.general.clearContents()
print("show menu:", AXUIElementPerformAction(line, "AXShowMenu" as CFString).rawValue)
Thread.sleep(forTimeInterval: 1.5)
if let copy = find(ax, { (attr($0, kAXRoleAttribute) as? String) == "AXMenuItem" && (attr($0, kAXTitleAttribute) as? String) == "Copy" }) {
    print("press Copy:", AXUIElementPerformAction(copy, kAXPressAction as CFString).rawValue)
} else { print("no Copy menu item") }
Thread.sleep(forTimeInterval: 1)
let got = NSPasteboard.general.string(forType: .string)
print("line is \(whole.count) characters; clipboard holds the whole line:", got == whole)
if let before { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(before, forType: .string) }
AXUIElementPerformAction(item, kAXPressAction as CFString)
exit(got == whole ? 0 : 1)
