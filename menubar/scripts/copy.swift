// Right-clicks the panel line that starts with the given words, picks Copy, and says whether the
// clipboard then holds that whole line. The clipboard's earlier text is put back and never printed.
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
AXUIElementPerformAction(item, kAXPressAction as CFString)
Thread.sleep(forTimeInterval: 4)
guard let line = find(ax, { (attr($0, kAXRoleAttribute) as? String) == "AXStaticText" && said($0).hasPrefix(start) }) else { print("line not found"); exit(4) }
let whole = said(line)
let before = NSPasteboard.general.string(forType: .string)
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
