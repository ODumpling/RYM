import AppKit
import ApplicationServices
import Carbon

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func pause(_ seconds: Double) {
    let end = Date(timeIntervalSinceNow: seconds)
    repeat {
        let slice = min(end, Date(timeIntervalSinceNow: 0.002))
        if let event = NSApp.nextEvent(matching: .any, until: slice, inMode: .default, dequeue: true) {
            NSApp.sendEvent(event)
        }
    } while Date() < end
}

func waitFor(_ what: String, timeout: Double = 10, _ done: () throws -> Bool) throws {
    let deadline = Date(timeIntervalSinceNow: timeout)
    while try !done() {
        if Date() > deadline { throw Failure("timed out waiting for \(what)") }
        pause(0.004)
    }
}

func expect(_ what: String, _ ok: Bool) throws { if !ok { throw Failure(what) } }

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

func children(_ element: AXUIElement) -> [AXUIElement] {
    attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}

func find(_ element: AXUIElement, _ matches: (AXUIElement) -> Bool) -> AXUIElement? {
    if matches(element) { return element }
    for child in children(element) {
        if let found = find(child, matches) { return found }
    }
    return nil
}

func texts(_ element: AXUIElement) -> [String] {
    let own = attribute(element, kAXRoleAttribute) as? String == kAXStaticTextRole
        ? [attribute(element, kAXValueAttribute) as? String ?? ""] : []
    return own + children(element).flatMap(texts)
}

func press(_ element: AXUIElement) { AXUIElementPerformAction(element, kAXPressAction as CFString) }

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
let rightOption = key("Right Option"), leftOption = key("Left Option")
let rightCommand = key("Right Command"), f13 = key("F13")

/// The processes that may get a key that types. Everything else on this Mac is the user's.
var ours: Set<pid_t> = [getpid()]
var withheld = 0

func post(_ key: Key, down: Bool, repeats: Bool = false, with held: UInt64 = 0) {
    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0
    if down, key.flags == nil, !ours.contains(front) {
        withheld += 1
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
    pause(0.04)
    post(key, down: false, with: held)
}

/// Moves the pointer to where it is.
func postWithoutFlags() {
    let event = CGEvent(
        mouseEventSource: nil, mouseType: .mouseMoved,
        mouseCursorPosition: CGEvent(source: nil)!.location, mouseButton: .left)!
    event.flags = []
    event.post(tap: .cghidEventTap)
}

/// RYM with its own data folder and a recording without speech, so that nothing is ever pasted.
final class App {
    let process = Process()
    lazy var element = AXUIElementCreateApplication(process.processIdentifier)

    init(_ binary: String, data: URL, sound: URL) throws {
        process.executableURL = URL(filePath: binary)
        process.environment = ProcessInfo.processInfo.environment.merging([
            "RYM_DATA_DIR": data.path, "RYM_AUDIO_FILE": sound.path,
        ]) { $1 }
        process.standardError = FileHandle.nullDevice
        try process.run()
        ours.insert(process.processIdentifier)
        try waitFor("RYM to be ready", timeout: 30) { status == "Ready" }
    }

    var tray: AXUIElement? {
        attribute(element, "AXExtrasMenuBar").flatMap { children($0 as! AXUIElement).first }
    }

    var status: String {
        let help = tray.flatMap { attribute($0, kAXHelpAttribute) as? String }
        return String(help?.dropFirst("RYM: ".count) ?? "")
    }

    var window: AXUIElement? { (attribute(element, kAXWindowsAttribute) as? [AXUIElement])?.first }

    var isInFront: Bool {
        NSWorkspace.shared.frontmostApplication?.processIdentifier == process.processIdentifier
    }

    func openSettings() throws {
        press(tray!)
        var item: AXUIElement?
        try waitFor("the menu") {
            item = find(tray!) { attribute($0, kAXTitleAttribute) as? String == "Settings…" }
            return item != nil
        }
        press(item!)
        try waitFor("Settings") { isInFront && window.flatMap { row("Hands-free", in: $0) } != nil }
    }

    func row(_ title: String, in window: AXUIElement) -> AXUIElement? {
        find(window) { element in
            attribute(element, kAXRoleAttribute) as? String == kAXGroupRole
                && [kAXTitleAttribute, kAXDescriptionAttribute].contains {
                    attribute(element, $0) as? String == title
                }
        }
    }

    func says(_ title: String) -> [String] {
        window.flatMap { row(title, in: $0) }.map(texts) ?? []
    }

    func button(_ title: String, _ label: String) -> AXUIElement? {
        window.flatMap { row(title, in: $0) }.flatMap { row in
            find(row) {
                attribute($0, kAXRoleAttribute) as? String == kAXButtonRole
                    && attribute($0, kAXTitleAttribute) as? String == label
            }
        }
    }

    func click(_ title: String, _ label: String) throws {
        try waitFor("\(title): \(label)") { button(title, label) != nil }
        press(button(title, label)!)
    }

    func expect(_ title: String, _ text: String) throws {
        try waitFor("\(title) to say \(text), not \(says(title))", timeout: 3) {
            says(title).contains(text)
        }
    }

    func pick(_ title: String, _ key: Key) throws {
        try click(title, "Change")
        try expect(title, "Press a key…")
        tap(key)
        try expect(title, key.name)
    }

    func wait(_ status: String) throws {
        try waitFor("the status \(status), not \(self.status)", timeout: 4) { self.status == status }
    }

    /// A hold longer than the check for lost releases. It must last until the key comes up, even
    /// though another app posts an event that makes every modifier key look up.
    func hold(_ key: Key) throws {
        post(key, down: true)
        try wait("Recording")
        postWithoutFlags()
        pause(0.65)
        guard status == "Recording" else { throw Failure("the hold of \(key.name) ended early") }
        post(key, down: false)
        try waitFor("\(key.name) to finish the take") { status == "Processing" }
        try wait("Ready")
    }

    func toggle(_ key: Key) throws {
        tap(key)
        try wait("Recording")
        pause(0.35)
        guard status == "Recording" else { throw Failure("the take of \(key.name) ended early") }
        tap(key)
        try waitFor("\(key.name) to finish the take") { status == "Processing" }
        try wait("Ready")
    }

    func staysReady(_ why: String) throws {
        let end = Date(timeIntervalSinceNow: 0.3)
        while Date() < end {
            guard status == "Ready" else { throw Failure("\(why): \(status)") }
            pause(0.004)
        }
    }

    func quit() throws {
        NSRunningApplication(processIdentifier: process.processIdentifier)?.terminate()
        try waitFor("RYM to quit") { !process.isRunning }
    }
}

final class Quiet: NSView {
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) {}
}

func focusOwnWindow(_ window: NSWindow) throws {
    let deadline = Date(timeIntervalSinceNow: 10)
    // It must stay in front, because macOS picks another app a moment after RYM quits.
    var checks = 0
    while checks < 3 {
        let front = NSWorkspace.shared.frontmostApplication
        if front?.processIdentifier == getpid() {
            checks += 1
        } else {
            if Date() > deadline { throw Failure("\(front?.localizedName ?? "nothing") stays in front") }
            checks = 0
            // macOS can refuse either of these while another app is in front.
            NSApp.activate(ignoringOtherApps: true)
            let own = AXUIElementCreateApplication(getpid())
            AXUIElementSetAttributeValue(own, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
            window.makeKeyAndOrderFront(nil)
        }
        pause(0.1)
    }
}

/// A beep. RYM transcribes it, unlike silence, so a finished take shows as Processing.
func beep(_ url: URL) throws {
    var wav = Data()
    func add(_ text: String) { wav.append(Data(text.utf8)) }
    func add<T: FixedWidthInteger>(_ n: T) { withUnsafeBytes(of: n.littleEndian) { wav.append(contentsOf: $0) } }
    let bytes: UInt32 = 16_000 * 2
    add("RIFF"); add(36 + bytes); add("WAVEfmt "); add(UInt32(16)); add(UInt16(1)); add(UInt16(1))
    add(UInt32(16_000)); add(bytes); add(UInt16(2)); add(UInt16(16)); add("data"); add(bytes)
    for i in 0..<16_000 {
        add(Int16((6_400..<12_800).contains(i) ? 9_600 * sin(Double(i) * .pi / 8) : Double(i % 32)))
    }
    try wav.write(to: url)
}

func test(_ binary: String, _ model: String, _ window: NSWindow) throws {
    let data = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString)")
    let models = data.appending(path: "models"), sound = data.appending(path: "beep.wav")
    try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: data) }
    let link = models.appending(path: URL(filePath: model).lastPathComponent)
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: URL(filePath: model))
    try beep(sound)

    var app = try App(binary, data: data, sound: sound)
    defer { if app.process.isRunning { kill(app.process.processIdentifier, SIGKILL) } }

    try focusOwnWindow(window)
    try app.hold(rightOption)
    print("PASS the first hold after launch, on the default key")

    try app.openSettings()
    let talk = "Push to talk", free = "Hands-free"
    func focused(_ title: String, _ label: String) -> Bool {
        app.button(title, label).map { attribute($0, kAXFocusedAttribute) as? Bool == true } ?? false
    }
    for _ in 0..<8 where !focused(talk, "Change") { tap(tab); pause(0.08) }
    try expect("Tab does not reach Change", focused(talk, "Change"))
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(leftOption)
    try app.expect(talk, "Left Option")
    try expect("the pick moved the focus", focused(talk, "Change"))
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(escape)
    try app.expect(talk, "Left Option")
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(tab)
    try app.expect(talk, "Left Option")
    try expect("Tab did not move the focus", focused(free, "Change"))
    tap(space)
    try app.expect(free, "Press a key…")
    let shift = key("Left Shift")
    post(shift, down: true); pause(0.03); tap(tab, with: shift.flags!); post(shift, down: false)
    try app.expect(free, "Off")
    try expect("Shift-Tab did not move the focus", focused(talk, "Reset") || focused(talk, "Change"))
    print("PASS picked by keyboard; Escape, Tab and Shift-Tab leave without a change")

    try app.click(free, "Change")
    try app.expect(free, "Press a key…")
    tap(letter)
    try app.expect(free, "Press one key alone: a modifier key, or F13 to F20.")
    try app.expect(free, "Press a key…")
    tap(leftOption)
    try app.expect(free, "Left Option is already the push-to-talk key. Choose another key.")
    try app.expect(free, "Off")
    try app.hold(leftOption)
    try app.click(free, "Change")
    try app.expect(free, "Press a key…")
    try focusOwnWindow(window)
    try app.expect(free, "Off")
    tap(rightCommand)
    pause(0.1)
    try app.expect(free, "Off")
    try app.hold(leftOption)
    print("PASS an unusable key, a taken key and another window change nothing")

    try app.openSettings()
    try app.click(talk, "Reset")
    try app.expect(talk, "Right Option")
    for key in modifiers + functions where key.name != "Right Option" {
        try app.pick(free, key)
        try app.toggle(key)
        try app.hold(rightOption)
    }
    print("PASS each key as the hands-free key, with holds between")
    try app.click(free, "Turn Off")
    try app.expect(free, "Off")
    for key in modifiers + functions where key.name != "Right Option" {
        try app.pick(talk, key)
        try app.hold(key)
    }
    print("PASS each key as the push-to-talk key, held past the check for lost releases")

    try app.pick(talk, f13)
    try app.pick(free, rightCommand)
    try app.quit()
    app = try App(binary, data: data, sound: sound)
    try focusOwnWindow(window)
    try app.hold(f13)
    try app.toggle(rightCommand)
    tap(rightOption)
    try app.staysReady("the old key still works")
    print("PASS both keys survive a restart")

    try focusOwnWindow(window)
    post(rightCommand, down: true)
    tap(letter, with: rightCommand.flags!)
    post(rightCommand, down: false)
    try app.staysReady("Command-K started a take")
    tap(rightCommand)
    try app.wait("Recording")
    tap(letter)
    tap(f13)
    pause(0.1)
    try expect("typing ended the hands-free take", app.status == "Recording")
    tap(escape, with: key("Left Shift").flags!)
    try app.wait("Ready")
    post(f13, down: true)
    try app.wait("Recording")
    for _ in 0..<5 { pause(0.03); post(f13, down: true, repeats: true) }
    tap(escape)
    try app.wait("Ready")
    for _ in 0..<5 { pause(0.03); post(f13, down: true, repeats: true) }
    try app.staysReady("a repeat started a take")
    post(f13, down: false)
    print("PASS combinations and repeats do nothing, and Escape cancels both kinds of take")

    try app.openSettings()
    for (start, name) in [({ post(f13, down: true) }, "hold"), ({ tap(rightCommand) }, "hands-free take")] {
        start()
        try app.wait("Recording")
        try app.click(free, "Change")
        try app.expect(free, "Press a key…")
        try expect("a \(name) outlasted the pick", app.status == "Ready")
        post(f13, down: false)
        tap(escape)
        try app.expect(free, "Right Command")
        start()
        try app.wait("Recording")
        try app.click(talk, "Reset")
        try app.expect(talk, "Right Option")
        try expect("a \(name) outlasted the new keys", app.status == "Ready")
        post(f13, down: false)
        try app.staysReady("the old key came up")
        try app.hold(rightOption)
        try app.toggle(rightCommand)
        try app.pick(talk, f13)
    }
    try app.pick(free, leftOption)
    try app.click(talk, "Reset")
    try app.pick(talk, f13)
    try app.pick(free, rightOption)
    try app.click(free, "Change")
    try app.expect(free, "Press a key…")
    try app.click(talk, "Reset")
    try app.expect(talk, "Right Option is already the hands-free key. Choose another key.")
    try app.expect(free, "Right Option")
    try app.hold(f13)
    try app.pick(free, rightCommand)
    print("PASS changing a key during either kind of take ends it, and the next takes work")

    try focusOwnWindow(window)
    post(f13, down: true)
    try app.wait("Recording")
    EnableSecureEventInput()
    pause(0.4)
    post(f13, down: false)
    let hidden = Date()
    defer { if IsSecureEventInputEnabled() { DisableSecureEventInput() } }
    try waitFor("the hold to end behind a password field", timeout: 3) { app.status != "Recording" }
    print("     a release behind a password field ended the take after \(Int(-hidden.timeIntervalSinceNow * 1000)) ms")
    try app.wait("Ready")
    // It does not hide the modifier keys.
    try app.toggle(rightCommand)
    DisableSecureEventInput()
    try app.hold(f13)
    func freeze(during key: Key, with held: UInt64 = 0, _ body: () -> Void) throws {
        post(key, down: true, with: held)
        try app.wait("Recording")
        kill(app.process.processIdentifier, SIGSTOP)
        pause(0.3)
        body()
        post(key, down: false)
        pause(3)
        kill(app.process.processIdentifier, SIGCONT)
        try app.wait("Ready")
        // macOS drops the first key after it paused the listener.
        tap(shift)
        try app.hold(key)
        try app.toggle(rightCommand)
    }
    try freeze(during: f13) { tap(letter) }
    try app.openSettings()
    try app.click(talk, "Reset")
    try app.expect(talk, "Right Option")
    try focusOwnWindow(window)
    // The release of Shift does not end the hold. Only the release of the key itself does.
    post(shift, down: true)
    try freeze(during: rightOption, with: shift.flags!) {
        post(shift, down: false, with: rightOption.flags!)
        pause(2)
    }
    print("PASS a lost release and a frozen app do not leave a recording")
    try app.quit()
}

guard AXIsProcessTrusted() else {
    print("FAIL needs Accessibility permission")
    exit(1)
}
NSApplication.shared.setActivationPolicy(.regular)
NSApp.finishLaunching()
let window = NSWindow(
    contentRect: NSRect(x: 200, y: 200, width: 300, height: 80), styleMask: [.titled],
    backing: .buffered, defer: false)
window.title = "RYM test"
window.contentView = Quiet()
// Someone else's keys cancel a hold, so name them when a check fails.
var otherKeys = 0
let watch = CGEvent.tapCreate(
    tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
    eventsOfInterest: 1 << CGEventType.keyDown.rawValue | 1 << CGEventType.flagsChanged.rawValue,
    callback: { _, _, event, _ in
        if event.getIntegerValueField(.eventSourceUnixProcessID) != getpid() { otherKeys += 1 }
        return nil
    }, userInfo: nil)
CFRunLoopAddSource(
    CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, watch, 0), .commonModes)
setvbuf(stdout, nil, _IOLBF, 0)
let previousApp = NSWorkspace.shared.frontmostApplication
let layout = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
var failed = false
do {
    try test(CommandLine.arguments[1], CommandLine.arguments[2], window)
} catch {
    print("FAIL \(error); keys from elsewhere: \(otherKeys), withheld from other apps: \(withheld)")
    failed = true
}
// Leave no key down. Fn can also change the keyboard layout.
let flags = CGEventSource.flagsState(.combinedSessionState).rawValue
for key in modifiers where flags & key.flags! == key.flags! { post(key, down: false) }
for key in functions where CGEventSource.keyState(.combinedSessionState, key: key.code) {
    post(key, down: false)
}
TISSelectInputSource(layout)
pause(0.1)
previousApp?.activate()
exit(failed ? 1 : 0)
