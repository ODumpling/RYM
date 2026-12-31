import AppKit
import ApplicationServices
import Network

/// Stands in for the service of Anthropic on this Mac, and keeps every request.
private final class Service {
    struct Request {
        let head: String
        let body: String
    }

    private let listener = try! NWListener(using: .tcp, on: .any)
    private let queue = DispatchQueue(label: "service")
    private var kept: [Request] = []
    private var reply: (Int, String)? = (200, "{}")
    private var hangingUp = 0

    /// Requests so far, and how many connections RYM closed without a reply.
    var requests: [Request] { queue.sync { kept } }
    var closed: Int { queue.sync { hangingUp } }
    /// `nil` answers nothing.
    func answer(_ status: Int, _ body: String) { queue.sync { reply = (status, body) } }
    func answerNothing() { queue.sync { reply = nil } }
    func write(_ text: String) {
        let body: [String: Any] = [
            "content": [["type": "text", "text": text]], "stop_reason": "end_turn",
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
            connection.send(
                content: Data((head + body).utf8), completion: .contentProcessed { _ in connection.cancel() })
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

/// Adds an API key in Settings, dictates in modes that may use the service, and takes everything back.
/// The app talks to a server on this Mac, with an item of its own in the keychain.
func testCloud(_ wav: URL, _ expected: String) throws {
    if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
        return print("SKIP needs a server on this Mac, and RYM_OFFLINE denies that too")
    }
    let key = "sk-ant-KEY-MARKER"
    let selected = "SELECTED-MARKER a paragraph", copied = "COPIED-MARKER a note"
    let service = Service()
    let url = try service.start()
    defer { service.stop() }
    let page = Page("cloud page")
    defer { page.window.close() }
    // A run that failed can have left one.
    func deleteKey() throws {
        let delete = Process()
        delete.executableURL = URL(filePath: "/usr/bin/security")
        delete.arguments = [
            "delete-generic-password", "-s", "io.github.odumpling.rym.anthropic-test",
        ]
        (delete.standardOutput, delete.standardError) = (Pipe(), Pipe())
        try delete.run()
        while delete.isRunning { pump(0.01) }
    }
    try deleteKey()
    defer { try? deleteKey() }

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
        mode("Cloud", "cloud", "local", "local"), mode("Allowed", "cloud", "remote", "remote"),
        mode("Off", "off", "local", "local"), mode("Local", "local", "local", "local"),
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

    // MARK: The key

    try dictate()
    try expectOffer("RYM has no API key for Anthropic.")
    try check("nothing was sent without a key", service.requests.isEmpty)

    func enter(_ button: String, _ key: String) throws {
        try app.openSettings()
        try app.click(button)
        try waitFor("the password field") {
            app.window.flatMap { find($0) { string($0, kAXSubroleAttribute) == kAXSecureTextFieldSubrole } }
                .map { attribute($0, kAXFocusedAttribute) as? Bool == true } ?? false
        }
        app.paste(key)
        pump(0.7)
        try app.click("Save")
    }
    service.answer(401, #"{"error":{"message":"sk-ant-WRONG-MARKER"}}"#)
    try enter("Add Key…", "sk-ant-WRONG-MARKER")
    try waitFor("the refusal") { shows("so RYM did not save it. RYM has no API key.") }
    service.answer(200, "{}")
    try enter("Add Key…", key)
    try waitFor("the key to work") { shows("The API key works. Your API key is in the keychain") }
    pump(0.5)  // The sheet fades.
    try picture("cloud", rym, .normal)
    try app.click("Test Key")
    try waitFor("the test") { service.requests.count == 3 }
    try waitFor("its result") { shows("The API key works.") }
    for request in service.requests {
        try check("a check sends no text", request.body.isEmpty)
        try check("it asks for the model", request.head.hasPrefix("GET /v1/models/claude-haiku-5-5 "))
    }
    print("PASS a wrong key is not saved, a right one is, and a check sends no text")

    // MARK: Requests

    for (name, allowed) in [("Cloud", false), ("Allowed", true)] {
        try app.setDefault(name)
        service.write("WRITTEN-\(name)")
        let before = service.requests.count
        try dictate()
        try waitFor("the text of \(name)") { page.text.string == "WRITTEN-\(name)" }
        pump(1)
        try check("it is pasted once", page.text.string == "WRITTEN-\(name)")
        try check("one request", service.requests.count == before + 1)
        let request = service.requests.last!
        try check("it has the key",
            request.head.components(separatedBy: "\r\n").contains("Authorization: Bearer \(key)"))
        try check("it has the instructions and the words",
            request.body.contains("PROMPT-MARKER") && request.body.contains(expected))
        for marker in [selected, copied] {
            try check("\(name) sends \(marker): \(allowed)", request.body.contains(marker) == allowed)
        }
        for marker in ["WRITTEN", "ID-", "Cloud", "Allowed", "VOCABULARY", key, NSUserName(), "cloud page"] {
            try check("the request does not have \(marker)", !request.body.contains(marker))
        }
    }
    let sent = service.requests.count
    for name in ["Plain", "Off", "Local"] {
        try app.setDefault(name)
        try dictate()
        try waitFor("the transcript in \(name)") { page.text.string == expected }
    }
    try check("Plain, Off and Local send nothing", service.requests.count == sent)
    print("PASS a request has the words, the instructions and only the extra text that the user allows")

    // MARK: Failures

    try app.setDefault("Cloud")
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
        (401, "does not accept your API key"), (429, "too many requests"), (529, "has a problem"),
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
    try app.openSettings()
    try app.click("Remove Key…")
    try app.click("Remove Key")
    try waitFor("the key to be gone") { shows("Removed. RYM has no API key.") }
    try dictate()
    try expectOffer("RYM has no API key for Anthropic.")
    try check("nothing was sent after the key was removed", service.requests.count == last)
    try rym.quit()
    let files = try contents(of: rym.folder)
    for marker in [key, "WRONG-MARKER", "SELECTED-MARKER", "COPIED-MARKER"] {
        try check("\(marker) is in no file and not in the log", !files.contains(marker))
    }
    print("PASS a removed key is not used, and no file or log has a key or the extra text")
}
