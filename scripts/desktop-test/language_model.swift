import AppKit
import ApplicationServices

/// The language model of the tests, or `nil` if it is not on this Mac.
let languageModel: URL? = {
    let variable = ProcessInfo.processInfo.environment["RYM_LANGUAGE_MODEL"]
    let model = variable.map { URL(filePath: $0) }
        ?? URL.homeDirectory.appending(path: ".cache/rym-test-models/gemma-4-E2B_q4_0-it.gguf")
    return FileManager.default.fileExists(atPath: model.path) ? model : nil
}()

/// Loads a language model in Settings, then says “make this shorter” about a selected paragraph, also
/// while the model is missing, killed or cancelled. Its process must not outlive that, or RYM. Saves
/// pictures to the folder in `RYM_SCREENSHOTS`.
func testLanguageModel() throws {
    guard let model = languageModel else { return print("SKIP language-model: the model is not on this Mac") }

    let wav = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString).wav")
    defer { try? FileManager.default.removeItem(at: wav) }
    let say = Process()
    say.executableURL = URL(filePath: "/usr/bin/say")
    say.arguments = ["-o", wav.path, "--data-format=LEI16@16000", "Make this shorter."]
    try say.run()
    say.waitUntilExit()

    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let mode: [String: Any] = [
        "id": "1", "name": "Edit", "prompt": "Fix punctuation and capitals.", "examples": [],
        "context": ["selected_text": "local", "clipboard": "off"], "model": "local",
    ]
    try JSONSerialization.data(withJSONObject: ["selected": "1", "custom": [mode]])
        .write(to: rym.folder.appending(path: "settings/modes.json"))
    let app = App(rym)
    let settings = rym.folder.appending(path: "settings/language-model.json")
    func choose(_ path: String) throws { try JSONEncoder().encode(["path": path]).write(to: settings) }

    /// The helpers that this RYM started.
    func helpers() throws -> [pid_t] {
        let list = Process(), output = Pipe()
        list.executableURL = URL(filePath: "/usr/bin/pgrep")
        list.arguments = ["-P", "\(rym.pid)", "-x", "rym-language-model"]
        list.standardOutput = output
        try list.run()
        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        return text.split(separator: "\n").compactMap { pid_t($0) }
    }
    func button(_ label: String) -> AXUIElement? {
        app.window.flatMap { find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(label, $0) } }
    }
    func waitForText(_ text: String) throws {
        try waitFor("Settings to say \(text)", timeout: 60) {
            app.window.map { texts(tree($0)).contains { $0.contains(text) } } ?? false
        }
    }
    func shot(_ name: String) throws {
        guard let shots = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"] else { return }
        let list = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]]
        let window = list?.first {
            $0[kCGWindowOwnerPID as String] as? pid_t == rym.pid
                && $0[kCGWindowLayer as String] as? Int == 0
        }
        guard let id = window?[kCGWindowNumber as String] as? Int else { return }
        // The section can be below the part of the window that shows.
        for text in app.window.map(tree) ?? [] where string(text, kAXValueAttribute) == "Language model" {
            AXUIElementPerformAction(text, "AXScrollToVisible" as CFString)
        }
        pump(0.5)
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", "\(id)", "\(shots)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    let paragraph = """
        Hi everyone, I just wanted to reach out and let you all know that, after quite a lot of \
        discussion with the team, we have decided that the weekly planning meeting is going to be \
        moved from Tuesday to Thursday, starting next week. The room stays the same.
        """
    let page = Page("language model page")
    defer { page.window.close() }
    var overlay: Overlay { Overlay(pid: rym.pid) }
    /// Dictates with the paragraph selected, and returns when the model has its turn.
    func dictate() throws {
        try page.focus()
        page.text.string = "Before. \(paragraph) After."
        page.text.setSelectedRange(NSRange(location: 8, length: paragraph.utf16.count))
        try hold(in: page) { pump(0.4) }
        try waitFor("the formatting") { overlay.text.contains("Formatting… Esc to cancel") }
    }
    func expectOffer(_ title: String, _ reason: String) throws {
        try waitFor("the overlay to say \(title): \(reason), not \(overlay.text)") {
            overlay.text.hasPrefix(title) && overlay.text.contains(reason)
        }
        pump(1)
        try check("the paragraph is unchanged", page.text.string == "Before. \(paragraph) After.")
        try overlay.click("Copy")
        try waitFor("the transcript on the clipboard") {
            NSPasteboard.general.string(forType: .string)?.lowercased().hasPrefix("make this short") == true
        }
    }

    // MARK: Settings

    try choose("/nowhere/missing.gguf")
    try rym.start()
    try app.openSettings()
    try app.press("Load") { button("Load") }
    try waitForText("the file is missing")
    try shot("missing")
    try check("no helper is left after a failure", try helpers().isEmpty)
    try page.focus()
    page.text.string = "Before. \(paragraph) After."
    page.text.setSelectedRange(NSRange(location: 8, length: paragraph.utf16.count))
    try hold(in: page) { pump(0.4) }
    try expectOffer("Could not format", "RYM cannot use missing.gguf: the file is missing.")
    print("PASS without the model file, RYM pastes nothing, says why and offers the transcript")

    try choose(model.path)
    try app.press("Load") { button("Load") }
    try waitForText("Loaded.")
    try shot("loaded")
    try check("one helper runs", try helpers().count == 1)
    try app.openSettings()
    try app.click("New Mode")
    try app.fill(kAXTextFieldRole, "Name", "Letter")
    guard let choice = app.inSettings(kAXPopUpButtonRole, "Language model") else {
        throw Failure("no choice of the language model")
    }
    try check("a new mode uses this model", string(choice, kAXValueAttribute) == "On this Mac")
    AXUIElementPerformAction(choice, "AXScrollToVisible" as CFString)
    try picture("mode with a language model", rym, .normal)
    try app.click("Save")
    try waitFor("the mode to be saved") {
        let file = try Data(contentsOf: rym.folder.appending(path: "settings/modes.json"))
        let saved = try JSONSerialization.jsonObject(with: file) as? [String: Any]
        return (saved?["custom"] as? [[String: Any]])?.last?["model"] as? String == "local"
    }
    print("PASS a new mode uses the language model on this Mac once there is one")

    try app.press("Unload") { button("Unload") }
    try waitForText("Not loaded.")
    try waitFor("the helper to end") { try helpers().isEmpty }
    print("PASS Settings shows a missing model, and loads and unloads one")

    // MARK: Dictations

    try dictate()
    try waitFor("the helper") { try !helpers().isEmpty }
    try check("the model still loads", app.window.map { texts(tree($0)).contains("Loading…") } ?? false)
    let escaped = Date()
    try rym.logs("discarded") { tap(escape) }
    try waitFor("the offer") { overlay.text.hasPrefix("Formatting cancelled") }
    let wait = Date().timeIntervalSince(escaped)
    try check("Escape took \(wait) s", wait < 1)
    try waitFor("the helper to end", timeout: 3) { try helpers().isEmpty }
    try expectOffer("Formatting cancelled", "RYM pasted nothing.")
    print("PASS Escape ends a dictation at once while the model loads, and the loading too")

    try dictate()
    try waitFor("the helper") { try !helpers().isEmpty }
    kill(try helpers()[0], SIGKILL)
    try expectOffer("Could not format", "The language model stopped unexpectedly.")
    print("PASS after its process was killed, RYM goes on and offers the transcript")

    try dictate()
    try picture("language model", rym, .statusBar)
    try waitFor("the answer in place of the selection, not \(overlay.text)", timeout: 60) {
        page.text.string != "Before. \(paragraph) After."
    }
    let text = page.text.string
    print("RYM wrote: \(text)")
    try check("only the selection is replaced", text.hasPrefix("Before. ") && text.hasSuffix(" After."))
    try check("it is shorter", text.utf8.count < paragraph.utf8.count)
    try check("it is about the same", text.contains("Tuesday") && text.contains("Thursday"))
    for word in ["planning", "Thursday", "shorter"] {
        try check("the log has no text", !rym.log.contains(word))
    }
    print("PASS “make this shorter” replaces the selected paragraph with a shorter one")

    let helper = try helpers()[0]
    try rym.quit()
    try waitFor("the helper to end with RYM") { kill(helper, 0) != 0 }
    print("PASS the helper ends with RYM")
}
