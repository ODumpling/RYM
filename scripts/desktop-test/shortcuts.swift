import AppKit
import ApplicationServices
import Carbon

/// Moves the pointer to where it is.
func postWithoutFlags() {
    let event = CGEvent(
        mouseEventSource: nil, mouseType: .mouseMoved,
        mouseCursorPosition: CGEvent(source: nil)!.location, mouseButton: .left)!
    event.flags = []
    event.post(tap: .cghidEventTap)
}

/// The Settings and the menu bar item of a running RYM.
final class App {
    let rym: RYM
    var element: AXUIElement { AXUIElementCreateApplication(rym.pid) }

    init(_ rym: RYM) { self.rym = rym }

    var tray: AXUIElement? {
        attribute(element, "AXExtrasMenuBar").flatMap { children($0 as! AXUIElement).first }
    }

    var status: String {
        let help = tray.flatMap { string($0, kAXHelpAttribute) }
        return String(help?.dropFirst("RYM: ".count) ?? "")
    }

    /// The one with the pages and Settings. The overlay is a window too.
    var window: AXUIElement? { windows(element).first { isNamed("RYM", $0) } }

    var isInFront: Bool {
        NSWorkspace.shared.frontmostApplication?.processIdentifier == rym.pid
    }

    /// Whether the keyboard goes to this window. An open one can still be behind another.
    func hasKeyboard(_ window: String) -> Bool {
        let focused = attribute(element, kAXFocusedWindowAttribute).map { $0 as! AXUIElement }
        return isInFront && focused.map { isNamed(window, $0) } == true
    }

    /// Waits for the element, then presses it. macOS can report an error for a press that opens a menu,
    /// so the caller waits for what the press does.
    func press(_ what: String, _ find: () -> AXUIElement?) throws {
        try waitFor(what) {
            guard let element = find() else { return false }
            AXUIElementPerformAction(element, kAXPressAction as CFString)
            return true
        }
    }

    private func choose(_ item: String) throws {
        try press("the menu bar item") { tray }
        try press("\(item) in the menu") { tray.flatMap { find($0) { isNamed(item, $0) } } }
        try waitFor("the window") { hasKeyboard("RYM") }
    }

    /// Settings lies over the page, and then only its own sidebar can be found.
    private func go(_ name: String) throws {
        func item() -> AXUIElement? { inSettings(kAXButtonRole, name) }
        try press("\(name) in the sidebar", item)
        try waitFor("\(name) to show") { item().flatMap { string($0, "AXARIACurrent") } == "page" }
    }

    /// Shows one part of Settings.
    func openSettings(_ pane: String) throws {
        try choose("Settings…")
        try waitFor("Settings") { inSettings(kAXButtonRole, "Close Settings") != nil }
        try go(pane)
    }

    /// Shows one page of the window.
    func openPage(_ page: String) throws {
        try choose("Open RYM")
        func close() -> AXUIElement? { inSettings(kAXButtonRole, "Close Settings") }
        try waitFor("the page") {
            close().map { _ = AXUIElementPerformAction($0, kAXPressAction as CFString) }
            return close() == nil && inSettings(kAXButtonRole, page) != nil
        }
        try go(page)
    }

    /// The part of Settings about one shortcut.
    func row(_ title: String) -> AXUIElement? {
        window.flatMap {
            find($0) { string($0, kAXRoleAttribute) == kAXGroupRole && isNamed(title, $0) }
        }
    }

    func says(_ title: String) -> [String] { row(title).map { texts(tree($0)) } ?? [] }

    func button(_ title: String, _ label: String) -> AXUIElement? {
        row(title).flatMap {
            find($0) {
                string($0, kAXRoleAttribute) == kAXButtonRole
                    && string($0, kAXTitleAttribute) == label
            }
        }
    }

    func click(_ title: String, _ label: String) throws {
        try press("\(title): \(label)") { button(title, label) }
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
        pump(0.65)
        guard status == "Recording" else { throw Failure("the hold of \(key.name) ended early") }
        post(key, down: false)
        try waitFor("\(key.name) to finish the take") { status == "Processing" }
        try wait("Ready")
    }

    func toggle(_ key: Key) throws {
        tap(key)
        try wait("Recording")
        pump(0.35)
        guard status == "Recording" else { throw Failure("the take of \(key.name) ended early") }
        tap(key)
        try waitFor("\(key.name) to finish the take") { status == "Processing" }
        try wait("Ready")
    }

    func staysReady(_ why: String) throws {
        let end = Date(timeIntervalSinceNow: 0.3)
        while Date() < end {
            guard status == "Ready" else { throw Failure("\(why): \(status)") }
            pump(0.004)
        }
    }
}

/// Picks keys in Settings, then dictates a beep with them. RYM transcribes a beep, unlike silence, so
/// a finished take shows as Processing. It has no text, so nothing is ever pasted.
func testShortcuts() throws {
    let sound = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString).wav")
    defer { try? FileManager.default.removeItem(at: sound) }
    let beep = (0..<16_000).map { i in
        Int16((6_400..<12_800).contains(i) ? 9_600 * sin(Double(i) * .pi / 8) : Double(i % 32))
    }
    try write(beep, to: sound)
    let rym = try RYM(.app, hears: sound)
    defer { rym.stop() }
    try rym.start()
    let app = App(rym)
    let page = Page("quiet", Quiet())
    defer { page.window.close() }

    try page.focus()
    try app.hold(rightOption)
    print("PASS the first hold after launch, on the default key")

    try app.openSettings("Shortcuts")
    let talk = "Push to talk", free = "Hands-free"
    func focused(_ title: String, _ label: String) -> Bool {
        app.button(title, label).map { attribute($0, kAXFocusedAttribute) as? Bool == true } ?? false
    }
    for _ in 0..<16 where !focused(talk, "Change") { tap(tab); pump(0.08) }
    try check("Tab reaches Change", focused(talk, "Change"))
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(leftOption)
    try app.expect(talk, "Left Option")
    try check("the pick keeps the focus", focused(talk, "Change"))
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(escape)
    try app.expect(talk, "Left Option")
    tap(space)
    try app.expect(talk, "Press a key…")
    tap(tab)
    try app.expect(talk, "Left Option")
    try check("Tab moves the focus", focused(free, "Change"))
    tap(space)
    try app.expect(free, "Press a key…")
    post(shift, down: true); pump(0.03); tap(tab, with: shift.flags!); post(shift, down: false)
    try app.expect(free, "Off")
    try check("Shift-Tab moves the focus", focused(talk, "Reset") || focused(talk, "Change"))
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
    try page.focus()
    try app.expect(free, "Off")
    tap(rightCommand)
    pump(0.1)
    try app.expect(free, "Off")
    try app.hold(leftOption)
    print("PASS an unusable key, a taken key and another window change nothing")

    try app.openSettings("Shortcuts")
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
    try rym.quit()
    try rym.start()
    try page.focus()
    try app.hold(f13)
    try app.toggle(rightCommand)
    tap(rightOption)
    try app.staysReady("the old key still works")
    print("PASS both keys survive a restart")

    try page.focus()
    post(rightCommand, down: true)
    tap(letter, with: rightCommand.flags!)
    post(rightCommand, down: false)
    try app.staysReady("Command-K started a take")
    tap(rightCommand)
    try app.wait("Recording")
    tap(letter)
    tap(f13)
    pump(0.1)
    try check("typing does not end the hands-free take", app.status == "Recording")
    tap(escape, with: shift.flags!)
    try app.wait("Ready")
    post(f13, down: true)
    try app.wait("Recording")
    for _ in 0..<5 { pump(0.03); post(f13, down: true, repeats: true) }
    tap(escape)
    try app.wait("Ready")
    for _ in 0..<5 { pump(0.03); post(f13, down: true, repeats: true) }
    try app.staysReady("a repeat started a take")
    post(f13, down: false)
    print("PASS combinations and repeats do nothing, and Escape cancels both kinds of take")

    try app.openSettings("Shortcuts")
    for (start, name) in [({ post(f13, down: true) }, "hold"), ({ tap(rightCommand) }, "hands-free take")] {
        start()
        try app.wait("Recording")
        try app.click(free, "Change")
        try app.expect(free, "Press a key…")
        try check("a pick ends the \(name)", app.status == "Ready")
        post(f13, down: false)
        tap(escape)
        try app.expect(free, "Right Command")
        start()
        try app.wait("Recording")
        try app.click(talk, "Reset")
        try app.expect(talk, "Right Option")
        try check("new keys end the \(name)", app.status == "Ready")
        post(f13, down: false)
        try app.staysReady("the old key came up")
        try app.hold(rightOption)
        try app.toggle(rightCommand)
        try app.pick(talk, f13)
    }
    try app.pick(free, leftOption)
    try app.click(talk, "Reset")
    try app.expect(talk, "Right Option")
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

    try page.focus()
    post(f13, down: true)
    try app.wait("Recording")
    EnableSecureEventInput()
    pump(0.4)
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
        kill(rym.pid, SIGSTOP)
        pump(0.3)
        body()
        post(key, down: false)
        pump(3)
        kill(rym.pid, SIGCONT)
        try app.wait("Ready")
        // macOS drops the first key after it paused the listener.
        tap(shift)
        try app.hold(key)
        try app.toggle(rightCommand)
    }
    try freeze(during: f13) { tap(letter) }
    try app.openSettings("Shortcuts")
    try app.click(talk, "Reset")
    try app.expect(talk, "Right Option")
    try page.focus()
    // The release of Shift does not end the hold. Only the release of the key itself does.
    post(shift, down: true)
    try freeze(during: rightOption, with: shift.flags!) {
        post(shift, down: false, with: rightOption.flags!)
        pump(2)
    }
    print("PASS a lost release and a frozen app do not leave a recording")
    try rym.quit()
}
