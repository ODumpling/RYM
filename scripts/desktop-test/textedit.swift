import AppKit
import ApplicationServices
import Carbon

/// A document in TextEdit, which must not run yet.
final class Document: Target {
    let url: URL
    let app: NSRunningApplication
    var name: String { url.lastPathComponent }
    var hasKeyboard: Bool { focusedText != nil }

    init(url: URL) throws {
        self.url = url
        guard let textEdit = NSWorkspace.shared.urlForApplication(
            withBundleIdentifier: "com.apple.TextEdit")
        else { throw Failure("TextEdit is not installed") }
        var opened: NSRunningApplication?
        NSWorkspace.shared.open(
            [url], withApplicationAt: textEdit, configuration: .init()
        ) { app, _ in DispatchQueue.main.async { opened = app } }
        try waitFor("TextEdit to launch", timeout: 30) { opened != nil }
        app = opened!
        ours.insert(app.processIdentifier)
    }

    var axApp: AXUIElement { AXUIElementCreateApplication(app.processIdentifier) }

    var window: AXUIElement? { windows(axApp).first(where: isOurs) }

    func isOurs(_ window: AXUIElement) -> Bool {
        guard let path = string(window, kAXDocumentAttribute) else { return false }
        return URL(string: path)?.resolvingSymlinksInPath() == url.resolvingSymlinksInPath()
    }

    /// The text area, only while this document has the keyboard.
    var focusedText: AXUIElement? {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier,
            let window = element(axApp, kAXFocusedWindowAttribute), isOurs(window),
            let focused = element(axApp, kAXFocusedUIElementAttribute),
            string(focused, kAXRoleAttribute) == kAXTextAreaRole
        else { return nil }
        return focused
    }

    func text() throws -> String {
        try checkKeyboard(self)
        return focusedText.flatMap { string($0, kAXValueAttribute) } ?? ""
    }

    func focus() throws {
        app.activate()
        // macOS can refuse that while RYM is in front.
        AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        if let window { AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
        try waitFor("\(name) to be focused") { hasKeyboard }
    }

    func close() throws {
        if let window, let button = element(window, kAXCloseButtonAttribute) {
            press(button)
            try waitFor("the test document to close") { self.window == nil }
        }
    }
}

func layout(_ id: String) throws -> TISInputSource {
    let filter = [kTISPropertyInputSourceID!: id] as CFDictionary
    let found = TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource]
    guard let layout = found?.first else { throw Failure("no layout \(id)") }
    return layout
}

/// Runs `body` with another keyboard layout, then selects the user's own again.
func with(layout id: String, _ body: () throws -> Void) throws {
    let original = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
    let other = try layout(id)
    let property = TISGetInputSourceProperty(other, kTISPropertyInputSourceIsEnabled)!
    let wasEnabled = Unmanaged<CFBoolean>.fromOpaque(property).takeUnretainedValue()
    if !CFBooleanGetValue(wasEnabled) { TISEnableInputSource(other) }
    defer {
        TISSelectInputSource(original)
        if !CFBooleanGetValue(wasEnabled) { TISDisableInputSource(other) }
    }
    guard TISSelectInputSource(other) == noErr else { throw Failure("cannot select \(id)") }
    // Let the other apps hear of the change.
    pump(0.3)
    try body()
}

/// Dictates into a disposable TextEdit document, and into windows that must not get the text.
func testTextEdit(_ host: RYM.Host, _ wav: URL, _ expected: String) throws {
    try check(
        "TextEdit is not running; quit it first",
        NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit").isEmpty)
    let folder = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    var documents: [Document] = []
    defer {
        let before = leftovers.count
        func attempt(_ body: () throws -> Void) {
            do { try body() } catch { leftovers.append("\(error), in \(folder.path)") }
        }
        for document in documents { attempt { try document.close() } }
        if let app = documents.first?.app {
            app.terminate()
            attempt { try waitFor("TextEdit to quit") { app.isTerminated } }
        }
        if leftovers.count == before { try? FileManager.default.removeItem(at: folder) }
    }
    let rym = try RYM(host, hears: wav)
    defer { rym.stop() }
    try rym.start()

    let clipboard: Contents = [
        [
            Entry(type: "public.utf8-plain-text", data: Data("keep me \u{1f512}".utf8)),
            Entry(type: "public.html", data: Data("<i>keep me</i>".utf8)),
            Entry(type: "com.example.rym-test", data: Data([0, 255, 1, 254])),
        ],
        [Entry(type: "public.png", data: Data((0..<4096).map { UInt8($0 % 251) }))],
    ]
    writeClipboard(clipboard)
    let count = NSPasteboard.general.changeCount
    func waitForClipboard() throws {
        try waitFor("the clipboard to be restored") { readClipboard() == clipboard }
    }

    func open(_ name: String) throws -> Document {
        let url = folder.appending(path: "\(name)-\(getpid()).txt")
        try Data().write(to: url)
        let document = try Document(url: url)
        documents.append(document)
        // Its window can open late and take the focus back.
        try waitFor("\(name) to be focused") { document.hasKeyboard }
        return document
    }
    let page = try open("first")

    func dictate(in target: Target, while body: () throws -> Void = {}) throws {
        try hold(in: target) {
            let held = Date()
            try body()
            try waitFor("the minimum hold") { Date().timeIntervalSince(held) > 0.4 }
        }
    }

    try dictate(in: page)
    // The second hold starts while the first clip is still being transcribed, so the first
    // paste lands with Option down and must neither pick it up nor cancel the recording.
    let released = try hold(in: page) {
        try waitFor("the first transcript") { try page.text() == expected }
        try waitForClipboard()
        try check("RYM used the clipboard", NSPasteboard.general.changeCount > count)
    }
    var text = expected + expected
    try waitFor("the second transcript") { try page.text() == text }
    let visible = Date().timeIntervalSince(released)
    try waitForClipboard()
    print("PASS back to back: text exact twice, clipboard byte-identical")

    let used = NSPasteboard.general.changeCount
    try rym.logs("discarded") {
        try hold(in: page) {
            tap(shift, with: rightOption.flags!)
            try waitFor("another key to cancel") { rym.count("discarded") == 1 }
        }
    }
    try rym.logs("discarded") { try hold(in: page) { pump(0.1) } }
    // Longer than a take needs to arrive.
    pump(1.5)
    try check("no text came from a cancelled take or a tap", try page.text() == text)
    try check("they left the clipboard alone", NSPasteboard.general.changeCount == used)
    print("PASS another key cancels, and a short tap does nothing")

    for id in ["com.apple.keylayout.US", "com.apple.keylayout.Dvorak"] {
        try with(layout: id) {
            try dictate(in: page)
            text += expected
            try waitFor("the transcript with \(id)") { try page.text() == text }
            try waitForClipboard()
        }
    }
    try waitFor("every paste to be confirmed") { rym.count("release->pasted") == 4 }
    print("PASS US and Dvorak layouts, every paste confirmed")

    let other = try open("second")
    try page.focus()
    let untouched = NSPasteboard.general.changeCount
    try rym.logs("not pasted: the focus changed") {
        let recordings = rym.count("recording,")
        try dictate(in: page) {
            try waitFor("the recording") { rym.count("recording,") > recordings }
            try other.focus()
        }
    }
    try check("the other document stays empty", try other.text() == "")
    try page.focus()
    try check("the first document stays the same", try page.text() == text)
    let secure = Page("password", NSSecureTextField())
    defer { secure.window.close() }
    try secure.focus()
    try rym.logs("not pasted: this is a password field") { try dictate(in: secure) }
    if host == .cli {
        let paste = Process()
        let errors = Pipe()
        paste.executableURL = host.url
        paste.arguments = ["paste", "secret"]
        paste.standardError = errors
        try checkKeyboard(secure)
        try paste.run()
        defer {
            // It ignores SIGTERM until the paste ends.
            if paste.isRunning { kill(paste.processIdentifier, SIGKILL) }
            paste.waitUntilExit()
        }
        try waitFor("rym paste to end") { !paste.isRunning }
        let message = String(decoding: errors.fileHandleForReading.availableData, as: UTF8.self)
        try check("rym paste refuses a password field: \(message)", message.contains("password field"))
    }
    secure.window.close()
    try check("the clipboard was not used", NSPasteboard.general.changeCount == untouched)
    print("PASS nothing pasted after a change of focus, or into a password field")

    let quiet = Page("quiet", Quiet())
    defer { quiet.window.close() }
    try quiet.focus()
    func dictateUnconfirmed(_ body: () throws -> Void) throws {
        try dictate(in: quiet)
        try waitFor("the text on the clipboard") {
            NSPasteboard.general.string(forType: .string) == expected
        }
        try body()
    }
    let copied = [[Entry(type: "public.utf8-plain-text", data: Data("copied meanwhile".utf8))]]
    try rym.logs("cannot confirm") { try dictateUnconfirmed { writeClipboard(copied) } }
    try check("what the user copied during the paste is kept", readClipboard() == copied)
    writeClipboard(clipboard)
    try rym.logs("cannot confirm") { try dictateUnconfirmed {} }
    try waitForClipboard()
    try page.focus()
    try dictate(in: page)
    text += expected
    try waitFor("the transcript after a failed paste") { try page.text() == text }
    try waitForClipboard()
    print("PASS after a failed paste the clipboard returns, or a newer copy stays, and the next take works")

    try quiet.focus()
    try dictateUnconfirmed { try rym.quit() }
    try check("the clipboard is byte-identical after RYM quit", readClipboard() == clipboard)
    try check("RYM reports the paste it quit during", rym.count("cannot confirm") == 3)
    let printed = host == .cli ? String(repeating: expected + "\n", count: 10) : ""
    try check("each text was printed only by the tool, once: \(rym.printed)", rym.printed == printed)
    try check("the log has no text", !rym.log.contains(expected))
    print("PASS quitting during a paste restores the clipboard")

    let silence = folder.appending(path: "silence.wav")
    try write([Int16](repeating: 0, count: 32_000), to: silence)
    let deaf = try RYM(host, hears: silence)
    defer { deaf.stop() }
    try deaf.start()
    try page.focus()
    let before = NSPasteboard.general.changeCount
    try deaf.logs("no speech") { try dictate(in: page) }
    pump(0.5)
    try check("silence adds no text", try page.text() == text)
    try check("silence leaves the clipboard alone", NSPasteboard.general.changeCount == before)
    print("PASS silence inserts nothing")
    print("     release->text visible in TextEdit: \(Int(visible * 1000)) ms")
}
