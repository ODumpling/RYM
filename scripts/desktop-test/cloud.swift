import AppKit
import ApplicationServices
import Network

/// Stands in for Anthropic, OpenAI and Google on this Mac, and keeps every request.
final class Service {
    struct Request {
        let head: String
        let body: String
    }

    private let listener = try! NWListener(using: .tcp, on: .any)
    private let queue = DispatchQueue(label: "service")
    private var kept: [Request] = []
    private var reply: (Int, String)? = (200, "{}")
    private var delay = 0.0
    private var hangingUp = 0

    /// Requests so far, and how many connections RYM closed without a reply.
    var requests: [Request] { queue.sync { kept } }
    var closed: Int { queue.sync { hangingUp } }
    /// `nil` answers nothing.
    func answer(_ status: Int, _ body: String) { queue.sync { reply = (status, body) } }
    func answerNothing() { queue.sync { reply = nil } }
    /// From now on, each answer waits this long.
    func wait(_ seconds: Double) { queue.sync { delay = seconds } }
    /// The answer has the text for each of the three, which look for it in different places.
    func write(_ text: String) {
        let message: [String: Any] = ["type": "message", "content": [["type": "output_text", "text": text]]]
        let body: [String: Any] = [
            "content": [["type": "text", "text": text]], "stop_reason": "end_turn",
            "output": [message], "status": "completed",
            "candidates": [["content": ["parts": [["text": text]]], "finishReason": "STOP"]],
        ]
        answer(200, String(decoding: try! JSONSerialization.data(withJSONObject: body), as: UTF8.self))
    }

    func start() throws -> URL {
        listener.newConnectionHandler = { [weak self] connection in
            guard let self else { return }
            connection.start(queue: self.queue)
            self.read(connection, Data())
        }
        listener.start(queue: queue)
        try waitFor("the service to listen") { (listener.port?.rawValue ?? 0) != 0 }
        return URL(string: "http://127.0.0.1:\(listener.port!.rawValue)")!
    }

    func stop() { listener.cancel() }

    private func read(_ connection: NWConnection, _ earlier: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { data, _, done, error in
            let all = earlier + (data ?? Data())
            guard let request = Self.parse(all) else {
                if !done && error == nil { self.read(connection, all) }
                return
            }
            self.kept.append(request)
            guard let (status, body) = self.reply else {
                connection.receive(minimumIncompleteLength: 1, maximumLength: 1) { _, _, _, _ in
                    self.hangingUp += 1
                    connection.cancel()
                }
                return
            }
            let head = "HTTP/1.1 \(status) X\r\nConnection: close\r\nContent-Length: \(body.utf8.count)\r\n\r\n"
            self.queue.asyncAfter(deadline: .now() + self.delay) {
                connection.send(
                    content: Data((head + body).utf8), completion: .contentProcessed { _ in connection.cancel() })
            }
        }
    }

    private static func parse(_ data: Data) -> Request? {
        guard let end = data.range(of: Data("\r\n\r\n".utf8)) else { return nil }
        let head = String(decoding: data[..<end.lowerBound], as: UTF8.self)
        let length = head.split(separator: "\r\n")
            .first { $0.lowercased().hasPrefix("content-length: ") }
            .flatMap { Int($0.dropFirst(16)) } ?? 0
        let body = data[end.upperBound...]
        return body.count < length ? nil : Request(head: head, body: String(decoding: body, as: UTF8.self))
    }
}

/// Deletes the keys of the tests from the keychain. A run that failed can have left some.
func deleteTestKeys() throws {
    for service in ["anthropic", "openai", "google"] {
        let delete = Process()
        delete.executableURL = URL(filePath: "/usr/bin/security")
        delete.arguments = [
            "delete-generic-password", "-s", "io.github.odumpling.rym.\(service)-test",
        ]
        (delete.standardOutput, delete.standardError) = (Pipe(), Pipe())
        try delete.run()
        while delete.isRunning { pump(0.01) }
    }
}

extension App {
    /// Types an API key into the password field that this button of the service opens.
    func enterKey(_ button: String, _ key: String, for service: String = "Anthropic") throws {
        try openSettings("Cloud Models")
        try click("\(button) (\(service))")
        try waitFor("the password field") {
            window.flatMap { find($0) { string($0, kAXSubroleAttribute) == kAXSecureTextFieldSubrole } }
                .map { attribute($0, kAXFocusedAttribute) as? Bool == true } ?? false
        }
        paste(key)
        pump(0.7)
        try click("Save")
    }
}

/// Adds an API key in Settings, dictates in modes that may use the service, and takes everything back.
/// Then does the short way with the other services. The app talks to a server on this Mac, with items
/// of its own in the keychain.
func testCloud(_ wav: URL, _ expected: String) throws {
    if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
        return print("SKIP needs a server on this Mac, and RYM_OFFLINE denies that too")
    }
    let key = "test-KEY-MARKER"
    let selected = "SELECTED-MARKER a paragraph", copied = "COPIED-MARKER a note"
    let service = Service()
    let url = try service.start()
    defer { service.stop() }
    let page = Page("cloud page")
    defer { page.window.close() }
    try deleteTestKeys()
    defer { try? deleteTestKeys() }

    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    rym.cloud = url
    rym.usesKeychain = true
    func mode(_ name: String, _ model: String, _ selected: String, _ clipboard: String) -> [String: Any] {
        [
            "id": "ID-\(name)", "name": name, "prompt": "PROMPT-MARKER", "examples": [], "model": model,
            "context": ["selected_text": selected, "clipboard": clipboard],
        ]
    }
    let modes = [
        mode("Cloud", "off", "local", "local"), mode("Off", "off", "local", "local"),
        mode("Local", "local", "local", "local"),
    ]
    try JSONSerialization.data(withJSONObject: ["selected": "ID-Cloud", "custom": modes])
        .write(to: rym.folder.appending(path: "settings/modes.json"))
    try Data(#"{"enabled":true}"#.utf8).write(to: rym.folder.appending(path: "settings/history.json"))
    try Data(
        #"{"entries":[{"id":1,"spoken":"never said","written":"VOCABULARY-MARKER","enabled":true}]}"#.utf8
    ).write(to: rym.folder.appending(path: "settings/vocabulary.json"))
    try rym.start()
    let app = App(rym)
    let overlay = Overlay(pid: rym.pid)

    func dictate() throws {
        try page.focus()
        writeClipboard([[Entry(type: "public.utf8-plain-text", data: Data(copied.utf8))]])
        page.text.string = selected
        page.text.setSelectedRange(NSRange(location: 0, length: selected.utf16.count))
        try hold(in: page) { pump(0.4) }
    }
    func expectOffer(_ reason: String) throws {
        try waitFor("“\(reason)”, not “\(overlay.text)”") {
            overlay.text.hasPrefix("Could not format") && overlay.text.contains(reason)
        }
        pump(1)
        try check("nothing was pasted", page.text.string == selected)
        try overlay.click("Copy")
        try waitFor("the transcript on the clipboard") {
            NSPasteboard.general.string(forType: .string) == expected
        }
    }
    func shows(_ text: String) -> Bool {
        app.window.map { texts(tree($0)).contains { $0.contains(text) } } ?? false
    }

    /// Changes the first mode in Settings.
    func edit(_ change: () throws -> Void) throws {
        try waitFor("the end of the take") { !overlay.text.contains("Pasting…") }
        try app.openPage("Dictate")
        pump(0.5)
        try app.click("Edit")
        try waitFor("the editor") { app.inSettings(kAXPopUpButtonRole, "Language model") != nil }
        try change()
        try app.click("Save")
        try waitFor("the editor to close") { app.inSettings(kAXButtonRole, "Save") == nil }
    }
    /// Types the start of the name in the open menu.
    func choose(_ model: String, _ keys: [Key]) throws {
        func popup() -> AXUIElement? { app.inSettings(kAXPopUpButtonRole, "Language model") }
        try app.press("the language models") { popup() }
        pump(0.5)
        keys.forEach { tap($0) }
        pump(0.2)
        tap(Key(name: "Return", code: 36))
        try waitFor("\(model) as the language model") {
            popup().flatMap { string($0, kAXValueAttribute) } == model
        }
    }
    func isAllowed(_ source: String) -> Bool {
        app.inSettings(kAXCheckBoxRole, source).map { attribute($0, kAXValueAttribute) as? Int == 1 } ?? false
    }
    func allow(_ source: String, _ allowed: Bool) throws {
        try check("\(source) was not allowed: \(allowed)", isAllowed(source) != allowed)
        try app.press(source) { app.inSettings(kAXCheckBoxRole, source) }
        try waitFor("\(source) to be allowed: \(allowed)") { isAllowed(source) == allowed }
    }

    // MARK: The key

    try edit {
        try check("the mode may read both", isAllowed("Selected text") && isAllowed("Clipboard"))
        try choose("Anthropic", [Key(name: "A", code: 0)])
        try waitFor("the destination") { shows("at api.anthropic.com") && shows("Add an API key") }
        try check("but may send neither", !isAllowed("Selected text") && !isAllowed("Clipboard"))
        try app.inSettings(kAXButtonRole, "Save").map {
            AXUIElementPerformAction($0, "AXScrollToVisible" as CFString)
            pump(0.5)
            try picture("cloud-mode", rym, .normal)
        }
    }
    try waitFor("the summary of the mode") {
        // WebKit has the description of an element in here, as an archive.
        app.inSettings(kAXRadioButtonRole, "Cloud").flatMap { attribute($0, "AXCustomContent") as? Data }
            .map { $0.range(of: Data("Sends to Anthropic: your words, instructions".utf8)) != nil } ?? false
    }
    try dictate()
    try expectOffer("RYM has no API key for Anthropic.")
    try check("nothing was sent without a key", service.requests.isEmpty)

    service.answer(401, #"{"error":{"message":"test-WRONG-MARKER"}}"#)
    try app.enterKey("Add Key…", "test-WRONG-MARKER")
    try waitFor("the refusal") { shows("RYM did not save the key. RYM has no API key for Anthropic.") }
    service.answer(200, "{}")
    try app.enterKey("Add Key…", "test-FIRST-MARKER")
    try waitFor("the key to work") { shows("Anthropic accepts the API key. Your API key for Anthropic is in the keychain") }
    try app.enterKey("Replace Key…", key)
    try waitFor("the check of the new key") { service.requests.count == 3 }
    try waitFor("the new key to work") { shows("Anthropic accepts the API key. Your API key for Anthropic is in the keychain") }
    // A key that Anthropic refuses does not replace the one that works.
    service.answer(403, "{}")
    try app.enterKey("Replace Key…", "test-WRONG-MARKER")
    try waitFor("the second refusal") {
        shows("RYM did not save the key. Your API key for Anthropic is in the keychain")
    }
    service.answer(200, "{}")
    pump(0.5)  // The sheet fades.
    try picture("cloud", rym, .normal)
    try app.click("Test Key (Anthropic)")
    try waitFor("the test") { service.requests.count == 5 }
    try waitFor("its result") { shows("Anthropic accepts the API key.") }
    for request in service.requests {
        try check("a check sends no text", request.body.isEmpty)
        try check("it asks for the model", request.head.hasPrefix("GET /v1/models/claude-haiku-5-5 "))
    }
    print("PASS a wrong key is not saved, a right one is and can be replaced, and a check sends no text")

    // MARK: Requests

    /// Dictates in the mode for Anthropic, and checks what RYM sends.
    func expectRequest(with extra: [String], not others: [String], _ when: String) throws {
        service.write("WRITTEN")
        let before = service.requests.count
        try dictate()
        try waitFor("the text \(when)") { page.text.string == "WRITTEN" }
        pump(1)
        try check("it is pasted once \(when)", page.text.string == "WRITTEN")
        try check("one request \(when)", service.requests.count == before + 1)
        let request = service.requests.last!
        try check("it has the key",
            request.head.components(separatedBy: "\r\n").contains("Authorization: Bearer \(key)"))
        for marker in ["PROMPT-MARKER", expected] + extra {
            try check("the request \(when) has \(marker)", request.body.contains(marker))
        }
        for marker in others
            + ["WRITTEN", "ID-", "Cloud", "VOCABULARY", key, NSUserName(), "cloud page"]
        {
            try check("the request \(when) does not have \(marker)", !request.body.contains(marker))
        }
    }
    try expectRequest(with: [], not: [selected, copied], "with nothing allowed")
    try edit { try allow("Selected text", true) }
    try expectRequest(with: [selected], not: [copied], "with the selected text")
    try edit {
        try allow("Selected text", false)
        try allow("Clipboard", true)
    }
    try expectRequest(with: [copied], not: [selected], "with the clipboard")
    try edit { try allow("Clipboard", false) }
    try expectRequest(with: [], not: [selected, copied], "after taking both back")
    let sent = service.requests.count
    for name in ["Plain", "Off"] {
        try app.setDefault(name)
        try dictate()
        try waitFor("the transcript in \(name)") { page.text.string == expected }
    }
    // There is no model on this Mac, and Anthropic does not stand in for it.
    try app.setDefault("Local")
    try dictate()
    try expectOffer("Choose a language model in Settings.")
    try check("Plain, Off and Local send nothing", service.requests.count == sent)
    try app.setDefault("Cloud")
    try edit { try choose("None", [Key(name: "N", code: 45)]) }
    try dictate()
    try waitFor("the transcript without a language model") { page.text.string == expected }
    try check("a mode that no longer uses Anthropic sends nothing", service.requests.count == sent)
    try edit { try choose("Anthropic", [Key(name: "A", code: 0)]) }
    print("PASS a request has the words, the instructions and only the extra text that the user allows")

    // MARK: Failures

    service.answerNothing()
    try dictate()
    try waitFor("the request") { service.requests.count == sent + 1 }
    try waitFor("the overlay") { overlay.text.contains("Formatting at Anthropic… Esc to cancel") }
    try picture("formatting at Anthropic", rym, .statusBar)
    try rym.logs("discarded") { tap(escape) }
    try waitFor("the end of the connection", timeout: 1) { service.closed == 1 }
    try waitFor("the offer") { overlay.text.hasPrefix("Formatting cancelled") }
    try check("nothing was pasted", page.text.string == selected)
    try overlay.click("Dismiss")
    let failures = [
        (401, "does not accept your API key"), (429, "You have reached a limit"), (529, "has a problem"),
    ]
    for (index, (status, reason)) in failures.enumerated() {
        service.answer(status, "{\"error\":{\"message\":\"\(expected) \(key)\"}}")
        try dictate()
        try expectOffer(reason)
        try check("no second attempt after \(status)", service.requests.count == sent + 2 + index)
    }
    print("PASS Escape closes the connection, a failure is not repeated, and both offer the transcript")

    // MARK: Without the key again

    service.write("WRITTEN")
    let last = service.requests.count
    try app.openSettings("Cloud Models")
    try app.click("Remove Key… (Anthropic)")
    try app.click("Remove Key")
    try waitFor("the key to be gone") { shows("Removed. RYM has no API key for Anthropic.") }
    try dictate()
    try expectOffer("RYM has no API key for Anthropic.")
    try check("nothing was sent after the key was removed", service.requests.count == last)

    // MARK: The other services

    /// Uses a key for the service in the mode, which another service had before.
    func testOther(
        _ name: String, choose keys: [Key], host: String, model: String, paths: (check: String, write: String),
        header: (String) -> String
    ) throws {
        let key = "test-\(name.uppercased())-KEY-MARKER"
        // OpenAI can forbid a key to look up models, and still let it write.
        let isSaved = name == "OpenAI"
        service.answer(403, "{}")
        try app.enterKey("Add Key…", key, for: name)
        try waitFor("the key to be saved: \(isSaved)") {
            shows(isSaved ? "RYM saved the API key but could not check it." : "RYM did not save the key.")
        }
        if isSaved {
            try app.enterKey("Replace Key…", "test-WRONG-MARKER", for: name)
            try waitFor("the key before to stay") { shows("RYM did not save the key. Your API key for \(name)") }
        }
        service.answer(200, "{}")
        let before = service.requests.count
        try app.enterKey(isSaved ? "Replace Key…" : "Add Key…", key, for: name)
        let works = "\(name) accepts the API key. Your API key for \(name) is in the keychain"
        try waitFor("the key for \(name) to work") { shows(works) }
        try app.click("Test Key (\(name))")
        try waitFor("the test") { service.requests.count == before + 2 }
        try waitFor("its result") { shows(works) }
        for request in service.requests.dropFirst(before) {
            try check("a check at \(name) sends no text", request.body.isEmpty)
            try check("it asks for the model", request.head.hasPrefix("GET \(paths.check) "))
        }
        try edit {
            // The service before has this permission.
            try allow("Selected text", true)
            try choose(name, keys)
            try waitFor("the destination") { shows("at \(host)") && !shows("Add an API key") }
            try check("\(name) does not get the permission", !isAllowed("Selected text"))
            try check("nor the other", !isAllowed("Clipboard"))
            try allow("Clipboard", true)
        }
        service.write("WRITTEN")
        try dictate()
        try waitFor("the text of \(name)") { page.text.string == "WRITTEN" }
        try check("one request to \(name)", service.requests.count == before + 3)
        let request = service.requests.last!
        try check("it goes to \(model)",
            request.head.hasPrefix("POST \(paths.write) ") && (request.head + request.body).contains(model))
        try check("it has the key of \(name)",
            request.head.components(separatedBy: "\r\n").contains(header(key)))
        for marker in ["PROMPT-MARKER", expected, copied] {
            try check("the request to \(name) has \(marker)", request.body.contains(marker))
        }
        try check("but not the selected text", !request.body.contains(selected))
        try check("and no key", !request.body.contains("KEY-MARKER"))
        print("PASS \(name) has a key and a permission of its own, and gets only what that allows")
    }
    let o = Key(name: "O", code: 31), p = Key(name: "P", code: 35), g = Key(name: "G", code: 5)
    try testOther(
        "OpenAI", choose: [o, p], host: "api.openai.com", model: "gpt-6-luna",
        paths: ("/v1/models/gpt-6-luna", "/v1/responses")
    ) { "Authorization: Bearer \($0)" }
    let gemini = "/v1beta/models/gemini-3.5-flash-lite"
    try testOther(
        "Google", choose: [g], host: "generativelanguage.googleapis.com", model: "gemini-3.5-flash-lite",
        paths: (gemini, gemini + ":generateContent")
    ) { "x-goog-api-key: \($0)" }
    try app.openSettings("Cloud Models")
    try picture("cloud-services", rym, .normal)
    for name in ["OpenAI", "Google"] {
        try app.click("Remove Key… (\(name))")
        try app.click("Remove Key")
        try waitFor("the key for \(name) to be gone") { shows("Removed. RYM has no API key for \(name).") }
    }
    try rym.quit()
    let files = try contents(of: rym.folder)
    for marker in ["KEY-MARKER", "FIRST-MARKER", "WRONG-MARKER", "SELECTED-MARKER", "COPIED-MARKER"] {
        try check("\(marker) is in no file and not in the log", !files.contains(marker))
    }
    print("PASS a removed key is not used, and no file or log has a key or the extra text")
}
