import AppKit
import ApplicationServices

/// Counts how often an app asks what is selected.
private final class Asked: TextView {
    var selections = 0

    override func accessibilitySelectedText() -> String? {
        selections += 1
        return super.accessibilitySelectedText()
    }

    override func accessibilityString(for range: NSRange) -> String? {
        selections += 1
        return super.accessibilityString(for: range)
    }
}

/// Text on the clipboard that is made only when someone reads it.
private final class Promise: NSObject, NSPasteboardItemDataProvider {
    let text: String
    var reads = 0

    init(_ text: String) {
        self.text = text
        super.init()
        let item = NSPasteboardItem()
        item.setDataProvider(self, forTypes: [.string])
        NSPasteboard.general.clearContents()
        NSPasteboard.general.writeObjects([item])
    }

    func pasteboard(
        _: NSPasteboard?, item: NSPasteboardItem, provideDataForType type: NSPasteboard.PasteboardType
    ) {
        reads += 1
        item.setString(text, forType: type)
    }
}

/// Dictates in modes that may read the selected text, the clipboard, both or none. A file stands in for
/// the language model, and its answer quotes what RYM gave it.
func testContext(_ wav: URL, _ expected: String) throws {
    let selected = "SELECTED-MARKER a paragraph", copied = "COPIED-MARKER a note"
    let view = Asked(frame: NSRect(x: 0, y: 0, width: 600, height: 300))
    let page = Page("context page", view)
    let secret = Page("password", NSSecureTextField())
    defer { [page, secret].forEach { $0.window.close() } }

    func mode(_ id: String, _ selected: String, _ clipboard: String, _ model: String) -> [String: Any] {
        [
            "id": id, "name": id, "prompt": "", "examples": [],
            "context": ["selected_text": selected, "clipboard": clipboard],
            "model": model,
        ]
    }
    func launch(_ active: String, answers: Bool) throws -> RYM {
        let rym = try RYM(.app, hears: wav)
        if answers { rym.answer = rym.folder.appending(path: "answer") }
        let model = answers ? "local" : "off"
        let modes = [
            mode("None", "off", "off", model), mode("Selection", "local", "off", model),
            mode("Clipboard", "off", "local", model), mode("Both", "local", "local", model),
        ]
        try JSONSerialization.data(withJSONObject: ["selected": active, "custom": modes])
            .write(to: rym.folder.appending(path: "settings/modes.json"))
        return rym
    }
    func fill(_ text: String, select range: NSRange) {
        view.string = text
        view.setSelectedRange(range)
        view.selections = 0
    }

    // MARK: Without a language model

    let bare = try launch("Both", answers: false)
    defer { bare.stop() }
    try bare.start()
    try page.focus()
    var promise = Promise(copied)
    fill("before \(selected) after", select: NSRange(location: 7, length: selected.utf16.count))
    let bareOverlay = Overlay(pid: bare.process.processIdentifier)
    try hold(in: page) {
        pump(0.6)
        try check("nobody read the clipboard", promise.reads == 0)
        try check("nobody read the selected text", view.selections == 0)
        try check("the overlay names no source", !bareOverlay.text.contains("Uses"))
    }
    try waitFor("the plain transcript") { view.string == "before \(expected) after" }
    try bare.quit()
    print("PASS without a language model, RYM reads neither, even with both switches on")

    // MARK: With one

    let rym = try launch("None", answers: true)
    defer { rym.stop() }
    try rym.start()
    let app = App(rym)
    let overlay = Overlay(pid: rym.process.processIdentifier)
    let answer = rym.answer!
    func reply(_ text: String) throws { try Data(text.utf8).write(to: answer, options: .atomic) }
    /// Returns while RYM waits for the answer.
    func dictate(in page: Page, showing lines: [String]) throws {
        try? FileManager.default.removeItem(at: answer)
        try hold(in: page) {
            pump(0.4)
            for line in lines {
                try waitFor("“\(line)” during the recording, not “\(overlay.text)”") {
                    overlay.text.contains(line)
                }
            }
        }
        try waitFor("the formatting") { overlay.text.contains("Formatting… Esc to cancel") }
        for line in lines { try check("“\(line)” stays", overlay.text.contains(line)) }
    }

    for (name, asksPage, asksClipboard) in [
        ("None", false, false), ("Selection", true, false), ("Clipboard", false, true),
        ("Both", true, true),
    ] {
        try app.setDefault(name)
        try page.focus()
        promise = Promise(copied)
        fill("before \(selected) after", select: NSRange(location: 7, length: selected.utf16.count))
        try dictate(
            in: page,
            showing: (asksPage ? ["Uses the selected text"] : [])
                + (asksClipboard ? ["Uses the clipboard"] : []))
        try check("\(name): the selection is read \(view.selections) times", view.selections == (asksPage ? 1 : 0))
        try check("\(name): the clipboard is read \(promise.reads) times", promise.reads == (asksClipboard ? 1 : 0))
        try check("reading changes neither", view.string == "before \(selected) after")
        try picture("context \(name)", rym, .statusBar)
        try reply("[{context}]")
        try waitFor("the answer in place of the selection") {
            view.string.hasPrefix("before [") && view.string.hasSuffix("] after")
        }
        try check("\(name): the selected text", view.string.contains(selected) == asksPage)
        try check("\(name): the clipboard", view.string.contains(copied) == asksClipboard)
        pump(0.3)
    }
    print("PASS a mode reads exactly what is on, and its answer replaces the selected text")

    try app.setDefault("Both")
    try page.focus()
    let folder = NSPasteboardItem()
    folder.setString(URL.temporaryDirectory.absoluteString, forType: .fileURL)
    folder.setString("a file name", forType: .string)
    NSPasteboard.general.clearContents()
    NSPasteboard.general.writeObjects([folder])
    fill("nothing selected", select: NSRange(location: 0, length: 0))
    try dictate(in: page, showing: ["No text is selected", "The clipboard has no text"])
    try picture("context not available", rym, .statusBar)
    try reply("[{context}]")
    try waitFor("an answer without context") { view.string == "[]nothing selected" }

    let password = [Entry(type: "public.utf8-plain-text", data: Data("PASSWORD-MARKER".utf8)),
        Entry(type: "org.nspasteboard.ConcealedType", data: Data())]
    writeClipboard([password])
    try secret.focus()
    let field = secret.view as! NSTextField
    field.stringValue = "PASSWORD-MARKER"
    field.selectText(nil)
    try dictate(
        in: secret,
        showing: ["Does not read a password field", "The clipboard is private, so RYM does not read it"])
    try reply("[{context}]")
    try waitFor("the refusal to paste") { overlay.text.hasPrefix("Not pasted") }
    try overlay.click("Copy")
    try waitFor("an answer without the password") {
        NSPasteboard.general.string(forType: .string) == "[]"
    }
    print("PASS a password field, a private clipboard, a file and no selection are skipped, and RYM says so")

    try app.setDefault("Selection")
    try page.focus()
    let long = selected + String(repeating: " é", count: 4000)
    fill(long, select: NSRange(location: 0, length: long.utf16.count))
    try dictate(in: page, showing: ["Selected text too long: uses only its start"])
    try picture("context too long", rym, .statusBar)
    try reply("[{context}]")
    try waitFor("the offer") { overlay.text.hasPrefix("Not pasted") }
    pump(1)
    try check("the long text is still there", view.string == long)
    try overlay.click("Copy")
    try waitFor("the start on the clipboard") {
        NSPasteboard.general.string(forType: .string)?.contains(selected) == true
    }
    let quote = NSPasteboard.general.string(forType: .string)!
    try check("it is cut: \(quote.utf8.count) bytes", (4000...4400).contains(quote.utf8.count))
    print("PASS a long selection is cut, and is not replaced by an answer about its start")

    // MARK: Afterwards

    try page.focus()
    fill(selected, select: NSRange(location: 0, length: selected.utf16.count))
    try dictate(in: page, showing: ["Uses the selected text"])
    try rym.logs("discarded") { tap(escape) }
    fill("", select: NSRange(location: 0, length: 0))
    try dictate(in: page, showing: ["No text is selected"])
    try reply("[{context}]")
    try waitFor("an answer without the earlier selection") { view.string == "[]" }

    try app.openSettings()
    try app.press("Save dictations") {
        app.window.flatMap { find($0) { string($0, kAXRoleAttribute) == kAXCheckBoxRole } }
    }
    try waitFor("the history to be on") {
        FileManager.default.fileExists(
            atPath: rym.folder.appending(path: "settings/history.json").path)
    }
    try app.setDefault("Both")
    try page.focus()
    writeClipboard([[Entry(type: "public.utf8-plain-text", data: Data(copied.utf8))]])
    fill(selected, select: NSRange(location: 0, length: selected.utf16.count))
    try dictate(in: page, showing: ["Uses the selected text", "Uses the clipboard"])
    try reply("HISTORY-MARKER")
    try waitFor("the answer") { view.string == "HISTORY-MARKER" }
    try FileManager.default.removeItem(at: answer)
    try waitFor("the entry in the history") {
        try contents(of: rym.folder).contains("HISTORY-MARKER")
    }
    try rym.quit()
    let files = try contents(of: rym.folder)
    for marker in ["SELECTED-MARKER", "COPIED-MARKER", "PASSWORD-MARKER"] {
        try check("\(marker) is in no file and not in the log", !files.contains(marker))
    }
    print("PASS no later take, file or log has the extra text")
}

/// Every file in the data folder as one text, with the log. Not the models, which are a link.
private func contents(of folder: URL) throws -> String {
    let files = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: [.isRegularFileKey])!
    var all = ""
    for case let file as URL in files where file.lastPathComponent != "models" {
        guard !file.hasDirectoryPath else { continue }
        do {
            all += String(decoding: try Data(contentsOf: file), as: UTF8.self)
        } catch where !FileManager.default.fileExists(atPath: file.path) {
            // SQLite deletes its journal after each change.
        }
    }
    return all
}
