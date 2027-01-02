import AppKit
import ApplicationServices

/// The words in the overlay while a take records: only if the user wants them, never in the text field
/// or in a file, and gone with the recording. With a speech model that is too slow, it checks that
/// Settings says so.
func testPreview(_ wav: URL, _ expected: String, rounds: Int) throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "rym-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    // The same words again and again, more than the overlay has room for.
    let long = folder.appending(path: "long.wav")
    let file = try Data(contentsOf: wav)
    let sound = file[(file.range(of: Data("data".utf8))!.upperBound + 4)...]
    let samples = stride(from: sound.startIndex, to: sound.endIndex - 1, by: 2).map {
        Int16(truncatingIfNeeded: Int(sound[$0]) | Int(sound[$0 + 1]) << 8)
    }
    try write(Array(repeatElement(samples, count: 6).joined()), to: long)

    let rym = try RYM(.app, hears: long, toggle: f13)
    defer { rym.stop() }
    let app = App(rym)
    var overlay: Overlay { Overlay(pid: rym.pid) }
    let page = Page("preview page")
    defer { page.window.close() }

    /// What the overlay shows, without Settings, which can be open.
    func shown() -> String {
        texts(windows(app.element).filter { !isNamed("RYM", $0) }.flatMap(tree))
            .joined(separator: " ")
    }
    /// What it shows after "Recording 0:07".
    func words() -> String {
        let shown = shown()
        guard shown.hasPrefix("Recording ") else { return "" }
        return shown.split(separator: " ").dropFirst(2).joined(separator: " ")
    }
    /// Holds the key for some seconds and returns the text and the time from the release to it.
    func dictate(_ seconds: Double, while body: () throws -> Void = {}) throws -> (String, Double) {
        try page.focus()
        page.text.string = ""
        let released = try hold(in: page) {
            let end = Date(timeIntervalSinceNow: seconds)
            try body()
            pump(end.timeIntervalSinceNow)
        }
        try waitFor("the text", timeout: 60) { !page.text.string.isEmpty }
        let took = Date().timeIntervalSince(released)
        try waitFor("the overlay to go", timeout: 3) { overlay.frame == nil }
        try page.checkFocus("during a take")
        return (page.text.string, took)
    }
    func enable(_ on: Bool) throws {
        try app.openSettings("Dictation")
        func box() -> AXUIElement? { app.inSettings(kAXCheckBoxRole, "Show words while you speak") }
        try app.press("the checkbox", box)
        try waitFor("the checkbox to change") {
            box().flatMap { attribute($0, kAXValueAttribute) as? Int } == (on ? 1 : 0)
        }
    }
    func pasteNothingMore(_ when: String) throws {
        let text = page.text.string
        pump(2)
        try check("nothing more is pasted \(when)", page.text.string == text && overlay.frame == nil)
    }

    try rym.start()
    let (final, _) = try dictate(3) {
        try pump(3) {
            try check("no words while it is off: \(words())", words().isEmpty)
            return false
        }
        try check("the overlay shows the take: \(shown())", shown().hasPrefix("Recording 0:0"))
    }
    print("PASS off at first: the overlay shows no words")

    try rym.logs("preview, a pass takes") { try enable(true) }
    pump(0.3)
    try picture("preview settings", rym, .normal)
    let slow = app.window.map { texts(tree($0)).contains { $0.contains("too slow") } } == true
    if slow {
        let (text, _) = try dictate(4) {
            try pump(4) {
                try check("no words with a slow model", words().isEmpty)
                return false
            }
        }
        try check("the text is the same as without a preview", text == final)
        print("PASS a model that is too slow gives no preview, and Settings says so")
        try rym.quit()
        return
    }

    var first = 0.0
    var longest = ""
    let (text, _) = try dictate(20) {
        let pressed = Date()
        let cursor = page.text.selectedRange()
        try waitFor("the first words, not \(shown())") { !words().isEmpty }
        first = Date().timeIntervalSince(pressed)
        let empty = overlay.frame!
        pump(3)
        try picture("preview short", rym, .statusBar)
        var heights: Set<CGFloat> = [empty.height]
        // The clip is over after 29 s. A slow Mac needs longer to read it.
        try waitFor("words of the last windows, not \(longest)", timeout: 60) {
            let shown = words()
            if shown.count > longest.count { longest = shown }
            if let frame = overlay.frame { heights.insert(frame.height) }
            try page.checkFocus("while words appear")
            try check("the cursor did not move", page.text.selectedRange() == cursor)
            try check("no word is in the field before the end", page.text.string.isEmpty)
            pump(0.1)
            return longest.components(separatedBy: "budget").count > 3
        }
        try picture("preview long", rym, .statusBar)
        try check("the overlay keeps its size: \(heights)", heights.count == 1 && heights.max()! < 300)
    }
    try check("the text is the same as without a preview: \(text)", text == final)
    try pasteNothingMore("after a take with a preview")
    print("PASS words appear, the focus and the cursor stay, and only the final text is pasted, once")
    print("     press->first words: \(Int(first * 1000)) ms, then up to \(longest.count) characters: \(longest)")

    try page.focus()
    page.text.string = ""
    try checkKeyboard(page)
    tap(f13)
    try waitFor("words before a cancel") { !words().isEmpty }
    let cancelled = words()
    tap(escape)
    try waitFor("the overlay to go after Escape", timeout: 3) { overlay.frame == nil }
    try pasteNothingMore("after a cancel")
    try check("a cancelled take pastes nothing", page.text.string.isEmpty)
    try page.checkFocus("after a cancel")
    print("PASS Escape discards the words")

    let word = cancelled.lowercased().components(separatedBy: .letters.inverted).max { $0.count < $1.count }!
    let files = FileManager.default.enumerator(at: rym.folder, includingPropertiesForKeys: [.isRegularFileKey])!
    for case let file as URL in files where file.lastPathComponent != "models" {
        guard let data = try? Data(contentsOf: file) else { continue }
        let content = String(decoding: data, as: UTF8.self).lowercased()
        try check("no word in \(file.lastPathComponent)", !content.contains(word))
    }
    print("PASS no words in a file or a log")

    var kept = ""
    try app.openSettings("Models")
    try rym.logs("preview, a pass takes") {
        (kept, _) = try dictate(8) {
            try waitFor("words before the model is unloaded") { !words().isEmpty }
            try app.click("Unload")
            try waitFor("the unload, which must not wait for the preview", timeout: 3) {
                app.inSettings(kAXButtonRole, "Load") != nil
            }
            try waitFor("the words to go", timeout: 4) { words().isEmpty }
            try page.checkFocus("when the model is unloaded")
        }
    }
    try check("the text is the same after an unload: \(kept)", kept == final)
    let (again, _) = try dictate(8) { try waitFor("words with the model loaded again") { !words().isEmpty } }
    try check("the text is the same with the model loaded again", again == final)
    print("PASS an unload ends the preview at once, and the take still gets its text")

    // The time of a short clip varies less. The two take turns, because other work on the Mac slows both
    // down. The lengths differ, so that the preview is reading at some of the ends.
    try rym.quit()
    try file.write(to: long)
    try rym.start()
    var times: [Bool: [Double]] = [true: [], false: []]
    var sizes: [Bool: UInt64] = [:]
    for round in 0..<rounds {
        for on in [false, true] {
            if on {
                try rym.logs("preview, a pass takes") { try enable(true) }
            } else {
                try enable(false)
            }
            pump(0.5)
            let (text, took) = try dictate(2 + Double(round % 9) * 0.31) {
                if !on {
                    try pump(1.5) {
                        try check("no words while it is off again", words().isEmpty)
                        return false
                    }
                }
            }
            try check("the text of round \(round)", text == expected)
            times[on]!.append(took)
            sizes[on] = memory(rym.pid)
        }
    }
    print("PASS off again: no words")
    print("release->text of the short clip, and the memory after it")
    for on in [false, true] {
        print("  preview \(on ? "on " : "off")  \(summary(times[on]!))  \(sizes[on]! / 1_000_000) MB")
    }
    try rym.quit()
}
