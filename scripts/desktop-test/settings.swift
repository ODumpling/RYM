import AppKit
import ApplicationServices

func title(_ element: AXUIElement) -> String { string(element, kAXTitleAttribute) ?? "" }

/// Settings and the menu bar, as a screen reader uses them.
extension App {
    func inSettings(_ role: String, _ name: String) -> AXUIElement? {
        window.flatMap {
            find($0) { string($0, kAXRoleAttribute) == role && isNamed(name, $0) }
        }
    }

    func click(_ name: String) throws {
        try press(name) { inSettings(kAXButtonRole, name) }
    }

    /// Pastes the text over what is in the field.
    func fill(_ role: String, _ name: String, _ text: String) throws {
        try waitFor("the focus in \(name)") {
            guard let field = inSettings(role, name) else { return false }
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            pump(0.05)
            return isInFront && attribute(field, kAXFocusedAttribute) as? Bool == true
        }
        paste(text)
        try waitFor("\(name) to have the text") {
            inSettings(role, name).flatMap { string($0, kAXValueAttribute) } == text
        }
    }

    /// Replaces the text in the field that has the keyboard.
    func paste(_ text: String) {
        writeClipboard([[Entry(type: NSPasteboard.PasteboardType.string.rawValue, data: Data(text.utf8))]])
        let command = key("Left Command")
        post(command, down: true)
        tap(Key(name: "A", code: 0), with: command.flags!)
        tap(Key(name: "V", code: 9), with: command.flags!)
        post(command, down: false)
    }

    // The menu bar item has no menu until that opened once.
    func menu() -> AXUIElement? { tray.flatMap { children($0).first } }

    func openMenu() throws {
        try press("the menu bar item") { tray }
        try waitFor("the menu") { menu() != nil }
    }

    func setDefault(_ mode: String) throws {
        try openMenu()
        try press("\(mode) as the default mode") {
            menu()
                .flatMap { find($0) { title($0).hasPrefix("Default Mode: ") } }
                .flatMap { find($0) { title($0) == mode } }
        }
    }
}

/// Saves a picture of RYM's own window at this level to the folder in `RYM_SCREENSHOTS`.
func picture(_ name: String, _ rym: RYM, _ level: NSWindow.Level) throws {
    guard let folder = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"] else { return }
    let all = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as! [[CFString: Any]]
    let window = all.first {
        // The menu bar item has the same level as the overlay, but is narrow.
        $0[kCGWindowOwnerPID] as? pid_t == rym.process.processIdentifier
            && $0[kCGWindowLayer] as? Int == level.rawValue
            && ($0[kCGWindowBounds] as? [String: Double])?["Width"] ?? 0 > 80
    }
    guard let id = window?[kCGWindowNumber] as? Int else { throw Failure("no window for \(name)") }
    pump(0.3)
    let capture = Process()
    capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
    capture.arguments = ["-x", "-o", "-l", "\(id)", "\(folder)/\(name).png"]
    try capture.run()
    while capture.isRunning { pump(0.01) }
}
