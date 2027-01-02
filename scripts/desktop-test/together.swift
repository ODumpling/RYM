import AppKit
import ApplicationServices

/// Runs the app and `rym run` on the same data folder, as on the Mac of a user. Only the first one
/// may dictate, and the other says why it does not.
func testTogether(_ wav: URL, _ expected: String) throws {
    let page = Page("together page")
    defer { page.window.close() }
    let app = try RYM(.app, hears: wav)
    defer { app.stop() }
    let tool = try RYM(.cli, hears: wav, with: app)
    defer { tool.stop() }
    let settings = App(app)

    func takes() -> Int { app.count("recording,") + tool.count("recording,") }
    func dictateOnce(_ when: String) throws {
        try page.focus()
        page.text.string = ""
        let before = takes()
        try hold(in: page) { pump(0.4) }
        // Without a failure of its own, so that the check below says what arrived.
        pump(20) { page.text.string.contains(expected) }
        // A second text would come just after the first.
        pump(3)
        let texts = page.text.string.components(separatedBy: expected).count - 1
        try check(
            "one press \(when) gives one take and the text once, not \(takes() - before) takes and "
                + "the text \(texts) times: “\(page.text.string)”",
            takes() - before == 1 && page.text.string == expected)
    }

    // MARK: The app was first

    try app.start()
    try tool.launch()
    try waitFor("rym run to start or to give up", timeout: 60) {
        tool.count("ready") == 1 || !tool.isRunning
    }
    try dictateOnce("with the app and rym run")
    try check("rym run ends with an error", tool.hasFailed)
    try check("rym run says why: \(tool.log)", tool.log.contains("only one RYM can dictate at a time"))
    print("PASS while the app runs, rym run says why it does not, and one press gives the text once")

    let transcribe = Process(), output = Pipe()
    transcribe.executableURL = RYM.Host.cli.url
    transcribe.arguments = ["transcribe", wav.path]
    transcribe.environment = ProcessInfo.processInfo.environment
        .merging(["RYM_DATA_DIR": app.folder.path]) { $1 }
    transcribe.standardOutput = output
    transcribe.standardError = FileHandle.nullDevice
    try transcribe.run()
    defer { if transcribe.isRunning { transcribe.terminate() } }
    try waitFor("rym transcribe to end", timeout: 60) { !transcribe.isRunning }
    let printed = String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
    try check(
        "rym transcribe prints the text: “\(printed)”",
        transcribe.terminationStatus == 0 && printed == expected + "\n")
    print("PASS rym transcribe works while the app runs")

    // MARK: The tool was first

    app.crash()
    try tool.start()
    print("PASS after kill -9 of the app, rym run starts")

    try app.launch()
    try waitFor("Settings to say why the app does not dictate", timeout: 60) {
        settings.window.map {
            texts(tree($0)).contains { $0.contains("“rym run” is dictating in a terminal") }
        } ?? false
    }
    try check("the app does not listen to the keyboard", eventTaps(app.pid) == 0)
    try check("rym run still does", eventTaps(tool.pid) > 0)
    try dictateOnce("with rym run and the app")
    print("PASS while rym run runs, the app says why it does not listen, and one press gives the text once")

    tool.crash()
    try app.logs("ready") { try settings.click("Check Again") }
    try check("the app listens to the keyboard", eventTaps(app.pid) > 0)
    try dictateOnce("after Check Again")
    print("PASS after kill -9 of rym run and Check Again, the app dictates")
    try app.quit()
}
