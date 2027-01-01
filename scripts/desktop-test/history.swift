import AppKit
import ApplicationServices

/// Saves dictations, deletes them in Settings, and looks for them after a restart, in Settings and in
/// the files.
func testHistory(_ wav: URL, _ expected: String) throws {
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)
    let page = Page("history page")
    defer { page.window.close() }

    func file(_ name: String) -> URL { rym.folder.appending(path: name) }
    func filesHave(_ word: String) throws -> Bool {
        let names = try FileManager.default.contentsOfDirectory(atPath: rym.folder.path)
        return try names.filter { $0.hasPrefix("history.sqlite3") }.contains {
            // The search index has the words in lower case.
            String(decoding: try Data(contentsOf: file($0)), as: UTF8.self).lowercased().contains(word)
        }
    }
    let words = expected.lowercased().components(separatedBy: .letters.inverted)
    let word = words.max { $0.count < $1.count }!

    func buttons(_ label: String) -> [AXUIElement] {
        windows(app.element).flatMap(tree).filter {
            string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(label, $0)
        }
    }
    func dictate() throws {
        try page.focus()
        let before = page.text.string
        try hold(in: page) { pump(0.4) }
        try waitFor("the text") { page.text.string == before + expected }
    }
    func expect(_ count: Int, _ when: String) throws {
        try app.openPage("Home")
        try waitFor("\(count) saved dictations \(when), not \(buttons("Delete").count)") {
            buttons("Delete").count == count
        }
    }
    func restart() throws {
        try rym.quit()
        try rym.start()
    }

    try rym.start()
    try dictate()
    try expect(0, "while the history is off")
    try check("no history file while it is off", !FileManager.default.fileExists(atPath: file("history.sqlite3").path))
    try app.openSettings("Dictation")
    try app.press("Save dictations") {
        app.inSettings(kAXCheckBoxRole, "Save dictations")
    }
    try waitFor("the history to be on") { FileManager.default.fileExists(atPath: file("settings/history.json").path) }
    try dictate()
    try dictate()
    try restart()
    try expect(2, "after a restart")
    try check("the files have the text", try filesHave(word))
    print("PASS nothing saved while off; two dictations saved and there after a restart")

    try app.press("Delete") { buttons("Delete").first }
    try expect(1, "after deleting one")
    try restart()
    try expect(1, "after deleting one and a restart")
    try app.press("Delete") { buttons("Delete").first }
    try expect(0, "after deleting both")
    try restart()
    try expect(0, "after deleting both and a restart")
    try check("the files no longer have the text", try !filesHave(word))
    print("PASS deleted dictations stay away after a restart, and their words are not in the files")

    try dictate()
    try expect(1, "before clearing")
    try app.press("Clear History…") { buttons("Clear History…").first }
    try app.press("the confirmation") { buttons("Clear History").first }
    try expect(0, "after clearing")
    try restart()
    try expect(0, "after clearing and a restart")
    try check("no history file is left", !FileManager.default.fileExists(atPath: file("history.sqlite3").path))
    print("PASS Clear History removes the file, also after a restart")
    try rym.quit()
}
