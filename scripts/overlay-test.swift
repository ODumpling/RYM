import AppKit
import ApplicationServices

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

let app = NSApplication.shared

/// Handles this app's own events for a while, or until `done`.
@discardableResult
func pump(_ seconds: Double, until done: () throws -> Bool) rethrows -> Bool {
    let deadline = Date(timeIntervalSinceNow: seconds)
    while Date() < deadline {
        if try done() { return true }
        let step = Date(timeIntervalSinceNow: 0.002)
        if let event = app.nextEvent(matching: .any, until: step, inMode: .default, dequeue: true) {
            app.sendEvent(event)
        }
    }
    return false
}

func pump(_ seconds: Double) { pump(seconds) { false } }

func waitFor(_ what: String, timeout: Double = 10, _ done: () throws -> Bool) throws {
    if try !pump(timeout, until: done) { throw Failure("timed out waiting for \(what)") }
}

func check(_ what: String, _ holds: Bool) throws {
    if !holds { throw Failure("not true: \(what)") }
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

/// The overlay as other apps, the window server and a screen reader see it.
struct Overlay {
    let pid: pid_t

    /// Its frame while it is on the screen, from the top left of the main display. The menu bar
    /// item has the same window level, but is narrow.
    var frame: CGRect? {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID)
        for window in windows as? [[String: Any]] ?? []
        where window[kCGWindowOwnerPID as String] as? pid_t == pid
            && window[kCGWindowLayer as String] as? Int == NSWindow.Level.statusBar.rawValue
        {
            let bounds = window[kCGWindowBounds as String] as! CFDictionary
            if let frame = CGRect(dictionaryRepresentation: bounds), frame.width > 80 { return frame }
        }
        return nil
    }

    var elements: [AXUIElement] {
        func below(_ element: AXUIElement) -> [AXUIElement] {
            let children = attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
            return [element] + children.flatMap(below)
        }
        let windows = attribute(AXUIElementCreateApplication(pid), kAXWindowsAttribute)
        return (windows as? [AXUIElement] ?? []).flatMap(below)
    }

    var text: String {
        elements.filter { attribute($0, kAXRoleAttribute) as? String == kAXStaticTextRole }
            .compactMap { attribute($0, kAXValueAttribute) as? String }.joined(separator: " ")
    }

    /// Clicks a button with the mouse, then puts the pointer back.
    func click(_ name: String) throws {
        let button = elements.first { element in
            let names = [kAXTitleAttribute, kAXDescriptionAttribute].map {
                attribute(element, $0) as? String
            }
            return attribute(element, kAXRoleAttribute) as? String == kAXButtonRole
                && names.contains(name)
        }
        guard let button, let position = attribute(button, kAXPositionAttribute),
            let size = attribute(button, kAXSizeAttribute)
        else { throw Failure("no button \(name) in: \(text)") }
        var (origin, extent) = (CGPoint.zero, CGSize.zero)
        AXValueGetValue(position as! AXValue, .cgPoint, &origin)
        AXValueGetValue(size as! AXValue, .cgSize, &extent)
        let center = CGPoint(x: origin.x + extent.width / 2, y: origin.y + extent.height / 2)
        try check("the button is on the overlay", frame?.contains(center) == true)
        let pointer = CGEvent(source: nil)!.location
        for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
            CGEvent(
                mouseEventSource: nil, mouseType: type, mouseCursorPosition: center,
                mouseButton: .left)!.post(tap: .cghidEventTap)
            pump(0.03)
        }
        CGWarpMouseCursorPosition(pointer)
    }
}

/// A window of this app with a text cursor. It records every loss of the keyboard.
final class Page {
    let window: NSWindow
    let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 600, height: 300))
    private(set) var losses = 0

    init(on screen: NSScreen, title: String) {
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 300),
            styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = .fullScreenPrimary
        window.title = title
        window.contentView = view
        let area = screen.visibleFrame
        window.setFrameOrigin(NSPoint(x: area.midX - 300, y: area.midY - 150))
        for (name, object) in [
            (NSWindow.didResignKeyNotification, window as AnyObject),
            (NSApplication.didResignActiveNotification, app),
        ] {
            NotificationCenter.default.addObserver(forName: name, object: object, queue: nil) {
                [weak self] _ in self?.losses += 1
            }
        }
    }

    var hasKeyboard: Bool {
        app.isActive && window.isKeyWindow && window.firstResponder === view
            && NSWorkspace.shared.frontmostApplication?.processIdentifier == getpid()
    }

    func focus() throws {
        app.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)
        try waitFor("\(window.title) to be focused") { hasKeyboard }
        // Other apps see the change up to 100 ms later, which is still sooner than a user acts.
        pump(0.3)
        losses = 0
    }

    func checkFocus(_ when: String) throws {
        try check("the text cursor stays \(when)", hasKeyboard && losses == 0)
    }

    /// Whether `frame`, from the top left of the main display, is on the display of this page.
    func shares(_ frame: CGRect) -> Bool {
        let top = NSScreen.screens[0].frame.maxY
        let center = NSPoint(x: frame.midX, y: top - frame.midY)
        return window.screen?.frame.contains(center) == true
    }
}

let (rightOption, f13, escape): (CGKeyCode, CGKeyCode, CGKeyCode) = (61, 105, 53)
let rightOptionFlags = CGEventFlags(rawValue: CGEventFlags.maskAlternate.rawValue | 0x40)

func post(_ key: CGKeyCode, down: Bool, flags: CGEventFlags) {
    let source = CGEventSource(stateID: .hidSystemState)
    let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)!
    event.flags = flags
    event.post(tap: .cghidEventTap)
}

func press(_ key: CGKeyCode, in page: Page) throws {
    try check("\(page.window.title) has the keyboard", page.hasKeyboard)
    post(key, down: true, flags: [])
    post(key, down: false, flags: [])
}

func hold<T>(in page: Page, while body: () throws -> T) throws -> T {
    try check("\(page.window.title) has the keyboard", page.hasKeyboard)
    post(rightOption, down: true, flags: rightOptionFlags)
    defer { post(rightOption, down: false, flags: []) }
    return try body()
}

/// Without this menu, Command-V does nothing in this app.
func addPasteMenu() {
    let edit = NSMenu(title: "Edit")
    edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    app.mainMenu = NSMenu()
    let item = app.mainMenu!.addItem(withTitle: "Edit", action: nil, keyEquivalent: "")
    item.submenu = edit
}

func test(_ rym: URL, _ wav: String, _ expected: String, _ shots: String?) throws {
    let clipboard = NSPasteboard.general
    let copied = (clipboard.pasteboardItems ?? []).map { item in
        item.types.map { ($0, item.data(forType: $0)) }
    }
    let previousApp = NSWorkspace.shared.frontmostApplication
    let folder = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString)")
    let models = folder.appending(path: "models")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    try FileManager.default.createSymbolicLink(
        at: models,
        withDestinationURL: URL.applicationSupportDirectory.appending(path: "rym/models"))
    let settings = folder.appending(path: "settings")
    try FileManager.default.createDirectory(at: settings, withIntermediateDirectories: false)
    try Data(#"{"hold": "Right Option", "toggle": "F13"}"#.utf8)
        .write(to: settings.appending(path: "shortcuts.json"))

    let process = Process()
    process.executableURL = rym
    process.environment = ProcessInfo.processInfo.environment.merging([
        "RYM_DATA_DIR": folder.path, "RYM_AUDIO_FILE": wav,
    ]) { $1 }
    defer {
        process.terminate()
        process.waitUntilExit()
        clipboard.clearContents()
        clipboard.writeObjects(
            copied.map { types in
                let item = NSPasteboardItem()
                for case (let type, let data?) in types { item.setData(data, forType: type) }
                return item
            })
        try? FileManager.default.removeItem(at: folder)
        previousApp?.activate()
    }

    func shot(_ name: String, _ page: Page) throws {
        guard let shots, let screen = page.window.screen else { return }
        let display = NSScreen.screens.firstIndex(of: screen)! + 1
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-D", "\(display)", "\(shots)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    app.setActivationPolicy(.regular)
    addPasteMenu()
    app.finishLaunching()
    let page = Page(on: NSScreen.screens[0], title: "first page")
    defer { page.window.close() }
    try page.focus()
    try process.run()
    let overlay = Overlay(pid: process.processIdentifier)

    /// Dictates once and returns the time from the press to the overlay on the screen.
    func dictate(_ name: String, in page: Page) throws -> Int {
        let before = page.view.string
        let cursor = page.view.selectedRange()
        var latency = 0.0
        try hold(in: page) {
            let pressed = Date()
            try waitFor("the overlay in \(name)", timeout: 3) { overlay.frame != nil }
            latency = Date().timeIntervalSince(pressed)
            try page.checkFocus("when the overlay appears in \(name)")
            try waitFor("the elapsed time in \(name)", timeout: 4) {
                overlay.text == "Recording 0:01"
            }
            try check("the overlay is on the display in use", page.shares(overlay.frame!))
            try check("the cursor did not move", page.view.selectedRange() == cursor)
            try shot(name, page)
        }
        try waitFor("the processing state in \(name)", timeout: 3) {
            overlay.text == "Transcribing…"
        }
        try waitFor("the text in \(name)") { page.view.string == before + expected }
        try waitFor("the overlay to go in \(name)", timeout: 3) { overlay.frame == nil }
        try page.checkFocus("when the overlay goes in \(name)")
        return Int(latency * 1000)
    }

    // The first holds do nothing while the app still loads the model.
    try waitFor("the app to listen", timeout: 30) {
        try hold(in: page) { pump(0.2) { overlay.frame != nil } }
    }
    try waitFor("the overlay to go after a cancel") { overlay.frame == nil }
    try page.checkFocus("after a cancelled take")
    print("PASS a cancelled take leaves nothing on the screen")

    try press(f13, in: page)
    try waitFor("a hands-free take") { overlay.text == "Recording 0:01" }
    try press(escape, in: page)
    try waitFor("the overlay to go after Escape", timeout: 3) { overlay.frame == nil }
    try press(f13, in: page)
    try waitFor("another hands-free take") { overlay.text == "Recording 0:01" }
    try press(f13, in: page)
    try waitFor("the text of a hands-free take") { page.view.string == expected }
    try waitFor("the overlay to go after it", timeout: 3) { overlay.frame == nil }
    try page.checkFocus("during hands-free takes")
    print("PASS a hands-free take shows until it ends or Escape cancels it")

    let normal = try dictate("window", in: page)
    page.window.toggleFullScreen(nil)
    try waitFor("full screen") { page.window.styleMask.contains(.fullScreen) }
    pump(1.5)
    try page.focus()
    let full = try dictate("full screen", in: page)
    page.window.toggleFullScreen(nil)
    try waitFor("the window") { !page.window.styleMask.contains(.fullScreen) }
    pump(1.5)
    try page.focus()
    print("PASS focus and cursor stay in a window and in full screen")
    print("press->overlay visible: \(normal) ms, \(full) ms in full screen")

    // The second take starts on the other display while the first is transcribed. The first cannot
    // be pasted, because the focus moved, and must wait behind the newer recording.
    let screens = NSScreen.screens
    let other = Page(on: screens[screens.count - 1], title: "second page")
    defer { other.window.close() }
    try hold(in: page) {
        try waitFor("the first take") { overlay.text == "Recording 0:01" }
        try other.focus()
    }
    try hold(in: other) {
        try waitFor("the second take on its display", timeout: 1) {
            overlay.text == "Recording 0:00" && overlay.frame.map(other.shares) == true
        }
        // Longer than the first take needs to fail.
        try pump(3.5) {
            try check("the newer recording stays: \(overlay.text)", overlay.text.hasPrefix("Recording"))
            return false
        }
        try shot("second display", other)
    }
    try waitFor("the second text") { other.view.string == expected }
    try waitFor("the notice about the first take", timeout: 4) {
        overlay.text.hasPrefix("Not pasted")
    }
    try other.checkFocus("next to a notice")
    try shot("not pasted", other)
    try overlay.click("Copy")
    try waitFor("the notice to go after Copy", timeout: 3) { overlay.frame == nil }
    try check("the text was copied", clipboard.string(forType: .string) == expected)
    try other.checkFocus("after a click on Copy")
    print("PASS back-to-back takes on \(screens.count) display(s), and Copy keeps the focus")

    // A plain view takes the keyboard and shows no text, so the paste cannot be confirmed.
    let plain = Page(on: screens[0], title: "plain page")
    defer { plain.window.close() }
    try plain.focus()
    plain.view.setAccessibilityElement(false)
    plain.view.isEditable = false
    try hold(in: plain) { try waitFor("a take") { overlay.text == "Recording 0:01" } }
    try waitFor("the notice", timeout: 6) { overlay.text.hasPrefix("Paste not confirmed") }
    try shot("not confirmed", plain)
    try overlay.click("Dismiss")
    try waitFor("the notice to go after Dismiss", timeout: 3) { overlay.frame == nil }
    try plain.checkFocus("after a click on Dismiss")
    try hold(in: plain) { try waitFor("a take") { overlay.text == "Recording 0:01" } }
    try waitFor("the notice", timeout: 6) { overlay.text.hasPrefix("Paste not confirmed") }
    let appeared = Date()
    try waitFor("the notice to go by itself", timeout: 12) { overlay.frame == nil }
    let stayed = Date().timeIntervalSince(appeared)
    try check("the notice stays about 8 s: \(stayed)", (7...10).contains(stayed))
    try plain.checkFocus("when a notice expires")
    print("PASS an unconfirmed paste offers Copy and Dismiss and goes by itself")
}

signal(SIGINT, SIG_IGN)  // Finish within the timeouts so that everything is put back.
signal(SIGHUP, SIG_IGN)

let arguments = CommandLine.arguments
do {
    guard AXIsProcessTrusted() else { throw Failure("needs Accessibility permission") }
    let expected = try String(contentsOfFile: arguments[3], encoding: .utf8)
        .trimmingCharacters(in: .newlines)
    try test(
        URL(filePath: arguments[1]), arguments[2], expected,
        arguments.count > 4 ? arguments[4] : nil)
} catch {
    print("FAIL \(error)")
    exit(1)
}
