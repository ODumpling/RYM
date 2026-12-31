import AppKit
import ApplicationServices

/// Adds, edits, disables and deletes words in Settings, and looks for them after a restart.
func testVocabulary(_ wav: URL) throws {
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)

    func field(_ id: String) -> AXUIElement? {
        app.window.flatMap { find($0) { string($0, "AXDOMIdentifier") == id } }
    }
    /// Replaces the text of a field with real key events, which go to RYM and to no other app.
    func fill(_ id: String, _ text: String) throws {
        let value = { field(id).flatMap { string($0, kAXValueAttribute) } }
        try waitFor("the field \(id)") { value() != nil }
        try waitFor("the focus in \(id)") {
            guard let field = field(id) else { return false }
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            return attribute(field, kAXFocusedAttribute) as? Bool == true
        }
        func type(_ code: CGKeyCode, _ characters: String?) {
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
                event.flags = []
                if let characters {
                    let units = Array(characters.utf16)
                    event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                }
                event.postToPid(rym.process.processIdentifier)
            }
        }
        for _ in value() ?? "" { type(51, nil) }
        for character in text { type(0, String(character)) }
        try waitFor("\(id) to be “\(text)”, not “\(value() ?? "")”") { value() == text }
    }
    func buttons(_ label: String) -> [AXUIElement] {
        app.window.map(tree)?.filter {
            string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(label, $0)
        } ?? []
    }
    /// All that Settings says. WebKit gives a sentence in several parts, with their spaces.
    func said() -> String {
        let parts = app.window.map { texts(tree($0)) } ?? []
        return parts.joined(separator: " ").split(separator: " ").joined(separator: " ")
    }
    func says(_ text: String) -> Bool { said().contains(text) }
    func add(_ written: String, hears spoken: String = "") throws {
        try fill("new-word-written", written)
        try fill("new-word-spoken", spoken)
        try app.press("Add") { buttons("Add").first }
    }
    func expect(_ written: String, _ when: String) throws {
        try fill("try-vocabulary", "")
        try fill("try-vocabulary", "Superbase, on github, by the way.")
        try waitFor("“\(written)” \(when), in: \(said())") { says("RYM writes: \(written)") }
    }
    func shoot(_ name: String) throws {
        guard let shots = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"] else { return }
        // The scroll to the section has no event to wait for.
        if let field = field("try-vocabulary") {
            AXUIElementPerformAction(field, "AXScrollToVisible" as CFString)
        }
        pump(0.5)
        let all = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]]
        let own = all?.first {
            $0[kCGWindowOwnerPID as String] as? pid_t == rym.process.processIdentifier
                && $0[kCGWindowLayer as String] as? Int == 0
        }
        guard let id = own?[kCGWindowNumber as String] as? Int else { return }
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", "\(id)", "\(shots)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    try rym.start()
    try app.openSettings()
    try add("GitHub")
    try waitFor("the first word") { buttons("Delete").count == 1 }
    try add("Supabase", hears: "superbase")
    try waitFor("the second word") { buttons("Delete").count == 2 }
    try add("BTW", hears: "by the way")
    try waitFor("the third word") { buttons("Delete").count == 3 }
    try expect("Supabase, on GitHub, BTW.", "after adding")
    try add("something else", hears: "BY-THE-WAY")
    try waitFor("the refusal of a duplicate") { says("“by the way” is already in the vocabulary.") }
    try check("no word was added", buttons("Delete").count == 3)
    try shoot("vocabulary")
    print("PASS a term and two replacements added and previewed, a duplicate refused")

    try app.press("Edit") { buttons("Edit").first }
    try fill("word-2-written", "by the by")
    try shoot("vocabulary-edit")
    try app.press("Save") { buttons("Save").first }
    try waitFor("the end of the edit") { buttons("Edit").count == 3 }
    try app.press("the switch of GitHub") {
        app.window.flatMap { window in
            tree(window).last { string($0, kAXRoleAttribute) == kAXCheckBoxRole && isNamed("GitHub Name or term", $0) }
        }
    }
    try expect("Supabase, on github, by the by.", "after an edit and a switch")
    try rym.quit()
    try rym.start()
    try app.openSettings()
    try expect("Supabase, on github, by the by.", "after a restart")
    print("PASS an edited and a disabled word are the same after a restart")

    try app.press("Delete") { buttons("Delete").first }
    try waitFor("a word to go") { buttons("Delete").count == 2 }
    try rym.quit()
    try rym.start()
    try app.openSettings()
    try expect("Supabase, on github, by the way.", "after deleting one and a restart")
    try check("the log has no word of the vocabulary", !rym.log.lowercased().contains("superbase"))
    print("PASS a deleted word stays away after a restart, and the log has no words")
    try rym.quit()
}
