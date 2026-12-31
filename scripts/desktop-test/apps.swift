import AppKit
import ApplicationServices

/// Gives TextEdit a mode in Settings and dictates there, in an app without a bundle identifier (this
/// one) and in RYM itself. The overlay and the menu bar must name the right mode each time, and only a
/// take in the mode of the user gets the text of the file that stands in for the language model. With
/// `RYM_SCREENSHOTS`, takes pictures of both windows of RYM.
func testApps(_ wav: URL, _ expected: String) throws {
    try check(
        "TextEdit is not running; quit it first",
        NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit").isEmpty)
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)
    let page = Page("apps page")
    defer { page.window.close() }
    let file = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString).txt")
    try Data().write(to: file)
    var opened: Document?
    defer {
        if let document = opened {
            do {
                try document.close()
                document.app.terminate()
                try waitFor("TextEdit to quit") { document.app.isTerminated }
            } catch {
                leftovers.append("\(error), in \(file.path)")
            }
        }
        try? FileManager.default.removeItem(at: file)
    }

    let modes: [String: Any] = [
        "selected": "plain",
        "custom": ["Email", "Notes"].map { ["id": $0.lowercased(), "name": $0, "model": "local"] },
    ]
    try JSONSerialization.data(withJSONObject: modes)
        .write(to: rym.folder.appending(path: "settings/modes.json"))
    let formatted = "Hi Bob,\n\nThanks!"
    rym.answer = rym.folder.appending(path: "answer")
    try Data(formatted.utf8).write(to: rym.answer!)
    try rym.start()
    // It has another process after a restart.
    var overlay: Overlay { Overlay(pid: rym.process.processIdentifier) }

    func menuBar(_ mode: String, _ when: String) throws {
        try waitFor("the menu bar to say \(mode) \(when), not \(app.tray.map(title) ?? "nothing")") {
            app.tray.map(title) == mode
        }
    }
    func overlayNames(_ mode: String, _ when: String) throws {
        try waitFor("the overlay to name \(mode) \(when), not: \(overlay.text)", timeout: 3) {
            overlay.text.hasPrefix("Recording \(mode) 0:")
        }
    }
    func dictate(_ mode: String, in target: Target, _ when: String) throws {
        try hold(in: target) {
            let held = Date()
            try overlayNames(mode, when)
            try waitFor("the minimum hold") { Date().timeIntervalSince(held) > 0.4 }
        }
    }

    try page.focus()
    try menuBar("Plain", "in an app without a bundle identifier")
    try rym.logs("release->pasted") {
        try dictate("Plain", in: page, "in an app without a bundle identifier")
        try waitFor("its text") { page.text.string == expected }
    }
    print("PASS an unknown app gets the default mode and the plain transcript")

    try app.openSettings()
    try app.click("Add App…")
    try waitFor("the file dialog") {
        app.window.map { children($0).contains { string($0, kAXRoleAttribute) == kAXSheetRole } } ?? false
    }
    /// Lets the dialog react. macOS runs parts of it in a process of its own, which can then have the
    /// keyboard.
    func settle() {
        pump(0.7)
        let owner = keyboardOwner()
        var path = [CChar](repeating: 0, count: Int(4 * MAXPATHLEN))
        proc_pidpath(owner, &path, UInt32(path.count))
        if String(cString: path).contains("openAndSavePanelService") { ours.insert(owner) }
    }
    settle()
    let (command, enter) = (key("Left Command"), Key(name: "Return", code: 36))
    let held = command.flags! | shift.flags!
    post(command, down: true)
    post(shift, down: true, with: command.flags!)
    tap(Key(name: "G", code: 5), with: held)
    post(shift, down: false, with: command.flags!)
    post(command, down: false)
    settle()
    app.paste("/System/Applications/TextEdit.app")
    settle()
    tap(enter)
    settle()
    tap(enter)
    try waitFor("TextEdit in Settings") { app.row("TextEdit") != nil }
    func popup() -> AXUIElement? { app.inSettings(kAXPopUpButtonRole, "Mode for TextEdit") }
    func popupSays(_ mode: String) throws {
        try waitFor("the mode \(mode) for TextEdit, not \(popup().flatMap { string($0, kAXValueAttribute) } ?? "none")") {
            popup().flatMap { string($0, kAXValueAttribute) } == mode
        }
    }
    try popupSays("Plain")
    try app.press("the modes for TextEdit") { popup() }
    pump(0.5)
    tap(Key(name: "E", code: 14))
    pump(0.2)
    tap(enter)
    try popupSays("Email")
    if let popup = popup() {
        AXUIElementPerformAction(popup, "AXScrollToVisible" as CFString)
        try picture("apps", rym, .normal)
    }
    print("PASS an app is picked in Settings and gets a mode")

    try menuBar("Plain", "in RYM's own Settings")
    try check("Settings has the keyboard", app.isInFront && keyboardOwner() == rym.process.processIdentifier)
    try rym.logs("discarded") {
        post(rightOption, down: true)
        defer { post(rightOption, down: false) }
        try overlayNames("Plain", "in RYM's own Settings")
        tap(shift, with: rightOption.flags!)
    }
    print("PASS RYM's own Settings gets the default mode")

    let document = try Document(url: file)
    opened = document
    try waitFor("the document to be focused") { document.hasKeyboard }
    try menuBar("Email", "in TextEdit")
    try hold(in: document) {
        let held = Date()
        try overlayNames("Email", "in TextEdit")
        try picture("apps-overlay", rym, .statusBar)
        try waitFor("the minimum hold") { Date().timeIntervalSince(held) > 0.4 }
    }
    var text = formatted
    try waitFor("the formatted text in TextEdit") { try document.text() == text }
    try rym.logs("not pasted: the focus changed") {
        try dictate("Email", in: document, "in TextEdit")
        // While that take is transcribed.
        try page.focus()
        try menuBar("Plain", "after a change of focus")
    }
    try check("the page did not get the text", page.text.string == expected)
    try document.focus()
    try check("TextEdit did not get it either", try document.text() == text)
    try check("only the takes in Email were formatted", rym.count("transcript->formatted") == 2)
    print("PASS TextEdit gets its mode and the formatted text, and a take is not pasted after a change of focus")

    // Like Spotlight, it has the keyboard while another app stays in front.
    let panel = NSPanel(
        contentRect: NSRect(x: 200, y: 200, width: 300, height: 100),
        styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.isReleasedWhenClosed = false
    panel.contentView = Quiet()
    panel.orderFrontRegardless()
    panel.makeKey()
    try waitFor("the panel to have the keyboard; \(whoHasTheKeyboard)") { keyboardOwner() == getpid() }
    try check(
        "TextEdit stays in front",
        NSWorkspace.shared.frontmostApplication == document.app)
    try rym.logs("discarded") {
        post(rightOption, down: true)
        defer { post(rightOption, down: false) }
        try overlayNames("Plain", "in a panel of an app that is not in front")
        tap(shift, with: rightOption.flags!)
    }
    panel.close()
    try document.focus()
    print("PASS a panel of another app over TextEdit gets the mode of its own app")

    try app.openMenu()
    try app.press("Plain in the menu for the next dictation") {
        app.menu()
            .flatMap { find($0) { title($0) == "Next Dictation: Email" } }
            .flatMap { find($0) { title($0) == "Plain" } }
    }
    try menuBar("Plain", "after choosing it for the next dictation")
    try document.focus()
    try rym.logs("discarded") {
        try hold(in: document) {
            try overlayNames("Plain", "in the first take after that")
            tap(shift, with: rightOption.flags!)
        }
    }
    try menuBar("Plain", "after a cancelled take")
    try dictate("Plain", in: document, "after a cancelled take")
    text += expected
    try waitFor("the plain text in TextEdit") { try document.text() == text }
    try menuBar("Email", "after one dictation")
    print("PASS Plain for the next dictation wins once, and a cancelled take keeps it")

    try app.openSettings()
    try app.press("TextEdit in Settings") { app.inSettings(kAXCheckBoxRole, "TextEdit") }
    try document.focus()
    try menuBar("Plain", "while the rule is off")
    try app.openSettings()
    try app.press("TextEdit in Settings") { app.inSettings(kAXCheckBoxRole, "TextEdit") }
    try document.focus()
    try menuBar("Email", "when the rule is on again")
    try app.openSettings()
    // The first mode is Email.
    try app.click("Delete…")
    try app.click("Delete Mode")
    try popupSays("Deleted mode")
    try rym.quit()
    try rym.start()
    try document.focus()
    try menuBar("Plain", "after its mode was deleted and a restart")
    try dictate("Plain", in: document, "after its mode was deleted")
    text += expected
    try waitFor("the last text in TextEdit") { try document.text() == text }
    try check("nothing was formatted after the restart", rym.count("transcript->formatted") == 0)
    try app.openSettings()
    try popupSays("Deleted mode")
    try picture("apps-deleted-mode", rym, .normal)
    try app.click("Remove")
    try waitFor("the rule to go") { app.row("TextEdit") == nil }
    print("PASS a rule that is off, removed or has lost its mode leaves the default")
    try rym.quit()
}
