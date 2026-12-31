import AppKit
import ApplicationServices

/// Creates modes in Settings, switches them in the menu bar and in Settings, and looks for them after
/// a restart. With `RYM_SCREENSHOTS`, takes pictures of the Settings window.
func testModes(_ wav: URL, _ expected: String) throws {
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)
    let page = Page("modes page")
    defer { page.window.close() }

    func inSettings(_ role: String, _ name: String) -> AXUIElement? {
        app.window.flatMap {
            find($0) { string($0, kAXRoleAttribute) == role && isNamed(name, $0) }
        }
    }
    func click(_ name: String) throws {
        try app.press(name) { inSettings(kAXButtonRole, name) }
    }
    /// Pastes the text over what is in the field.
    func fill(_ role: String, _ name: String, _ text: String) throws {
        try waitFor("the focus in \(name)") {
            guard let field = inSettings(role, name) else { return false }
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            pump(0.05)
            return app.isInFront && attribute(field, kAXFocusedAttribute) as? Bool == true
        }
        writeClipboard([[Entry(type: NSPasteboard.PasteboardType.string.rawValue, data: Data(text.utf8))]])
        let command = key("Left Command")
        post(command, down: true)
        tap(Key(name: "A", code: 0), with: command.flags!)
        tap(Key(name: "V", code: 9), with: command.flags!)
        post(command, down: false)
        try waitFor("\(name) to have the text") {
            inSettings(role, name).flatMap { string($0, kAXValueAttribute) } == text
        }
    }
    func picture(_ name: String) throws {
        guard let folder = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"] else { return }
        let all = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as! [[CFString: Any]]
        let settings = all.first {
            $0[kCGWindowOwnerPID] as? pid_t == rym.process.processIdentifier
                && $0[kCGWindowLayer] as? Int == 0
        }
        guard let id = settings?[kCGWindowNumber] as? Int else { throw Failure("no Settings window") }
        pump(0.3)
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", "\(id)", "\(folder)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    // The menu bar item has no menu until that opened once.
    func menu() -> AXUIElement? { app.tray.flatMap { children($0).first } }
    func title(_ element: AXUIElement) -> String { string(element, kAXTitleAttribute) ?? "" }
    func openMenu() throws {
        try app.press("the menu bar item") { app.tray }
        try waitFor("the menu") { menu() != nil }
    }
    /// The menu item with the active mode, and then one for each mode.
    func items() -> [AXUIElement] {
        let active = menu().flatMap { find($0) { title($0).hasPrefix("Mode: ") } }
        return active.map { tree($0).filter { string($0, kAXRoleAttribute) == kAXMenuItemRole } } ?? []
    }
    func expect(_ active: String, _ names: [String], _ when: String) throws {
        var shown: [String] = []
        let expected = ["Mode: \(active)"] + names.map { $0 == active ? "✓ \($0)" : $0 }
        try waitFor("the menu to say \(expected) \(when), not \(shown)") {
            try openMenu()
            shown = items().map {
                (string($0, kAXMenuItemMarkCharAttribute) == nil ? "" : "✓ ") + title($0)
            }
            menu().map { _ = AXUIElementPerformAction($0, kAXCancelAction as CFString) }
            // macOS goes on listing the items of a closed menu.
            pump(0.3)
            return shown == expected
        }
    }
    func restart() throws {
        try rym.quit()
        try rym.start()
    }
    func dictate() throws {
        try page.focus()
        let before = page.text.string
        try hold(in: page) { pump(0.4) }
        try waitFor("the plain transcript") { page.text.string == before + expected }
    }

    try rym.start()
    try expect("Plain", ["Plain"], "at first")
    try app.openSettings()
    try click("New Mode")
    try fill(kAXTextFieldRole, "Name", "Q&A email")
    try fill(kAXTextAreaRole, "Instructions", "Write a short, friendly email.")
    try click("Add Example")
    try fill(kAXTextAreaRole, "You say", "tell bob the meeting moved to three")
    try fill(kAXTextAreaRole, "RYM writes", "Hi Bob,\n\nThe meeting is now at 3 pm.")
    try inSettings(kAXTextAreaRole, "RYM writes").map { field in
        AXUIElementPerformAction(field, "AXScrollToVisible" as CFString)
        try picture("modes-editor")
    }
    try click("Save")
    try expect("Plain", ["Plain", "Q&A email"], "after creating one")
    try click("Duplicate")
    try expect("Plain", ["Plain", "Q&A email", "Q&A email Copy"], "after duplicating it")

    try openMenu()
    try app.press("Q&A email in the menu") { items().first { title($0) == "Q&A email" } }
    let names = ["Plain", "Q&A email", "Q&A email Copy"]
    try expect("Q&A email", names, "after switching in the menu")
    try waitFor("Settings to show the switch") {
        inSettings(kAXRadioButtonRole, "Q&A email")
            .map { attribute($0, kAXValueAttribute) as? Int == 1 } ?? false
    }
    try inSettings(kAXRadioButtonRole, "Q&A email Copy").map { choice in
        AXUIElementPerformAction(choice, "AXScrollToVisible" as CFString)
        try picture("modes")
    }
    try dictate()
    try restart()
    try expect("Q&A email", names, "after a restart")
    try dictate()
    print("PASS created, duplicated and switched; the mode is there after a restart and pastes the plain transcript")

    try app.openSettings()
    try click("Edit")
    try fill(kAXTextFieldRole, "Name", "plain")
    try click("Save")
    try waitFor("the reason") {
        app.window.map { texts(tree($0)).contains("Another mode is named plain. Choose another name.") } ?? false
    }
    try fill(kAXTextFieldRole, "Name", "Letter")
    try click("Save")
    try expect("Letter", ["Plain", "Letter", "Q&A email Copy"], "after renaming it")
    print("PASS a taken name is refused; the active mode stays active under its new name")

    try click("Delete…")
    try click("Cancel")
    try expect("Letter", ["Plain", "Letter", "Q&A email Copy"], "after a cancelled delete")
    try click("Delete…")
    try click("Delete Mode")
    try expect("Plain", ["Plain", "Q&A email Copy"], "after deleting the active mode")
    try restart()
    try expect("Plain", ["Plain", "Q&A email Copy"], "after that and a restart")
    try dictate()
    print("PASS deleting the active mode returns to Plain, also after a restart")
    try rym.quit()
}
