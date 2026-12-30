import AppKit
import ApplicationServices

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func waitFor(_ what: String, timeout: Double = 10, _ done: () throws -> Bool) throws {
    let deadline = Date(timeIntervalSinceNow: timeout)
    while try !done() {
        if Date() > deadline { throw Failure("timed out waiting for \(what)") }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.002))
    }
}

typealias Contents = [[String: Data]]

func readClipboard() -> Contents {
    (NSPasteboard.general.pasteboardItems ?? []).map { item in
        item.types.reduce(into: [:]) { $0[$1.rawValue] = item.data(forType: $1) }
    }
}

func writeClipboard(_ contents: Contents) {
    NSPasteboard.general.clearContents()
    let items = contents.map { types in
        let item = NSPasteboardItem()
        for (type, data) in types { item.setData(data, forType: .init(type)) }
        return item
    }
    if !items.isEmpty { NSPasteboard.general.writeObjects(items) }
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

func element(_ parent: AXUIElement, _ name: String) -> AXUIElement? {
    attribute(parent, name).map { $0 as! AXUIElement }
}

final class Document {
    let url: URL
    let app: NSRunningApplication

    init(url: URL) throws {
        self.url = url
        guard let textEdit = NSWorkspace.shared.urlForApplication(
            withBundleIdentifier: "com.apple.TextEdit")
        else { throw Failure("TextEdit is not installed") }
        var opened: NSRunningApplication?
        NSWorkspace.shared.open(
            [url], withApplicationAt: textEdit, configuration: .init()
        ) { app, _ in DispatchQueue.main.async { opened = app } }
        try waitFor("TextEdit to launch") { opened != nil }
        app = opened!
    }

    var axApp: AXUIElement { AXUIElementCreateApplication(app.processIdentifier) }

    var window: AXUIElement? {
        let windows = attribute(axApp, kAXWindowsAttribute) as? [AXUIElement] ?? []
        return windows.first(where: isOurs)
    }

    func isOurs(_ window: AXUIElement) -> Bool {
        guard let path = attribute(window, kAXDocumentAttribute) as? String else { return false }
        return URL(string: path)?.resolvingSymlinksInPath() == url.resolvingSymlinksInPath()
    }

    /// The text area, only while this document has the keyboard.
    var focusedText: AXUIElement? {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier,
            let window = element(axApp, kAXFocusedWindowAttribute), isOurs(window),
            let focused = element(axApp, kAXFocusedUIElementAttribute),
            attribute(focused, kAXRoleAttribute) as? String == kAXTextAreaRole
        else { return nil }
        return focused
    }

    var focusLost: Failure {
        let front = NSWorkspace.shared.frontmostApplication?.localizedName ?? "nothing"
        var focused: CFTypeRef?
        let error = AXUIElementCopyAttributeValue(
            axApp, kAXFocusedUIElementAttribute as CFString, &focused)
        return Failure(
            "the test document lost focus; frontmost: \(front), focus query: \(error.rawValue)")
    }

    func text() throws -> String {
        guard let area = focusedText else { throw focusLost }
        return attribute(area, kAXValueAttribute) as? String ?? ""
    }

    func close() throws {
        if let window, let button = element(window, kAXCloseButtonAttribute) {
            AXUIElementPerformAction(button, kAXPressAction as CFString)
            try waitFor("the test document to close") { self.window == nil }
        }
        app.terminate()
        try waitFor("TextEdit to quit") { app.isTerminated }
    }
}

let shift: CGKeyCode = 56
let rightOption: CGKeyCode = 61
let rightOptionFlags = CGEventFlags(rawValue: CGEventFlags.maskAlternate.rawValue | 0x40)

func post(_ key: CGKeyCode, down: Bool, flags: CGEventFlags) {
    let event = CGEvent(
        keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: key, keyDown: down)!
    event.flags = flags
    event.post(tap: .cghidEventTap)
}

func hold(in document: Document, while body: () throws -> Void) throws -> Date {
    guard document.focusedText != nil else { throw document.focusLost }
    post(rightOption, down: true, flags: rightOptionFlags)
    defer { post(rightOption, down: false, flags: []) }
    try body()
    return Date()
}

func dictate(_ rym: URL, _ wav: String, _ expected: String) throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    let log = folder.appending(path: "log")
    let transcripts = folder.appending(path: "transcripts")
    let page = folder.appending(path: "rym-test-\(getpid()).txt")
    for file in [log, transcripts, page] { try Data().write(to: file) }
    func logged() -> String { (try? String(contentsOf: log, encoding: .utf8)) ?? "" }

    let process = Process()
    process.executableURL = rym
    process.arguments = ["run", "--audio-file", wav]
    process.standardError = try FileHandle(forWritingTo: log)
    process.standardOutput = try FileHandle(forWritingTo: transcripts)
    var document: Document?
    let previousApp = NSWorkspace.shared.frontmostApplication
    let original = readClipboard()
    defer {
        if process.isRunning { process.terminate() }
        process.waitUntilExit()
        print("--- rym log\n\(logged())---")
        writeClipboard(original)
        var closed = true
        do { try document?.close() } catch {
            closed = false
            print("cleanup: \(error); leaving \(folder.path)")
        }
        if closed { try? FileManager.default.removeItem(at: folder) }
        previousApp?.activate()
    }

    try process.run()
    try waitFor("rym to be ready", timeout: 30) { logged().contains("ready:") || !process.isRunning }
    guard process.isRunning else { throw Failure("rym exited") }

    let clipboard: Contents = [
        [
            "public.utf8-plain-text": Data("keep me \u{1f512}".utf8),
            "public.html": Data("<i>keep me</i>".utf8),
            "com.example.rym-test": Data([0, 255, 1, 254]),
        ],
        ["public.png": Data((0..<4096).map { UInt8($0 % 251) })],
    ]
    writeClipboard(clipboard)
    let count = NSPasteboard.general.changeCount

    let page1 = try Document(url: page)
    document = page1
    try waitFor("the test document to be focused") { page1.focusedText != nil }

    let held = Date()
    let released = try hold(in: page1) {
        try waitFor("the minimum hold") { Date().timeIntervalSince(held) > 0.4 }
    }
    // The second hold starts while the first clip is still being transcribed, so the first
    // paste lands with Option down and must neither pick it up nor cancel the recording.
    var visible = released
    let releasedAgain = try hold(in: page1) {
        try waitFor("the first transcript") { try page1.text() == expected }
        visible = Date()
        try waitFor("the clipboard to be restored") { readClipboard() == clipboard }
        guard NSPasteboard.general.changeCount > count else { throw Failure("clipboard unused") }
    }
    try waitFor("the second transcript") { try page1.text() == expected + expected }
    let visibleAgain = Date()
    try waitFor("the clipboard to be restored again") { readClipboard() == clipboard }

    _ = try hold(in: page1) {
        post(shift, down: true, flags: rightOptionFlags.union(.maskShift))
        post(shift, down: false, flags: rightOptionFlags)
        try waitFor("another key to cancel") { logged().contains("discarded") }
    }
    guard try page1.text() == expected + expected else { throw Failure("the text changed") }
    let printed = try String(contentsOf: transcripts, encoding: .utf8)
    guard printed == "\(expected)\n\(expected)\n" else { throw Failure("stdout was: \(printed)") }

    let ms = [visible.timeIntervalSince(released), visibleAgain.timeIntervalSince(releasedAgain)]
        .map { Int($0 * 1000) }
    print("PASS text exact twice, clipboard byte-identical, other key cancels")
    print("release->text visible: \(ms[0]) ms, \(ms[1]) ms")
}

signal(SIGINT, SIG_IGN)  // Finish within the timeouts so the clipboard is always put back.
signal(SIGHUP, SIG_IGN)

let arguments = CommandLine.arguments
do {
    guard AXIsProcessTrusted() else { throw Failure("needs Accessibility permission") }
    guard NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit").isEmpty
    else { throw Failure("TextEdit is running; quit it first") }
    let expected = try String(contentsOfFile: arguments[3], encoding: .utf8)
        .trimmingCharacters(in: .newlines)
    try dictate(URL(filePath: arguments[1]), arguments[2], expected)
} catch {
    print("FAIL \(error)")
    exit(1)
}
