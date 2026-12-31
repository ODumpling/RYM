import AppKit
import ApplicationServices
import Carbon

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

    func focus() throws {
        app.activate()
        if let window { AXUIElementPerformAction(window, kAXRaiseAction as CFString) }
        try waitFor("\(url.lastPathComponent) to be focused") { focusedText != nil }
    }

    func close() throws {
        if let window, let button = element(window, kAXCloseButtonAttribute) {
            AXUIElementPerformAction(button, kAXPressAction as CFString)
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
    RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.3))
    try body()
}

/// A window of this process that takes the keyboard and shows no typed text.
func show(_ view: NSView) throws -> NSWindow {
    NSApplication.shared.setActivationPolicy(.regular)
    let window = NSWindow(
        contentRect: NSRect(x: 200, y: 200, width: 300, height: 80), styleMask: [.titled],
        backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.title = "rym test"
    window.contentView = view
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(view)
    NSApplication.shared.activate(ignoringOtherApps: true)
    try waitFor("the test window to be focused") {
        while let event = NSApplication.shared.nextEvent(
            matching: .any, until: nil, inMode: .default, dequeue: true)
        { NSApplication.shared.sendEvent(event) }
        return window.isKeyWindow
            && NSWorkspace.shared.frontmostApplication?.processIdentifier == getpid()
    }
    return window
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

func hold(in document: Document?, while body: () throws -> Void) throws -> Date {
    if let document, document.focusedText == nil { throw document.focusLost }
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
    let otherPage = folder.appending(path: "rym-test-\(getpid())-other.txt")
    for file in [log, transcripts, page, otherPage] { try Data().write(to: file) }
    func logged() -> String { (try? String(contentsOf: log, encoding: .utf8)) ?? "" }

    let process = Process()
    process.executableURL = rym
    process.arguments = ["run", "--audio-file", wav]
    process.standardError = try FileHandle(forWritingTo: log)
    process.standardOutput = try FileHandle(forWritingTo: transcripts)
    var documents: [Document] = []
    let previousApp = NSWorkspace.shared.frontmostApplication
    let original = readClipboard()
    defer {
        if process.isRunning { process.terminate() }
        process.waitUntilExit()
        print("--- rym log\n\(logged())---")
        writeClipboard(original)
        var closed = true
        do {
            for document in documents { try document.close() }
            if let app = documents.first?.app {
                app.terminate()
                try waitFor("TextEdit to quit") { app.isTerminated }
            }
        } catch {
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
    documents.append(page1)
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
    print("PASS text exact twice, clipboard byte-identical, other key cancels")

    func dictateOnce(in document: Document?, while body: () throws -> Void = {}) throws {
        let held = Date()
        _ = try hold(in: document) {
            try body()
            try waitFor("the minimum hold") { Date().timeIntervalSince(held) > 0.4 }
        }
    }
    func logCount(_ line: String) -> Int { logged().components(separatedBy: line).count - 1 }

    var text = expected + expected
    for id in ["com.apple.keylayout.US", "com.apple.keylayout.Dvorak"] {
        try with(layout: id) {
            try dictateOnce(in: page1)
            text += expected
            try waitFor("the transcript with \(id)") { try page1.text() == text }
            try waitFor("the clipboard to be restored") { readClipboard() == clipboard }
        }
    }
    try waitFor("every paste to be confirmed") { logCount("release->pasted") == 4 }
    print("PASS US and Dvorak layouts, every paste confirmed")

    let page2 = try Document(url: otherPage)
    documents.append(page2)
    // Its window can open late and take the focus back.
    try waitFor("the other document to be focused") { page2.focusedText != nil }
    try page1.focus()
    let untouched = NSPasteboard.general.changeCount
    let recordings = logCount("recording,")
    try dictateOnce(in: page1) {
        try waitFor("the recording") { logCount("recording,") > recordings }
        try page2.focus()
    }
    try waitFor("the paste to be skipped") { logCount("not pasted: the focus changed") == 1 }
    guard try page2.text() == "", NSPasteboard.general.changeCount == untouched
    else { throw Failure("pasted into the wrong document") }
    try page1.focus()
    guard try page1.text() == text else { throw Failure("pasted after the focus changed") }
    guard try String(contentsOf: transcripts, encoding: .utf8).split(separator: "\n").count == 5
    else { throw Failure("the skipped text was not printed") }
    print("PASS nothing pasted after the focus moved to another document")

    let secure = try show(NSSecureTextField())
    let output = Pipe()
    let paste = Process()
    paste.executableURL = rym
    paste.arguments = ["paste", "secret"]
    paste.standardError = output
    try paste.run()
    try waitFor("the paste into a password field to end") { !paste.isRunning }
    let message = String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
    secure.close()
    guard message.contains("password field"), NSPasteboard.general.changeCount == untouched
    else { throw Failure("password field: \(message)") }
    print("PASS nothing pasted into a password field")

    let plain = try show(NSView())
    defer { plain.close() }
    try dictateOnce(in: nil)
    try waitFor("the text on the clipboard") {
        NSPasteboard.general.string(forType: .string) == expected
    }
    kill(process.processIdentifier, SIGINT)
    try waitFor("rym to quit") { !process.isRunning }
    guard process.terminationStatus == 0, logCount("cannot confirm") == 1, readClipboard() == clipboard
    else { throw Failure("quit during a paste: \(process.terminationStatus)") }
    print("PASS unconfirmed paste reported, clipboard byte-identical after Ctrl-C during it")

    let ms = [visible.timeIntervalSince(released), visibleAgain.timeIntervalSince(releasedAgain)]
        .map { Int($0 * 1000) }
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
