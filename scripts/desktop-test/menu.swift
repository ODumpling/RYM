import AppKit
import ApplicationServices
import CoreAudio

/// The menu of RYM, as a screen reader uses it.
private struct MenuBar {
    let app: App

    func submenu(_ start: String) -> AXUIElement? { app.menu().flatMap { find($0) { title($0).hasPrefix(start) } } }
    /// The items below this one, with their check marks.
    func items(_ start: String) -> [String] {
        let all = submenu(start).map { tree($0).dropFirst() } ?? []
        return all.filter { string($0, kAXRoleAttribute) == kAXMenuItemRole && title($0) != "" }.map {
            (string($0, kAXMenuItemMarkCharAttribute) == nil ? "" : "✓ ") + title($0)
        }
    }
    func close() {
        app.menu().map { _ = AXUIElementPerformAction($0, kAXCancelAction as CFString) }
        // macOS goes on listing the items of a closed menu.
        pump(0.3)
    }
    func expect(_ start: String, _ wanted: @escaping ([String]) -> Bool) throws {
        var shown: [String] = []
        try waitFor("other items than \(shown) in \(start)") {
            try app.openMenu()
            shown = items(start)
            close()
            return wanted(shown)
        }
    }
    func choose(_ item: String, _ start: String) throws {
        try app.openMenu()
        try app.press("\(item) in \(start)") { submenu(start).flatMap { find($0) { title($0) == item } } }
        pump(0.3)
    }
}

/// Reads the menu, and switches the microphone and the speech model in it. Needs the default model.
func testMenu(_ wav: URL, _ expected: String) throws {
    let page = Page("menu page")
    defer { page.window.close() }
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)

    let folder = rym.folder.appending(path: "models").resolvingSymlinksInPath()
    let mine = rym.folder.appending(path: "mine.bin")
    try FileManager.default.copyItem(at: folder.appending(path: "ggml-large-v3-turbo-q5_0.bin"), to: mine)
    func settings(_ name: String) -> URL { rym.folder.appending(path: "settings/\(name).json") }
    try JSONEncoder().encode(["path": mine.path]).write(to: settings("model"))
    let gone = ["chosen": ["id": "gone", "name": "Headset"]]
    try JSONEncoder().encode(gone).write(to: settings("microphone"))
    try rym.start()

    let menu = MenuBar(app: app)

    try app.openMenu()
    let all = app.menu().map { children($0).map(title).filter { $0 != "" } } ?? []
    print("menu: \(all)")
    for name in ["Open RYM", "Start Meeting", "Meetings…", "History…", "Copy Last Transcript", "Settings…", "Quit RYM"] {
        try check("the menu has \(name)", all.contains(name))
    }
    for name in ["Pause Meeting", "Mute Me in Meeting", "Stop Sharing"] {
        try check("\(name) is not there now", !all.contains { $0.hasPrefix(name) })
    }
    try picture("menu", rym, .popUpMenu)
    menu.close()
    print("PASS the menu has what can be done now")

    try menu.expect("Microphone: ") { $0.contains("✓ Headset (Not Connected)") }
    guard let automatic = menu.items("Microphone: ").first, automatic.hasSuffix(" (Default)") else {
        throw Failure("no default microphone first: \(menu.items("Microphone: "))")
    }
    let name = String(automatic.dropLast(" (Default)".count))
    try check("the default one is used meanwhile", menu.submenu("Microphone: \(automatic)") != nil)
    try menu.choose(name, "Microphone: ")
    try menu.expect("Microphone: ") { $0.contains("✓ \(name)") && !$0.contains { $0.contains("Headset") } }
    try rym.quit()
    try rym.start()
    try menu.expect("Microphone: ") { $0.contains("✓ \(name)") }
    try menu.choose(automatic, "Microphone: ")
    try menu.expect("Microphone: ") { $0.first == "✓ \(automatic)" && $0.contains(name) }
    print("PASS a microphone stays the choice after a restart, and while it is not connected")

    let whisper = "Whisper large-v3-turbo"
    try menu.expect("Speech Model: mine.bin") { $0 == [whisper, "✓ mine.bin", "Model Library…"] }
    try menu.choose(whisper, "Speech Model: ")
    try menu.expect("Speech Model: \(whisper)") { $0 == ["✓ \(whisper)", "mine.bin", "Model Library…"] }
    // macOS takes the mark away from the one in use.
    try menu.choose(whisper, "Speech Model: ")
    try menu.expect("Speech Model: \(whisper)") { $0 == ["✓ \(whisper)", "mine.bin", "Model Library…"] }
    try page.focus()
    page.text.string = ""
    try hold(in: page) { pump(0.4) }
    try waitFor("the text", timeout: 90) { page.text.string == expected }
    try menu.choose("Model Library…", "Speech Model: ")
    try waitFor("the library") { app.inSettings(kAXButtonRole, "Back to Models") != nil }
    try app.openMenu()
    try app.press("History… in the menu") { menu.submenu("History…") }
    try waitFor("Home without Settings") {
        app.inSettings(kAXButtonRole, "Close Settings") == nil
            && app.inSettings(kAXButtonRole, "Home").flatMap { string($0, "AXARIACurrent") } == "page"
    }
    print("PASS the menu switches the speech model, and opens the library and the history")
    try rym.quit()
    try testMeetingMicrophone()
}

/// Chooses an input during a meeting, and unplugs it.
private func testMeetingMicrophone() throws {
    if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
        return print("SKIP a microphone for a meeting: needs RYM.app's own permissions")
    }
    guard let loop = devices().first(where: { text($0, kAudioObjectPropertyName) == loopback }) else {
        return print("SKIP a microphone for a meeting: needs the audio device \(loopback)")
    }
    let rym = try RYM(.app, hears: nil)
    defer { rym.stop() }
    try rym.start()
    let app = App(rym), menu = MenuBar(app: app)
    try menu.expect("Microphone: ") { $0.count > 1 }
    let automatic = menu.items("Microphone: ")[0].replacing("✓ ", with: "")
    let name = String(automatic.dropLast(" (Default)".count))
    let headset = "RYM test headset"
    let description: [String: Any] = [
        kAudioAggregateDeviceNameKey: headset, kAudioAggregateDeviceUIDKey: UUID().uuidString,
        kAudioAggregateDeviceSubDeviceListKey: [
            [kAudioSubDeviceUIDKey: text(loop, kAudioDevicePropertyDeviceUID)]
        ],
    ]
    var device = AudioObjectID(0)
    try check(
        "a second input appears",
        AudioHardwareCreateAggregateDevice(description as CFDictionary, &device) == noErr)
    var isPluggedIn = true
    defer { if isPluggedIn { AudioHardwareDestroyAggregateDevice(device) } }
    try menu.expect("Microphone: ") { $0.contains(headset) }
    let controls = Controls(app: app)
    try controls.choose("Start Meeting")
    try controls.expect("Recording a meeting")
    try controls.expect(name)
    try menu.choose(headset, "Microphone: ")
    try controls.expect(headset)
    AudioHardwareDestroyAggregateDevice(device)
    isPluggedIn = false
    try waitFor("the default input to come back: \(controls.says)") {
        controls.says.contains(name) && !controls.says.contains(headset)
    }
    try menu.expect("Microphone: \(automatic)") { $0.contains("✓ \(headset) (Not Connected)") }
    try menu.choose(automatic, "Microphone: ")
    try controls.choose("Pause Meeting")
    try controls.expect("Meeting paused")
    try controls.choose("Mute Me in Meeting")
    try controls.choose("Stop Meeting")
    try waitFor("the items of a meeting to go") {
        try app.openMenu()
        let all = app.menu().map { children($0).map(title) } ?? []
        menu.close()
        return all.contains("Start Meeting") && !all.contains { $0.hasPrefix("Mute") || $0.hasSuffix("e Meeting") }
    }
    print("PASS a meeting changes over to the microphone that the user chooses, and back when it is gone")
}
