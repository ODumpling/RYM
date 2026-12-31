import AppKit
import ApplicationServices

/// Dictates in a mode of the user. A file stands in for the language model: RYM waits for it and takes
/// what is in it, so the test decides when an answer comes. With `RYM_SCREENSHOTS`, takes pictures of
/// the overlay and of Settings.
func testFormatting(_ wav: URL, _ expected: String) throws {
    let prompt = "Write a short, friendly email."
    func launch(selected: String, answers: Bool) throws -> RYM {
        let rym = try RYM(.app, hears: wav)
        if answers { rym.answer = rym.folder.appending(path: "answer") }
        let mode: [String: Any] = ["id": "1", "name": "Email", "prompt": prompt, "examples": []]
        try JSONSerialization.data(withJSONObject: ["selected": selected, "custom": [mode]])
            .write(to: rym.folder.appending(path: "settings/modes.json"))
        return rym
    }
    let page = Page("formatting page")
    defer { page.window.close() }
    let mine: Contents = [[Entry(type: "public.utf8-plain-text", data: Data("keep me".utf8))]]

    // MARK: Without a language model

    let bare = try launch(selected: "1", answers: false)
    defer { bare.stop() }
    try page.focus()
    try bare.start()
    try page.focus()
    try hold(in: page) { pump(0.4) }
    try waitFor("the plain transcript") { page.text.string == expected }
    let bareOverlay = Overlay(pid: bare.process.processIdentifier)
    try waitFor("the notice") { bareOverlay.text.hasPrefix("Pasted without the mode") }
    try picture("without a language model", bare, .statusBar)
    try page.checkFocus("next to the notice")
    try check("nothing was formatted", bare.count("formatting") == 0)
    try bare.quit()
    print("PASS without a language model, a mode pastes the plain transcript and RYM says so")

    // MARK: With one

    let rym = try launch(selected: "1", answers: true)
    defer { rym.stop() }
    try rym.start()
    let app = App(rym)
    let overlay = Overlay(pid: rym.process.processIdentifier)
    let answer = rym.answer!
    func reply(_ text: String) throws { try Data(text.utf8).write(to: answer, options: .atomic) }
    func pressInMenu(_ name: String) throws {
        try app.press("the menu bar item") { app.tray }
        try app.press("\(name) in the menu") { app.tray.flatMap { find($0) { isNamed(name, $0) } } }
    }
    /// Dictates into an empty page, and returns while RYM waits for the answer.
    func dictate(in page: Page) throws {
        try? FileManager.default.removeItem(at: answer)
        page.text.string = ""
        writeClipboard(mine)
        try page.focus()
        try hold(in: page) { pump(0.4) }
        // Settings can be open too.
        try waitFor("the formatting") { overlay.text.contains("Formatting… Esc to cancel") }
    }
    func expectNothing(in page: Page, _ when: String) throws {
        // Longer than a paste needs to arrive.
        try pump(1.5) {
            try check("nothing is pasted \(when)", page.text.string == "")
            return false
        }
        try check("the clipboard was not used \(when)", readClipboard() == mine)
    }

    try dictate(in: page)
    try expectNothing(in: page, "during the formatting")
    try picture("formatting", rym, .statusBar)
    try page.checkFocus("during the formatting")
    try reply("Hi Bob,\n\nThanks!\n")
    try waitFor("the formatted text") { page.text.string == "Hi Bob,\n\nThanks!" }
    try waitFor("the overlay to go", timeout: 3) { overlay.frame == nil }
    try waitFor("the clipboard to be restored") { readClipboard() == mine }
    pump(1)
    try check("it was pasted once", page.text.string == "Hi Bob,\n\nThanks!")
    try pressInMenu("Copy Last Transcript")
    try waitFor("the transcript on the clipboard") {
        NSPasteboard.general.string(forType: .string) == expected
    }
    try check(
        "the history is off",
        !FileManager.default.fileExists(atPath: rym.folder.appending(path: "history.sqlite3").path))
    print("PASS the formatted text is pasted once, and the menu has the transcript with the history off")

    try dictate(in: page)
    try rym.logs("discarded") { tap(escape) }
    try waitFor("the offer") { overlay.text.hasPrefix("Formatting cancelled") }
    try reply("too late")
    try expectNothing(in: page, "after Escape")
    try picture("formatting cancelled", rym, .statusBar)
    try overlay.click("Copy")
    try waitFor("the transcript on the clipboard") {
        NSPasteboard.general.string(forType: .string) == expected
    }
    try page.checkFocus("after a click on Copy")
    print("PASS Escape ends the formatting, a late answer goes nowhere, and Copy has the transcript")

    let secret = Page("password", NSSecureTextField())
    defer { secret.window.close() }
    try dictate(in: page)
    pump(2)
    try secret.focus()
    try rym.logs("not pasted: the focus changed") { try reply("formatted") }
    try check("the password field is empty", (secret.view as! NSTextField).stringValue == "")
    try expectNothing(in: page, "after a change of focus")
    try waitFor("the offer") { overlay.text.hasPrefix("Not pasted") }
    try overlay.click("Copy")
    try waitFor("the formatted text on the clipboard") {
        NSPasteboard.general.string(forType: .string) == "formatted"
    }
    let closing = Page("closing page")
    try dictate(in: closing)
    closing.window.close()
    try page.focus()
    try rym.logs("not pasted: the focus changed") { try reply("formatted") }
    try expectNothing(in: page, "after the window closed")
    try waitFor("the offer") { overlay.text.hasPrefix("Not pasted") }
    try overlay.click("Dismiss")
    try dictate(in: page)
    try secret.focus()
    pump(1)
    try page.focus()
    try reply("formatted")
    try waitFor("the text after the focus came back") { page.text.string == "formatted" }
    try waitFor("the overlay to go", timeout: 3) { overlay.frame == nil }
    print("PASS seconds later, a text goes only to the field where the take began")

    try dictate(in: page)
    try rym.logs("error: The language model returned no text.") { try reply(" \n") }
    try waitFor("the offer") { overlay.text.hasPrefix("Could not format") }
    try expectNothing(in: page, "after a failure")
    try picture("could not format", rym, .statusBar)
    let clips = rym.count("s clip")
    // The first take gets no answer. The second is spoken meanwhile, and takes its turn.
    try dictate(in: page)
    let asked = Date()
    let begun = rym.count("formatting")
    try hold(in: page) { pump(0.4) }
    try waitFor("the formatting to stay in view") { rym.count("s clip") == clips + 2 }
    pump(0.3)
    try check("the overlay still offers Escape", overlay.text == "Formatting… Esc to cancel")
    try waitFor("the timeout", timeout: 40) { rym.count("error: The language model took too long.") == 1 }
    let waited = Date().timeIntervalSince(asked)
    try check("the timeout is about 30 s: \(waited)", (27...33).contains(waited))
    try waitFor("the second take") { rym.count("formatting") == begun + 1 }
    try expectNothing(in: page, "after the timeout")
    try reply("second")
    try waitFor("the second text") { page.text.string == "second" }
    for _ in 0..<2 {
        try waitFor("both offers") { overlay.text.hasPrefix("Could not format") }
        try overlay.click("Dismiss")
        pump(0.3)
    }
    try waitFor("no more offers") { overlay.frame == nil }
    print("PASS an empty answer and none at all paste nothing and offer the transcript; the next take works")

    // MARK: Both texts in the history

    try app.openSettings()
    try app.press("Save dictations") {
        app.window.flatMap { find($0) { string($0, kAXRoleAttribute) == kAXCheckBoxRole } }
    }
    try waitFor("the history to be on") {
        FileManager.default.fileExists(
            atPath: rym.folder.appending(path: "settings/history.json").path)
    }
    try dictate(in: page)
    try reply("written")
    try waitFor("the formatted text") { page.text.string == "written" }
    try app.openSettings()
    func copyTranscript() -> AXUIElement? {
        app.window.flatMap { find($0) { isNamed("Copy Transcript", $0) } }
    }
    try waitFor("the entry in Settings") { copyTranscript() != nil }
    try check("it shows the formatted text", texts(tree(app.window!)).contains("written"))
    AXUIElementPerformAction(copyTranscript()!, "AXScrollToVisible" as CFString)
    try picture("history", rym, .normal)
    print("PASS the history has the formatted text and offers the transcript")

    try pressInMenu("Plain")
    try? FileManager.default.removeItem(at: answer)
    let formatted = rym.count("formatting")
    page.text.string = ""
    try page.focus()
    try hold(in: page) { pump(0.4) }
    try waitFor("the plain transcript") { page.text.string == expected }
    try check("Plain asks for no formatting", rym.count("formatting") == formatted)
    try pressInMenu("Email")
    try dictate(in: page)
    let quitting = Date()
    try rym.quit()
    try check("RYM does not wait for the answer", Date().timeIntervalSince(quitting) < 3)
    try check("nothing was pasted", page.text.string == "")
    for secret in [expected, prompt, "Hi Bob", "written"] {
        try check("the log has none of the texts", !rym.log.contains(secret))
    }
    print("PASS Plain never formats, quitting ends the formatting, and the log has no text")
}

/// Saves a picture of RYM's own window at this level to the folder in `RYM_SCREENSHOTS`.
private func picture(_ name: String, _ rym: RYM, _ level: NSWindow.Level) throws {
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
