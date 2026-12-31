import AppKit
import ApplicationServices

/// Loads a language model in Settings and unloads it. Its process must not outlive that, or RYM. Saves
/// pictures of Settings to the folder in `RYM_SCREENSHOTS`.
func testLanguageModel(_ wav: URL) throws {
    let variable = ProcessInfo.processInfo.environment["RYM_LANGUAGE_MODEL"]
    let model = variable.map { URL(filePath: $0) }
        ?? URL.homeDirectory.appending(path: ".cache/rym-test-models/gemma-4-E2B_q4_0-it.gguf")
    try check("there is a model at \(model.path)", FileManager.default.fileExists(atPath: model.path))

    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)
    let settings = rym.folder.appending(path: "settings/language-model.json")
    func choose(_ path: String) throws { try JSONEncoder().encode(["path": path]).write(to: settings) }

    /// The helpers that this RYM started.
    func helpers() throws -> [pid_t] {
        let list = Process(), output = Pipe()
        list.executableURL = URL(filePath: "/usr/bin/pgrep")
        list.arguments = ["-P", "\(rym.process.processIdentifier)", "-x", "rym-language-model"]
        list.standardOutput = output
        try list.run()
        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        return text.split(separator: "\n").compactMap { pid_t($0) }
    }
    func button(_ label: String) -> AXUIElement? {
        app.window.flatMap { find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(label, $0) } }
    }
    func waitForText(_ text: String) throws {
        try waitFor("Settings to say \(text)", timeout: 60) {
            app.window.map { texts(tree($0)).contains { $0.contains(text) } } ?? false
        }
    }
    func shot(_ name: String) throws {
        guard let shots = ProcessInfo.processInfo.environment["RYM_SCREENSHOTS"] else { return }
        let list = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]]
        let window = list?.first {
            $0[kCGWindowOwnerPID as String] as? pid_t == rym.process.processIdentifier
                && $0[kCGWindowLayer as String] as? Int == 0
        }
        guard let id = window?[kCGWindowNumber as String] as? Int else { return }
        // The section can be below the part of the window that shows.
        for text in app.window.map(tree) ?? [] where string(text, kAXValueAttribute) == "Language model" {
            AXUIElementPerformAction(text, "AXScrollToVisible" as CFString)
        }
        pump(0.5)
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", "\(id)", "\(shots)/\(name).png"]
        try capture.run()
        while capture.isRunning { pump(0.01) }
    }

    try choose("/nowhere/missing.gguf")
    try rym.start()
    try app.openSettings()
    try app.press("Load") { button("Load") }
    try waitForText("the file is missing")
    try shot("missing")
    try check("no helper is left after a failure", try helpers().isEmpty)

    try choose(model.path)
    try app.press("Load") { button("Load") }
    try waitForText("Loaded.")
    try shot("loaded")
    try check("one helper runs", try helpers().count == 1)
    try app.press("Unload") { button("Unload") }
    try waitForText("Not loaded.")
    try waitFor("the helper to end") { try helpers().isEmpty }
    print("PASS Settings shows a missing model, and loads and unloads one")

    try app.press("Load") { button("Load") }
    try waitForText("Loaded.")
    let helper = try helpers()[0]
    try rym.quit()
    try waitFor("the helper to end with RYM") { kill(helper, 0) != 0 }
    print("PASS the helper ends with RYM")
}
