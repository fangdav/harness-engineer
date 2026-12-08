// Opens the Harness menu-bar panel, saves a picture of that one window only (no other window is
// captured), prints what an assistive reader gets from it, then closes the panel.
// Usage: swift capture.swift <out.png> [press-disclosure]
import AppKit
import ApplicationServices

func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}
func text(_ e: AXUIElement, _ name: String) -> String { (attr(e, name) as? String) ?? "" }
func kids(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }

var unnamed = 0
var disclosure: AXUIElement?
func walk(_ e: AXUIElement, _ depth: Int) {
    let role = text(e, kAXRoleAttribute)
    let spoken = [text(e, kAXDescriptionAttribute), text(e, kAXTitleAttribute), text(e, kAXValueAttribute)]
        .filter { !$0.isEmpty }
    let name = spoken.joined(separator: " | ")
    if role == "AXDisclosureTriangle" { disclosure = e }
    if ["AXButton", "AXStaticText", "AXImage", "AXLink", "AXMenuBarItem", "AXDisclosureTriangle", "AXGroup", "AXProgressIndicator"].contains(role) {
        if role != "AXGroup" || !name.isEmpty {
            if name.isEmpty && role != "AXProgressIndicator" { unnamed += 1 }
            print(String(repeating: "  ", count: depth) + role + ": " + (name.isEmpty ? "(NO NAME)" : String(name.prefix(110))))
        }
    }
    // The arrows and track of a scroll bar are the system's own and have no names anywhere.
    if role == "AXScrollBar" { print(String(repeating: "  ", count: depth) + "AXScrollBar (system control, parts not listed)"); return }
    for k in kids(e) { walk(k, depth + 1) }
}

guard AXIsProcessTrusted() else { print("not trusted for accessibility"); exit(2) }
guard let app = NSWorkspace.shared.runningApplications.first(where: { $0.bundleURL?.lastPathComponent == "Harness.app" }) else {
    print("Harness.app is not running"); exit(3)
}
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "/dev/null"
let ax = AXUIElementCreateApplication(app.processIdentifier)
guard let bar = attr(ax, "AXExtrasMenuBar"), let item = kids(bar as! AXUIElement).first else {
    print("no menu-bar item"); exit(4)
}
print("menu-bar item:")
walk(item, 1)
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
var windows = (attr(ax, kAXWindowsAttribute) as? [AXUIElement]) ?? []
print("panel (\(windows.count) window):")
for w in windows { walk(w, 1) }
if CommandLine.arguments.count > 2, let d = disclosure {
    AXUIElementPerformAction(d, kAXPressAction as CFString)
    Thread.sleep(forTimeInterval: 1.0)
    print("after opening the extra lines:")
    windows = (attr(ax, kAXWindowsAttribute) as? [AXUIElement]) ?? []
    for w in windows { walk(w, 1) }
}
let info = (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? []
let mine = info.filter { ($0[kCGWindowOwnerPID as String] as? Int32) == app.processIdentifier }
    .filter { (($0[kCGWindowBounds as String] as? [String: CGFloat])?["Height"] ?? 0) > 100 }
if let id = mine.first?[kCGWindowNumber as String] as? Int {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    p.arguments = ["-x", "-o", "-l", String(id), out]
    try? p.run()
    p.waitUntilExit()
    print("saved window \(id): exit \(p.terminationStatus)")
    AXUIElementPerformAction(item, kAXPressAction as CFString)
    print("elements with no spoken name: \(unnamed)")
    exit(p.terminationStatus)
} else {
    // With the screen locked no window opens, and the walk above then proves nothing.
    print("no panel window found to capture")
    exit(5)
}
