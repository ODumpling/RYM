import AppKit

/// Presses push-to-talk while RYM starts. Only the overlay answers, and it goes by itself. The next
/// dictation works. Saves a picture to the folder in `RYM_SCREENSHOTS`.
func testStarting(_ wav: URL, _ expected: String) throws {
    let page = Page("starting page")
    defer { page.window.close() }
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    try withFreshCopy(of: rym) { program in
        try page.focus()
        let launched = try rym.launch(program)
        let overlay = Overlay(pid: rym.pid)
        let notice = "RYM was not ready It was still starting, so it recorded nothing. Try again in a moment."

        func press(while body: () throws -> Void) throws {
            try hold(in: page) {
                try check("RYM still starts", rym.count("ready") == 0)
                try waitFor("the overlay to say that RYM was not ready, not “\(overlay.text)”", timeout: 3) {
                    overlay.frame != nil && overlay.text.hasPrefix(notice)
                }
                try body()
            }
        }

        if pump(3, until: { eventTaps(rym.pid) > 0 }) {
            print("     launch->listens: \(Int(-launched.timeIntervalSinceNow * 1000)) ms")
        }
        try press {
            tap(shift)
            try waitFor("the notice to go after another key", timeout: 1) { overlay.frame == nil }
        }
        var appeared = Date()
        try press { appeared = Date() }
        try page.checkFocus("when the notice appears")
        try picture("not ready", rym, .statusBar)
        try waitFor("the notice to go by itself", timeout: 12) { overlay.frame == nil }
        let stayed = Date().timeIntervalSince(appeared)
        try check("the notice stays about 8 s: \(stayed)", (7...10).contains(stayed))
        try page.checkFocus("when the notice goes")
        try waitFor("RYM to be ready", timeout: 60) { rym.count("ready") == 1 }
        try check("RYM recorded nothing", rym.count("recording,") == 0)
        try check("RYM typed nothing: “\(page.text.string)”", page.text.string.isEmpty)
        try check("the cursor did not move", page.text.selectedRange() == NSRange())
        print("PASS a press while RYM starts shows a notice for 8 s, keeps the focus and records nothing")

        try rym.logs("release->pasted") { try hold(in: page) { pump(0.4) } }
        pump(3)
        try check("one take", rym.count("recording,") == 1)
        try check("the text arrived once: “\(page.text.string)”", page.text.string == expected)
        print("PASS the first dictation after that gives the text once")
    }
}
