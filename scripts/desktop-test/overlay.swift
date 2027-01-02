import AppKit
import ApplicationServices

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

    var elements: [AXUIElement] { windows(AXUIElementCreateApplication(pid)).flatMap(tree) }

    var text: String { texts(elements).joined(separator: " ") }

    /// Clicks a button with the mouse, then puts the pointer back.
    func click(_ name: String) throws {
        // Some themes move it into its place.
        pump(0.5)
        let button = elements.first {
            string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(name, $0)
        }
        guard let button else { throw Failure("no button \(name) in: \(text)") }
        try clickWithMouse(button, in: frame)
    }
}

/// The overlay shows each take on the display in use, also over a full-screen window, and the text
/// cursor never moves. Saves screenshots to the folder in `RYM_SCREENSHOTS`.
func testOverlay(_ wav: URL, _ expected: String) throws {
    let rym = try RYM(.app, hears: wav, toggle: f13)
    defer { rym.stop() }
    let page = Page("first page")
    defer { page.window.close() }
    try page.focus()
    try rym.start()
    try page.checkFocus("when RYM starts")
    let overlay = Overlay(pid: rym.pid)
    let shots = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"]

    func shot(_ name: String, _ page: Page) throws {
        guard let shots, let screen = page.window.screen else { return }
        let display = NSScreen.screens.firstIndex(of: screen)! + 1
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-D", "\(display)", "\(shots)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    func tap(_ key: Key) throws {
        try checkKeyboard(page)
        post(key, down: true)
        post(key, down: false)
    }

    var typed: [CGKeyCode] = []
    let monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
        typed.append(event.keyCode)
        return event
    }
    defer { NSEvent.removeMonitor(monitor!) }

    /// Presses the letter with Control, Shift and Command. Returns whether this app got it.
    func reaches(_ letter: Key, _ page: Page) throws -> Bool {
        try checkKeyboard(page)
        typed = []
        let held = ["Left Control", "Left Shift", "Left Command"].reduce(0) { $0 | key($1).flags! }
        post(letter, down: true, with: held)
        pump(0.04)
        post(letter, down: false, with: held)
        pump(0.3)
        return typed.contains(letter.code)
    }

    /// Presses Copy and Dismiss by key. `notice` brings up one for each.
    func checkKeys(in page: Page, _ notice: () throws -> Void) throws {
        for (name, letter, copied) in [
            ("Copy", Key(name: "C", code: 8), expected), ("Dismiss", Key(name: "D", code: 2), "before"),
        ] {
            try notice()
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString("before", forType: .string)
            try check("the app does not get the key for \(name)", !reaches(letter, page))
            try waitFor("the notice to go after the key for \(name)", timeout: 3) { overlay.frame == nil }
            try check("the clipboard after \(name)", NSPasteboard.general.string(forType: .string) == copied)
            try check("the app gets the key for \(name) again", reaches(letter, page))
            try page.checkFocus("after the keys for \(name)")
        }
    }

    func isOnDisplay(of page: Page) -> Bool {
        let top = NSScreen.screens[0].frame.maxY
        guard let frame = overlay.frame, let screen = page.window.screen else { return false }
        return screen.frame.contains(NSPoint(x: frame.midX, y: top - frame.midY))
    }

    /// Dictates once and returns the time from the press to the overlay on the screen.
    func dictate(_ name: String, in page: Page) throws -> Int {
        let before = page.text.string
        let cursor = page.text.selectedRange()
        var latency = 0.0
        try hold(in: page) {
            let pressed = Date()
            try waitFor("the overlay in \(name)", timeout: 3) { overlay.frame != nil }
            latency = Date().timeIntervalSince(pressed)
            try page.checkFocus("when the overlay appears in \(name)")
            try waitFor("the elapsed time in \(name)", timeout: 4) {
                overlay.text == "Recording 0:01"
            }
            try check("the overlay is on the display in use", isOnDisplay(of: page))
            try check("the cursor did not move", page.text.selectedRange() == cursor)
            try shot(name, page)
        }
        try waitFor("the processing state in \(name)", timeout: 3) {
            overlay.text == "Transcribing…"
        }
        try waitFor("the text in \(name)") { page.text.string == before + expected }
        try waitFor("the overlay to go in \(name)", timeout: 3) { overlay.frame == nil }
        try page.checkFocus("when the overlay goes in \(name)")
        return Int(latency * 1000)
    }

    // This comes first: right after a launch, the overlay can take longer to appear than the
    // shortest hold that counts as a take.
    try tap(f13)
    try waitFor("a hands-free take") { overlay.text == "Recording 0:01" }
    try tap(escape)
    try waitFor("the overlay to go after Escape", timeout: 3) { overlay.frame == nil }

    try hold(in: page) { try waitFor("the overlay", timeout: 1) { overlay.frame != nil } }
    try waitFor("the overlay to go after a cancel") { overlay.frame == nil }
    try page.checkFocus("after a cancelled take")
    try check("a cancelled take pastes nothing", page.text.string.isEmpty)
    print("PASS a cancelled take leaves nothing on the screen")

    try tap(f13)
    try waitFor("another hands-free take") { overlay.text == "Recording 0:01" }
    try tap(f13)
    try waitFor("the text of a hands-free take") { page.text.string == expected }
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
    print("     press->overlay visible: \(normal) ms, \(full) ms in full screen")

    // The second take starts on the other display while the first is transcribed. The first cannot
    // be pasted, because the focus moved, and must wait behind the newer recording.
    let screens = NSScreen.screens
    let other = Page("second page", on: screens[screens.count - 1])
    defer { other.window.close() }
    try hold(in: page) {
        try waitFor("the first take") { overlay.text == "Recording 0:01" }
        try other.focus()
    }
    try hold(in: other) {
        try waitFor("the second take on its display", timeout: 1) {
            overlay.text == "Recording 0:00" && isOnDisplay(of: other)
        }
        // Longer than the first take needs to fail.
        try pump(3.5) {
            try check("the newer recording stays: \(overlay.text)", overlay.text.hasPrefix("Recording"))
            return false
        }
        try shot("second display", other)
    }
    try waitFor("the second text") { other.text.string == expected }
    try waitFor("the notice about the first take", timeout: 4) {
        overlay.text.hasPrefix("Not pasted")
    }
    try other.checkFocus("next to a notice")
    try shot("not pasted", other)
    try overlay.click("Copy")
    try waitFor("the notice to go after Copy", timeout: 3) { overlay.frame == nil }
    try check("the text was copied", NSPasteboard.general.string(forType: .string) == expected)
    try other.checkFocus("after a click on Copy")
    print("PASS back-to-back takes on \(screens.count) display(s), and Copy keeps the focus")
    try checkKeys(in: other) {
        try page.focus()
        try hold(in: page) {
            try waitFor("a take") { overlay.text == "Recording 0:01" }
            try other.focus()
        }
        try waitFor("the notice", timeout: 6) { overlay.text.hasPrefix("Not pasted") }
    }
    print("PASS Copy and Dismiss work by key on a text that was not pasted")

    // It shows no text, so the paste cannot be confirmed.
    let plain = Page("plain page", Quiet())
    defer { plain.window.close() }
    try plain.focus()
    func dictateUnconfirmed() throws {
        try hold(in: plain) { try waitFor("a take") { overlay.text == "Recording 0:01" } }
        try waitFor("the notice", timeout: 6) { overlay.text.hasPrefix("Paste not confirmed") }
    }
    try dictateUnconfirmed()
    try shot("not confirmed", plain)
    try overlay.click("Dismiss")
    try waitFor("the notice to go after Dismiss", timeout: 3) { overlay.frame == nil }
    try plain.checkFocus("after a click on Dismiss")
    try checkKeys(in: plain, dictateUnconfirmed)
    try dictateUnconfirmed()
    let appeared = Date()
    try waitFor("the notice to go by itself", timeout: 12) { overlay.frame == nil }
    let stayed = Date().timeIntervalSince(appeared)
    try check("the notice stays about 8 s: \(stayed)", (7...10).contains(stayed))
    try plain.checkFocus("when a notice expires")
    print("PASS an unconfirmed paste offers Copy and Dismiss, also by key, and goes by itself")
}
