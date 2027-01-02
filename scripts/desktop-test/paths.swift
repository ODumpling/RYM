import AppKit
import ApplicationServices

/// Takes one dictation through every path: Plain, only the vocabulary, the language model on this Mac,
/// and a server in place of Anthropic. Each must name its mode, paste its own text or offer the
/// transcript, and give back the clipboard, and only the last one may send anything. Then the mode and
/// the app change during a take, and an answer comes late. The other parts test each of these in depth.
///
/// Uses the real language model if it is there, and a file in its place otherwise. With `RYM_OFFLINE`,
/// it leaves out the server.
func testPaths(_ wav: URL, _ expected: String) throws {
    let online = ProcessInfo.processInfo.environment["RYM_OFFLINE"] != "1"
    try check(
        "TextEdit is not running; quit it first",
        NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit").isEmpty)
    let corrected = expected.replacingOccurrences(of: "meeting", with: "Stand-up")
    try check("the fixture has the word", corrected != expected)
    let key = "test-KEY-MARKER", selected = "SELECTED-MARKER a paragraph"
    let localPrompt = "Write it as a polite email to Sarah."
    let clipboard: Contents = [
        [
            Entry(type: "public.utf8-plain-text", data: Data("COPIED-MARKER \u{1f512}".utf8)),
            Entry(type: "com.example.rym-test", data: Data([0, 255, 1, 254])),
        ],
        [Entry(type: "public.png", data: Data((0..<4096).map { UInt8($0 % 251) }))],
    ]
    let service = Service()
    let url = try service.start()
    defer { service.stop() }
    let page = Page("paths page"), other = Page("other page")
    defer { [page, other].forEach { $0.window.close() } }

    let rym = try RYM(.app, hears: wav, toggle: f13)
    defer { rym.stop() }
    if online {
        try deleteTestKeys()
        rym.cloud = url
        rym.usesKeychain = true
    }
    defer { if online { try? deleteTestKeys() } }
    func save(_ name: String, _ settings: Any) throws {
        try JSONSerialization.data(withJSONObject: settings)
            .write(to: rym.folder.appending(path: "settings/\(name).json"))
    }
    // Neither may send the extra text: the user has allowed it only on this Mac. "cloud" is the name of
    // Anthropic in the modes from before there were other services.
    let extra = ["selected_text": "local", "clipboard": "local"]
    try save("modes", [
        "selected": "plain",
        "custom": [
            ["id": "ID-Cloud", "name": "Cloud", "prompt": "PROMPT-MARKER", "model": "cloud", "context": extra],
            ["id": "ID-Email", "name": "Email", "prompt": localPrompt, "model": "local"],
        ],
    ])
    try save("apps", [["app": "com.apple.TextEdit", "name": "TextEdit", "mode": "ID-Cloud", "enabled": true]])
    let model = rym.folder.appending(path: "chosen.gguf")
    try save("language-model", ["path": model.path])

    let app = App(rym)
    // It has another process after a restart.
    var overlay: Overlay { Overlay(pid: rym.pid) }

    func prepare() throws {
        try page.focus()
        page.text.string = selected
        page.text.setSelectedRange(NSRange(location: 0, length: selected.utf16.count))
        writeClipboard(clipboard)
    }
    func record(_ mode: String, in target: Target, while body: () throws -> Void = {}) throws {
        try checkKeyboard(target)
        tap(f13)
        try waitFor("the overlay to name \(mode), not: \(overlay.text)") {
            overlay.text.hasPrefix("Recording \(mode) 0:")
        }
        pump(0.4)
        try body()
        tap(f13)
    }
    func expectPaste(_ what: String, _ matches: (String) -> Bool) throws {
        try waitFor("\(what), not “\(page.text.string)”; the overlay: \(overlay.text)", timeout: 60) {
            page.text.string != selected
        }
        try check("\(what): “\(page.text.string)”", matches(page.text.string))
        try waitFor("the clipboard to be restored after \(what)") { readClipboard() == clipboard }
        let text = page.text.string
        pump(1)
        try check("\(what) is pasted once", page.text.string == text)
    }
    func expectOffer(_ title: String, _ reason: String, of matches: (String) -> Bool, timeout: Double = 10) throws {
        try waitFor("“\(title)” and “\(reason)”, not “\(overlay.text)”", timeout: timeout) {
            overlay.text.hasPrefix(title) && overlay.text.contains(reason)
        }
        pump(1)
        try check("nothing is pasted after “\(reason)”", page.text.string == selected)
        try check("the clipboard is untouched after “\(reason)”", readClipboard() == clipboard)
        try overlay.click("Copy")
        try waitFor("the offered text on the clipboard") {
            NSPasteboard.general.string(forType: .string).map(matches) ?? false
        }
    }
    func isCorrected(_ text: String) -> Bool { text == corrected }

    // MARK: Without the vocabulary and the language model

    try rym.start()
    try prepare()
    try record("Plain", in: page)
    try expectPaste("the transcript") { $0 == expected }
    try app.setDefault("Email")
    try prepare()
    try record("Email", in: page)
    try expectOffer("Could not format", "the file is missing", of: { $0 == expected })
    try check("neither sent anything", service.requests.isEmpty)
    try app.setDefault("Plain")
    print("PASS Plain pastes the transcript, and without its language model Email offers it")
    try rym.quit()
    // The next start empties it.
    let firstLog = rym.log

    // MARK: With both

    try save("vocabulary", [
        "entries": [["id": 1, "spoken": "meeting", "written": "Stand-up", "enabled": true]]
    ])
    let written = "Dear Sarah, WRITTEN-HERE"
    if let real = languageModel {
        try FileManager.default.createSymbolicLink(at: model, withDestinationURL: real)
    } else {
        rym.answer = rym.folder.appending(path: "answer")
        try Data(written.utf8).write(to: rym.answer!)
    }
    func isEmail(_ text: String) -> Bool {
        languageModel == nil ? text == written : text != corrected && text.contains("Sarah") && text.contains("Thursday")
    }
    try rym.start()
    try prepare()
    try record("Plain", in: page)
    try expectPaste("the corrected transcript", isCorrected)
    try app.setDefault("Email")
    try prepare()
    try record("Email", in: page)
    try expectPaste("the email", isEmail)
    if languageModel != nil { print("RYM wrote: \(page.text.string)") }
    try check("neither sent anything", service.requests.isEmpty)
    print("PASS the vocabulary corrects Plain, and Email pastes what the language model on this Mac wrote")

    if online {
        try app.enterKey("Add Key…", key)
        try waitFor("the check of the key") { service.requests.count == 1 }
        try waitFor("the key to be saved") {
            app.window.map { texts(tree($0)).contains { $0.contains("Anthropic accepts the API key.") } } ?? false
        }
        service.write("WRITTEN-THERE")
        try app.setDefault("Cloud")
        try prepare()
        try record("Cloud", in: page)
        try expectPaste("the text of the server") { $0 == "WRITTEN-THERE" }
        try check("one request", service.requests.count == 2)
        for (status, reason) in [(500, "has a problem"), (200, "does not understand")] {
            service.answer(status, "{\"error\":\"\(corrected)\"}")
            try prepare()
            try record("Cloud", in: page)
            try expectOffer("Could not format", reason, of: isCorrected)
        }
        try check("one request for each", service.requests.count == 4)
        print("PASS Cloud pastes the answer of the server, and a failure offers the corrected transcript")

        // MARK: Changes during a take

        service.write("WRITTEN-THERE")
        try app.setDefault("Email")
        try prepare()
        try record("Email", in: page) {
            try app.setDefault("Cloud")
            try page.focus()
            try check("the take keeps its mode: \(overlay.text)", overlay.text.hasPrefix("Recording Email"))
        }
        try expectPaste("the email", isEmail)
        try check("the change to Cloud sent nothing", service.requests.count == 4)
        try prepare()
        try record("Cloud", in: page) {
            try app.setDefault("Email")
            try page.focus()
            try check("the take keeps its mode: \(overlay.text)", overlay.text.hasPrefix("Recording Cloud"))
        }
        try expectPaste("the text of the server") { $0 == "WRITTEN-THERE" }
        try check("one request for the take in Cloud", service.requests.count == 5)
        print("PASS a take keeps the mode it started with when the default changes, in both directions")

        // MARK: Another app, which has the mode that sends

        let file = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString).txt")
        try Data().write(to: file)
        var opened: Document?
        defer {
            do {
                try opened?.close()
                opened?.app.terminate()
                try waitFor("TextEdit to quit") { opened?.app.isTerminated ?? true }
                try FileManager.default.removeItem(at: file)
            } catch {
                leftovers.append("\(error), in \(file.path)")
            }
        }
        let document = try Document(url: file)
        opened = document
        try waitFor("the document to be focused") { document.hasKeyboard }
        try prepare()
        try record("Email", in: page) { try document.focus() }
        try expectOffer("Not pasted", "The focus moved", of: isEmail, timeout: 60)
        try check("a take from before the change sent nothing", service.requests.count == 5)
        try document.focus()
        try check("TextEdit did not get it", try document.text() == "")
        try prepare()
        try document.focus()
        try record("Cloud", in: document) { try page.focus() }
        try expectOffer("Not pasted", "The focus moved", of: { $0 == "WRITTEN-THERE" })
        try check("the take in TextEdit is one request", service.requests.count == 6)
        try document.focus()
        try check("TextEdit did not get that either", try document.text() == "")
        print("PASS the app where a take starts decides its mode, and no other app gets its text")

        // MARK: A late answer

        try app.setDefault("Cloud")
        service.wait(3)
        try prepare()
        try record("Cloud", in: page)
        try waitFor("the request") { service.requests.count == 7 }
        try other.focus()
        try expectOffer("Not pasted", "The focus moved", of: { $0 == "WRITTEN-THERE" })
        try check("the other page did not get it", other.text.string == "")
        service.wait(32)
        try prepare()
        try record("Cloud", in: page)
        try expectOffer("Could not format", "took too long", of: isCorrected, timeout: 40)
        pump(4)
        try check("an answer after that goes nowhere", page.text.string == selected)
        try check("one request for each", service.requests.count == 8)
        service.wait(0)
        print("PASS a late answer goes only to the field of its take, and after 30 s to none")

        // MARK: Consent that ends during a take

        try prepare()
        try record("Cloud", in: page) {
            try app.openPage("Dictate")
            // The first mode is Cloud.
            try app.click("Delete…")
            try app.click("Delete Mode")
            try waitFor("the mode to go") { app.inSettings(kAXRadioButtonRole, "Cloud") == nil }
        }
        try expectOffer("Could not format", "so RYM sent nothing", of: isCorrected)
        try check("a deleted mode sends nothing", service.requests.count == 8)
        try check("the check of the key sends no text",
            service.requests[0].head.hasPrefix("GET /v1/models/claude-haiku-5-5 ") && service.requests[0].body.isEmpty)
        for request in service.requests.dropFirst() {
            try check("a request has the words and the instructions",
                request.body.contains(corrected) && request.body.contains("PROMPT-MARKER"))
        }
        // What RYM heard, the other modes, their texts, and what the user allowed only on this Mac.
        for request in service.requests {
            // Only this header may have the key, once.
            var lines = request.head.components(separatedBy: "\r\n")
            lines.firstIndex(of: "Authorization: Bearer \(key)").map { _ = lines.remove(at: $0) }
            let head = lines.joined(separator: "\n")
            for marker in [
                expected, "SELECTED", "COPIED", "Cloud", "Email", localPrompt, "ID-", "WRITTEN", "TextEdit", key,
            ] {
                try check("no request has \(marker)", !(head + request.body).contains(marker))
            }
            for marker in [corrected, "Thursday", "PROMPT-MARKER"] {
                try check("no header has \(marker)", !head.contains(marker))
            }
        }
        print("PASS a mode deleted during a take sends nothing, and no request had more than it may")
    }

    // MARK: Afterwards

    try rym.quit()
    try check("the history is off",
        !FileManager.default.fileExists(atPath: rym.folder.appending(path: "history.sqlite3").path))
    var files = try firstLog + contents(of: rym.folder, except: ["answer", "chosen.gguf"])
    for trace in ["Caches", "WebKit", "HTTPStorages", "Logs"] {
        let folder = URL.libraryDirectory.appending(path: "\(trace)/io.github.odumpling.rym")
        if FileManager.default.fileExists(atPath: folder.path) { files += try contents(of: folder) }
    }
    for marker in [
        "Thursday", "updated budget", "SELECTED-MARKER", "COPIED-MARKER", "WRITTEN-", "KEY-MARKER",
    ] {
        try check("\(marker) is in no file and not in the log", !files.contains(marker))
    }
    try check("the instructions are not in the log",
        ["PROMPT-MARKER", localPrompt].allSatisfy { !(firstLog + rym.log).contains($0) })
    print("PASS with the history off, no file or log has a word of a dictation, the extra text or the key")
}
