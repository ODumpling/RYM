import AppKit
import ApplicationServices
import Carbon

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

func waitFor(
    _ what: @autoclosure () -> String, timeout: Double = 10, _ done: () throws -> Bool
) throws {
    if try !pump(timeout, until: done) { throw Failure("timed out waiting for \(what())") }
}

func check(_ what: String, _ holds: Bool) throws {
    if !holds { throw Failure("not true: \(what)") }
}

// MARK: Clipboard

struct Entry: Equatable {
    let type: String
    let data: Data
}

typealias Contents = [[Entry]]

func readClipboard() -> Contents {
    (NSPasteboard.general.pasteboardItems ?? []).map { item in
        item.types.compactMap { type in
            item.data(forType: type).map { Entry(type: type.rawValue, data: $0) }
        }
    }
}

func writeClipboard(_ contents: Contents) {
    NSPasteboard.general.clearContents()
    let items = contents.map { entries in
        let item = NSPasteboardItem()
        for entry in entries { item.setData(entry.data, forType: .init(entry.type)) }
        return item
    }
    if !items.isEmpty { NSPasteboard.general.writeObjects(items) }
}

// MARK: Accessibility

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

func string(_ element: AXUIElement, _ name: String) -> String? { attribute(element, name) as? String }

func element(_ parent: AXUIElement, _ name: String) -> AXUIElement? {
    attribute(parent, name).map { $0 as! AXUIElement }
}

func windows(_ app: AXUIElement) -> [AXUIElement] {
    attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
}

func children(_ element: AXUIElement) -> [AXUIElement] {
    attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}

/// The element and everything in it.
func tree(_ element: AXUIElement) -> [AXUIElement] { [element] + children(element).flatMap(tree) }

/// The first match in the element. Stops there, because each question to another app takes time.
func find(_ element: AXUIElement, _ matches: (AXUIElement) -> Bool) -> AXUIElement? {
    if matches(element) { return element }
    for child in children(element) {
        if let found = find(child, matches) { return found }
    }
    return nil
}

func texts(_ elements: [AXUIElement]) -> [String] {
    elements.filter { string($0, kAXRoleAttribute) == kAXStaticTextRole }
        .compactMap { string($0, kAXValueAttribute) }
}

func isNamed(_ name: String, _ element: AXUIElement) -> Bool {
    [kAXTitleAttribute, kAXDescriptionAttribute].contains { string(element, $0) == name }
}

func press(_ element: AXUIElement) { AXUIElementPerformAction(element, kAXPressAction as CFString) }

/// Clicks with the mouse, then puts the pointer back.
func clickWithMouse(_ button: AXUIElement, in frame: CGRect?) throws {
    guard let position = attribute(button, kAXPositionAttribute),
        let size = attribute(button, kAXSizeAttribute)
    else { throw Failure("the button is not on the screen") }
    var (origin, extent) = (CGPoint.zero, CGSize.zero)
    AXValueGetValue(position as! AXValue, .cgPoint, &origin)
    AXValueGetValue(size as! AXValue, .cgSize, &extent)
    let center = CGPoint(x: origin.x + extent.width / 2, y: origin.y + extent.height / 2)
    try check("the button is in its window", frame?.contains(center) == true)
    let pointer = CGEvent(source: nil)!.location
    for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(
            mouseEventSource: nil, mouseType: type, mouseCursorPosition: center,
            mouseButton: .left)!.post(tap: .cghidEventTap)
        pump(0.03)
    }
    CGWarpMouseCursorPosition(pointer)
}

// MARK: Keys

/// What a check could not put back.
var leftovers: [String] = []

struct Key {
    let name: String
    let code: CGKeyCode
    /// The general and the device flag. `nil` for a key that is not a modifier.
    var flags: UInt64?
}

let modifiers = [
    Key(name: "Left Control", code: 59, flags: 0x40001),
    Key(name: "Left Shift", code: 56, flags: 0x20002),
    Key(name: "Right Shift", code: 60, flags: 0x20004),
    Key(name: "Left Command", code: 55, flags: 0x100008),
    Key(name: "Right Command", code: 54, flags: 0x100010),
    Key(name: "Left Option", code: 58, flags: 0x80020),
    Key(name: "Right Option", code: 61, flags: 0x80040),
    Key(name: "Right Control", code: 62, flags: 0x42000),
    Key(name: "Fn", code: 63, flags: 0x800000),
]
// Not F14 and F15, because macOS dims the screen with them.
let functions = [
    Key(name: "F13", code: 105), Key(name: "F16", code: 106), Key(name: "F17", code: 64),
    Key(name: "F18", code: 79), Key(name: "F19", code: 80), Key(name: "F20", code: 90),
]
func key(_ name: String) -> Key { (modifiers + functions).first { $0.name == name }! }
let escape = Key(name: "Escape", code: 53), tab = Key(name: "Tab", code: 48)
let space = Key(name: "Space", code: 49), letter = Key(name: "K", code: 40)
let rightOption = key("Right Option"), leftOption = key("Left Option"), shift = key("Left Shift")
let rightCommand = key("Right Command"), f13 = key("F13")

/// The processes that may get a key. Everything else on this Mac is the user's.
var ours: Set<pid_t> = [getpid()]
var withheld = 0
/// The keys that this process holds down.
var pressed: [CGKeyCode: Key] = [:]
/// Someone else's keys cancel a hold, so a failure names them.
var otherKeys = 0

func watchForOtherKeys() {
    let watch = CGEvent.tapCreate(
        tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
        eventsOfInterest: 1 << CGEventType.keyDown.rawValue | 1 << CGEventType.flagsChanged.rawValue,
        callback: { _, _, event, _ in
            if !ours.contains(pid_t(event.getIntegerValueField(.eventSourceUnixProcessID))) {
                otherKeys += 1
            }
            return nil
        }, userInfo: nil)
    guard let watch else { return }
    CFRunLoopAddSource(
        CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, watch, 0), .commonModes)
}

/// The process that gets what is typed, or 0 if macOS does not say. A panel such as Siri has the keyboard without being in front.
func keyboardOwner() -> pid_t {
    var pid: pid_t = 0
    if let focused = element(AXUIElementCreateSystemWide(), kAXFocusedApplicationAttribute) {
        AXUIElementGetPid(focused, &pid)
    }
    return pid
}

var lastCommand = Date.distantPast

func post(_ key: Key, down: Bool, repeats: Bool = false, with held: UInt64 = 0) {
    if down, let flags = key.flags, CGEventFlags(rawValue: flags).contains(.maskCommand) {
        // Pressed twice in a row, a Command key opens Type to Siri, which takes the keyboard.
        pump(0.8 - Date().timeIntervalSince(lastCommand))
        lastCommand = Date()
    }
    if down {
        guard ours.contains(keyboardOwner()) else {
            withheld += 1
            return
        }
        pressed[key.code] = key
    } else if pressed.removeValue(forKey: key.code) == nil {
        return
    }
    let source = CGEventSource(stateID: .hidSystemState)
    let event = CGEvent(keyboardEventSource: source, virtualKey: key.code, keyDown: down)!
    event.flags = CGEventFlags(rawValue: held | (down ? key.flags ?? 0 : 0))
    if repeats { event.setIntegerValueField(.keyboardEventAutorepeat, value: 1) }
    event.post(tap: .cghidEventTap)
}

func tap(_ key: Key, with held: UInt64 = 0) {
    post(key, down: true, with: held)
    pump(0.04)
    post(key, down: false, with: held)
}

func releaseEveryKey() {
    for key in pressed.values { post(key, down: false) }
}

// MARK: Where text goes

protocol Target {
    var name: String { get }
    var hasKeyboard: Bool { get }
}

/// For a failure.
var whoHasTheKeyboard: String {
    let owner = NSRunningApplication(processIdentifier: keyboardOwner())?.localizedName ?? "nothing"
    let front = NSWorkspace.shared.frontmostApplication?.localizedName ?? "nothing"
    return "in front: \(front), with the keyboard: \(owner)"
}

func checkKeyboard(_ target: Target) throws {
    try check(
        "\(target.name) has the keyboard; \(whoHasTheKeyboard)",
        target.hasKeyboard && ours.contains(keyboardOwner()))
}

/// Returns the time of the release.
@discardableResult
func hold(_ key: Key = rightOption, in target: Target, while body: () throws -> Void) throws -> Date {
    try checkKeyboard(target)
    post(key, down: true)
    defer { post(key, down: false) }
    try body()
    return Date()
}

/// A text view that notes when a paste read the clipboard.
class TextView: NSTextView {
    var read: Date?
    var pastes = 0

    override func paste(_ sender: Any?) {
        pastes += 1
        _ = NSPasteboard.general.string(forType: .string)
        read = Date()
        super.paste(sender)
    }
}

/// Takes the keyboard and shows nobody what was typed.
final class Quiet: NSView {
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) {}
}

/// A window of this app. It records every loss of the keyboard.
final class Page: Target {
    let window: NSWindow
    let view: NSView
    private(set) var losses = 0
    var name: String { window.title }
    var text: TextView { view as! TextView }

    init(
        _ name: String, on screen: NSScreen = NSScreen.screens[0],
        _ view: NSView = TextView(frame: NSRect(x: 0, y: 0, width: 600, height: 300))
    ) {
        self.view = view
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 300),
            styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = .fullScreenPrimary
        window.title = name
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
        // A text field types through an editor of its window.
        let responder = window.firstResponder
        let field = (responder as? NSText)?.delegate as? NSView
        return app.isActive && window.isKeyWindow && (responder === view || field === view)
            && NSWorkspace.shared.frontmostApplication?.processIdentifier == getpid()
    }

    func focus() throws {
        // It must keep the keyboard for a moment. macOS picks another app just after one quits, and
        // other apps see a change up to 100 ms later.
        var checks = 0
        try waitFor("\(name) to keep the keyboard; \(whoHasTheKeyboard)") {
            if hasKeyboard {
                checks += 1
            } else {
                checks = 0
                // macOS can refuse either of these while another app is in front.
                app.activate(ignoringOtherApps: true)
                let own = AXUIElementCreateApplication(getpid())
                AXUIElementSetAttributeValue(own, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
                window.makeKeyAndOrderFront(nil)
                window.makeFirstResponder(view)
            }
            pump(0.1)
            return checks == 3
        }
        losses = 0
    }

    func checkFocus(_ when: String) throws {
        try check("the text cursor stays \(when)", hasKeyboard && losses == 0)
    }
}

/// Without this menu, Command-V does nothing in this app.
func addPasteMenu() {
    let edit = NSMenu(title: "Edit")
    edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    app.mainMenu = NSMenu()
    app.mainMenu!.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
}

// MARK: RYM

/// Whether this process belongs to the user's desktop. One that ssh started does not.
private func isInDesktopSession() -> Bool {
    var attributes = SessionAttributeBits()
    return SessionGetInfo(callerSecuritySession, nil, &attributes) == errSessionSuccess
        && attributes.contains(.sessionHasGraphicAccess)
}

/// The app or the command-line tool, with a data folder of its own. Both log the same lines.
final class RYM {
    enum Host: String, CaseIterable {
        case app, cli

        static let bundle =
            ProcessInfo.processInfo.environment["RYM_APP"] ?? "target/release/bundle/macos/RYM.app"

        var url: URL {
            switch self {
            case .app: return URL(filePath: "\(Self.bundle)/Contents/MacOS/rym-desktop")
            case .cli: return URL(filePath: "target/release/rym")
            }
        }
    }

    /// What every stopped process logged, for a failure.
    static var logs = ""

    let host: Host
    /// `nil` for the microphone.
    let wav: URL?
    /// Stands in for a language model: RYM waits for this file and takes what is in it.
    var answer: URL?
    /// Stands in for every service with cloud models.
    var cloud: URL?
    /// Stands in for the publisher of the models.
    var publisher: URL?
    /// Whether the app needs the keychain of the user. It is locked for what ssh starts, as in a VM.
    var usesKeychain = false
    /// Where a meeting leaves what it recorded. The app then uses its own permissions, not those of
    /// the terminal.
    var meeting: URL?
    /// The same without those files.
    var opensAlone = false
    let folder: URL
    private(set) var pid: pid_t = 0
    private var process = Process()
    /// Whether the folder belongs to another one, which also removes it.
    private let shares: Bool
    private var file: URL { folder.appending(path: shares ? "log-2" : "log") }
    private var output: URL { folder.appending(path: shares ? "output-2" : "output") }

    /// The tool always uses Right Option. With `other`, both use its data folder, and this one must
    /// stop first.
    init(
        _ host: Host, hears wav: URL?, hold: Key = rightOption, toggle: Key? = nil,
        in parent: URL = FileManager.default.temporaryDirectory, with other: RYM? = nil
    ) throws {
        folder = other?.folder ?? parent.appending(path: "rym-\(UUID().uuidString)")
        shares = other != nil
        self.host = host
        self.wav = wav
        if shares { return }
        let settings = folder.appending(path: "settings")
        try FileManager.default.createDirectory(at: settings, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(
            at: folder.appending(path: "models"),
            withDestinationURL: URL.applicationSupportDirectory.appending(path: "rym/models"))
        try JSONEncoder().encode(["hold": hold.name, "toggle": toggle?.name])
            .write(to: settings.appending(path: "shortcuts.json"))
        // `saved-meetings` tests what RYM explains before the first meeting.
        try JSONEncoder().encode(["explained": true]).write(to: settings.appending(path: "archive.json"))
    }

    /// Returns the time from the launch until RYM is ready. Calls `meanwhile` with the time so far.
    @discardableResult
    func start(
        _ executable: URL? = nil, meanwhile: (Double) throws -> Void = { _ in }
    ) throws -> Double {
        let launched = try launch(executable)
        try waitFor("RYM to be ready", timeout: 60) {
            if count("ready") == 1 || !process.isRunning { return true }
            try meanwhile(Date().timeIntervalSince(launched))
            return false
        }
        try check("RYM runs", process.isRunning)
        return Date().timeIntervalSince(launched)
    }

    /// Returns the time of the launch, and does not wait until RYM is ready.
    @discardableResult
    func launch(_ executable: URL? = nil) throws -> Date {
        try Data().write(to: file)
        process = Process()
        let program = executable ?? host.url
        let arguments = host == .cli ? ["run"] + (wav.map { ["--audio-file", $0.path] } ?? []) : []
        if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
            // Not around the test itself: from a sandbox, it cannot ask RYM to quit.
            process.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
            let profile = "(version 1) (allow default) (deny network*)"
            process.arguments = ["-p", profile, program.path] + arguments
        } else {
            process.executableURL = program
            process.arguments = arguments
        }
        var environment = ProcessInfo.processInfo.environment
        environment["RYM_DATA_DIR"] = folder.path
        environment["RYM_AUDIO_FILE"] = wav?.path
        environment["RYM_FORMAT_FILE"] = answer?.path
        environment["RYM_MEETING_DIR"] = meeting?.path
        environment["RYM_CLOUD_URL"] = cloud?.absoluteString
        environment["RYM_DOWNLOAD_URL"] = publisher?.absoluteString
        process.environment = environment
        let id = "io.github.odumpling.rym"
        let others = NSRunningApplication.runningApplications(withBundleIdentifier: id)
        // macOS asks whoever started RYM for the microphone, which is nobody after ssh.
        let needsDesktop = usesKeychain || wav == nil
        let opens = host == .app && (meeting != nil || opensAlone || needsDesktop && !isInDesktopSession())
        if opens {
            process.executableURL = URL(filePath: "/usr/bin/open")
            let variables = environment.filter { $0.key.hasPrefix("RYM_") }
            process.arguments = ["-n", "-W", "--stderr", file.path]
                + variables.flatMap { ["--env", "\($0.key)=\($0.value)"] } + [Host.bundle]
        }
        process.standardError = try FileHandle(forWritingTo: file)
        try Data().write(to: output)
        process.standardOutput = try FileHandle(forWritingTo: output)
        let launched = Date()
        try process.run()
        pid = process.processIdentifier
        if opens {
            try waitFor("macOS to open RYM") {
                let all = NSRunningApplication.runningApplications(withBundleIdentifier: id)
                // One that has just quit can still be in the list.
                let new = all.first { !others.contains($0) && kill($0.processIdentifier, 0) == 0 }
                pid = new?.processIdentifier ?? 0
                return pid != 0
            }
        }
        ours.insert(pid)
        return launched
    }

    var isRunning: Bool { process.isRunning }
    /// Whether RYM has ended with an error.
    var hasFailed: Bool { !process.isRunning && process.terminationStatus != 0 }

    var log: String { (try? String(contentsOf: file, encoding: .utf8)) ?? "" }
    var printed: String { (try? String(contentsOf: output, encoding: .utf8)) ?? "" }

    func count(_ line: String) -> Int { log.components(separatedBy: line).count - 1 }

    /// Runs `body`, then waits for one more `line` in the log.
    func logs(_ line: String, _ body: () throws -> Void) throws {
        let before = count(line)
        try body()
        try waitFor("RYM to log \(line)") { count(line) > before }
    }

    /// Asks RYM to quit, and waits until it did.
    func quit() throws {
        switch host {
        case .cli: process.interrupt()
        case .app:
            // For a moment after another app quits, macOS can say that RYM is not running. No
            // request is sent then. A request that was sent is not repeated.
            try waitFor("macOS to send RYM the request to quit") {
                !process.isRunning || NSRunningApplication(processIdentifier: pid)?.terminate() == true
            }
        }
        try waitFor("RYM to quit") { !process.isRunning }
        try check("RYM quits without an error", process.terminationStatus == 0)
    }

    /// Like `kill -9`.
    func crash() {
        if process.isRunning {
            if pid != 0 { kill(pid, SIGKILL) }
            process.waitUntilExit()
        }
    }

    /// Leaves neither the process nor its folder, whatever state they are in.
    func stop() {
        crash()
        Self.logs += "--- \(host.rawValue)\n\(log)"
        if !shares { try? FileManager.default.removeItem(at: folder) }
    }
}

/// 16-bit mono sound.
func write(_ samples: [Int16], to url: URL) throws {
    var wav = Data()
    func add(_ text: String) { wav.append(Data(text.utf8)) }
    func add<T: FixedWidthInteger>(_ n: T) {
        withUnsafeBytes(of: n.littleEndian) { wav.append(contentsOf: $0) }
    }
    let bytes = UInt32(samples.count * 2)
    add("RIFF"); add(36 + bytes); add("WAVEfmt "); add(UInt32(16)); add(UInt16(1)); add(UInt16(1))
    add(UInt32(16_000)); add(UInt32(32_000)); add(UInt16(2)); add(UInt16(16)); add("data"); add(bytes)
    samples.forEach { add($0) }
    try wav.write(to: url)
}
