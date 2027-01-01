import AppKit

func summary(_ values: [Double]) -> String {
    let ms = values.map { Int(($0 * 1000).rounded()) }.sorted()
    return "median \(ms[ms.count / 2]) ms, range \(ms[0])-\(ms[ms.count - 1]) ms, n=\(ms.count)"
}

/// Runs `body` with a copy of RYM.app, or of the tool in its place, that macOS has never seen, as after
/// the first download. The copy has a bundle ID of its own, because macOS keeps the compiled GPU code of
/// each app under its ID.
func withFreshCopy(of rym: RYM, _ body: (URL) throws -> Void) throws {
    let id = "io.github.odumpling.rym.first-launch-\(UUID().uuidString)"
    let cache = URL(filePath: String(
        cString: [CChar](unsafeUninitializedCapacity: Int(PATH_MAX)) {
            $1 = confstr(_CS_DARWIN_USER_CACHE_DIR, $0.baseAddress, $0.count)
        }))
    let library = URL.libraryDirectory
    let traces = [cache, library.appending(path: "Caches"), library.appending(path: "WebKit")]
        .map { $0.appending(path: id) }
    defer {
        rym.crash()
        for trace in traces { try? FileManager.default.removeItem(at: trace) }
    }

    let copy = rym.folder.appending(path: "RYM.app")
    let contents = copy.appending(path: "Contents")
    let program = contents.appending(path: "MacOS/rym-desktop")
    try FileManager.default.copyItem(
        at: RYM.Host.app.url.appending(path: "../../..").standardized, to: copy)
    if rym.host == .cli {
        try FileManager.default.removeItem(at: program)
        try FileManager.default.copyItem(at: rym.host.url, to: program)
    }
    let plist = contents.appending(path: "Info.plist")
    let info = NSMutableDictionary(contentsOf: plist)!
    info["CFBundleIdentifier"] = id
    try info.write(to: plist)
    let sign = Process()
    sign.executableURL = URL(filePath: "/usr/bin/codesign")
    sign.arguments = ["--force", "--sign", "-", copy.path]
    sign.standardError = FileHandle.nullDevice
    try sign.run()
    sign.waitUntilExit()
    try check("the copy is signed", sign.terminationStatus == 0)
    try body(program)
}

func measureFirstLaunch(_ wav: URL) throws {
    let page = Page("first launch")
    defer { page.window.close() }
    var early = 0
    print("first launch->ready, before macOS has compiled the GPU code")
    for host in RYM.Host.allCases {
        var times: [Double] = []
        for _ in 0..<3 {
            let rym = try RYM(host, hears: wav)
            defer { rym.stop() }
            try withFreshCopy(of: rym) { program in
                try page.focus()
                var (pressed, released) = (false, false)
                times.append(
                    try rym.start(program) { elapsed in
                        // A hold in the middle of the launch. It must not delay the look for "ready".
                        if elapsed > 1, !pressed {
                            pressed = true
                            early += 1
                            try checkKeyboard(page)
                            post(rightOption, down: true)
                        }
                        if elapsed > 1.5, !released {
                            released = true
                            post(rightOption, down: false)
                        }
                    })
                post(rightOption, down: false)
                pump(0.1)
                try check("a hold before RYM is ready records nothing", rym.count("recording,") == 0)
                try page.focus()
                try hold(in: page) {
                    try waitFor("a hold after RYM is ready", timeout: 2) { rym.count("recording,") == 1 }
                }
            }
        }
        print("  \(host)  \(summary(times))")
    }
    print("  \(early) holds before ready started no recording, and the first one after it always did")
}

/// The app and the tool on the same model, clip and window. Every number is for a take whose text
/// arrived exactly.
func measure(_ wav: URL, _ expected: String, rounds: Int) throws {
    let page = Page("timings")
    defer { page.window.close() }
    // Both run at once and take turns, so that a busy moment of the Mac hits both. Each has its key.
    let sides = try RYM.Host.allCases.map { host in
        (rym: try RYM(host, hears: wav, hold: host == .app ? f13 : rightOption),
         key: host == .app ? f13 : rightOption)
    }
    defer { for side in sides { side.rym.stop() } }

    print("later launch->ready")
    var starts: [[Double]] = [[], []]
    var overlays: [Double] = []
    for start in 0..<5 {
        for (i, side) in sides.enumerated() {
            if start > 0 { try side.rym.quit() }
            starts[i].append(try side.rym.start())
            try page.focus()
            // The first hold after a launch, right after RYM is ready.
            let pressed = Date()
            try hold(side.key, in: page) {
                if side.rym.host == .app {
                    try waitFor("the first overlay", timeout: 3) { Overlay(pid: side.rym.pid).frame != nil }
                    overlays.append(Date().timeIntervalSince(pressed))
                }
                try waitFor("the first take of the \(side.rym.host)", timeout: 2) {
                    side.rym.count("recording,") == 1
                }
                try checkKeyboard(page)
                tap(shift)
                try waitFor("another key to cancel it") { side.rym.count("discarded") == 1 }
            }
        }
    }
    for (i, side) in sides.enumerated() {
        print("  \(side.rym.host)  \(summary(starts[i]))")
    }
    print("press->first overlay after a launch\n  app  \(summary(overlays))")

    var times: [[[Double]]] = [[[], [], []], [[], [], []]]
    for _ in 0..<rounds {
        for (i, side) in sides.enumerated() {
            // As long as a person waits between takes, so that the GPU has clocked down.
            pump(1.5)
            page.text.string = ""
            page.text.read = nil
            var (released, arrived) = (Date(), Date())
            try side.rym.logs("release->pasted") {
                released = try hold(side.key, in: page) { pump(0.35) }
                try waitFor("the text from the \(side.rym.host)") {
                    arrived = Date()
                    return page.text.string == expected
                }
            }
            // The host logs one line per finished take, so its last one is about this take.
            let line = side.rym.log.components(separatedBy: "release->transcript ").last ?? ""
            guard let transcript = Double(line.prefix { $0.isNumber }), let read = page.text.read
            else { throw Failure("no time for the transcript or the clipboard") }
            times[i][0].append(transcript / 1000)
            times[i][1].append(read.timeIntervalSince(released))
            times[i][2].append(arrived.timeIntervalSince(released))
            if transcript > 1000 {
                print("  slow: \(side.rym.host) \(Int(transcript)) ms at \(released.formatted(date: .omitted, time: .standard))")
            }
        }
    }
    let labels = [
        "release->transcript, by RYM's clock",
        "release->clipboard read by the target app",
        "release->text verified in the target field",
    ]
    for (number, label) in labels.enumerated() {
        print(label)
        for (i, side) in sides.enumerated() {
            print("  \(side.rym.host)  \(summary(times[i][number]))")
        }
    }
}

/// The same clip in a mode that uses the language model on this Mac, already loaded. Every number is for
/// a take whose text arrived exactly. No other RYM may run, because the tool has the same key.
func measureFormatting(_ wav: URL, _ expected: String, rounds: Int) throws {
    guard let model = languageModel else { return print("SKIP formatting: the language model is not on this Mac") }
    let page = Page("formatting timings")
    defer { page.window.close() }
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    try JSONEncoder().encode(["path": model.path])
        .write(to: rym.folder.appending(path: "settings/language-model.json"))
    let prompt = "Fix punctuation and capitals. Keep the words."
    let mode = ["id": "1", "name": "Clean", "prompt": prompt, "model": "local"]
    try JSONSerialization.data(withJSONObject: ["selected": "1", "custom": [mode]])
        .write(to: rym.folder.appending(path: "settings/modes.json"))
    try rym.start()
    let lines = ["release->transcript", "transcript->formatted"]
    var times: [[Double]] = [[], [], []]
    // The first take loads the model and does not count.
    for round in 0...rounds {
        pump(1.5)
        page.text.string = ""
        try page.focus()
        var (released, arrived) = (Date(), Date())
        let formatted = rym.count(lines[1])
        try rym.logs("release->pasted") {
            released = try hold(in: page) { pump(0.35) }
            try waitFor("the formatted text", timeout: 60) {
                arrived = Date()
                return !page.text.string.isEmpty
            }
        }
        // The model has nothing to correct in this clip.
        try check("the text arrived once: \(page.text.string)", page.text.string == expected)
        try check("the language model wrote it", rym.count(lines[1]) == formatted + 1)
        if round == 0 { continue }
        for (number, line) in lines.enumerated() {
            let last = rym.log.components(separatedBy: "\(line) ").last ?? ""
            guard let time = Double(last.prefix { $0.isNumber }) else { throw Failure("no time for \(line)") }
            times[number].append(time / 1000)
        }
        times[2].append(arrived.timeIntervalSince(released))
    }
    print("in a mode with the language model on this Mac")
    for (line, time) in zip(lines + ["release->text in the target field"], times) {
        print("  \(line)  \(summary(time))")
    }
}
