import AppKit

func summary(_ values: [Double]) -> String {
    let ms = values.map { Int(($0 * 1000).rounded()) }.sorted()
    return "median \(ms[ms.count / 2]) ms, range \(ms[0])-\(ms[ms.count - 1]) ms, n=\(ms.count)"
}

/// Launches a copy that macOS has never seen, as after the first download. The copy has a bundle ID
/// of its own, because macOS keeps the compiled GPU code of each app under its ID.
func measureFirstLaunch(_ wav: URL) throws {
    let page = Page("first launch")
    defer { page.window.close() }
    print("first launch->ready, before macOS has compiled the GPU code")
    for host in RYM.Host.allCases {
        var times: [Double] = []
        for _ in 0..<3 {
            let id = "io.github.odumpling.rym.first-launch-\(getpid())"
            let rym = try RYM(host, hears: wav)
            defer { rym.stop() }
            let cache = URL(filePath: String(
                cString: [CChar](unsafeUninitializedCapacity: Int(PATH_MAX)) {
                    $1 = confstr(_CS_DARWIN_USER_CACHE_DIR, $0.baseAddress, $0.count)
                }))
            let library = URL.libraryDirectory
            let traces = [cache, library.appending(path: "Caches"), library.appending(path: "WebKit")]
                .map { $0.appending(path: id) }
            defer { for trace in traces { try? FileManager.default.removeItem(at: trace) } }

            let copy = rym.folder.appending(path: "RYM.app")
            let contents = copy.appending(path: "Contents")
            let program = contents.appending(path: "MacOS/rym-desktop")
            try FileManager.default.copyItem(
                at: RYM.Host.app.url.appending(path: "../../..").standardized, to: copy)
            if host == .cli {
                try FileManager.default.removeItem(at: program)
                try FileManager.default.copyItem(at: host.url, to: program)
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

            try page.focus()
            var early = false
            times.append(
                try rym.start(program) { elapsed in
                    // A hold in the middle of the launch.
                    if elapsed > 3, !early {
                        early = true
                        try hold(in: page) { pump(0.5) }
                    }
                })
            try check("the launch took long enough for the early hold", early)
            try check("a hold before RYM is ready does nothing", rym.count("recording,") == 0)
            try page.focus()
            try hold(in: page) {
                try waitFor("a hold after RYM is ready", timeout: 2) { rym.count("recording,") == 1 }
            }
        }
        print("  \(host)  \(summary(times))")
    }
    print("  a hold before ready started no recording, and the first one after it did, each time")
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
    for start in 0..<5 {
        for (i, side) in sides.enumerated() {
            if start > 0 { try side.rym.quit() }
            starts[i].append(try side.rym.start())
            try page.focus()
            // The first hold after a launch, right after RYM is ready.
            try hold(side.key, in: page) {
                try waitFor("the first take of the \(side.rym.host)", timeout: 2) {
                    side.rym.count("recording,") == 1
                }
            }
        }
    }
    for (i, side) in sides.enumerated() {
        print("  \(side.rym.host)  \(summary(starts[i]))")
    }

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
            let line = side.rym.log.components(separatedBy: "release->transcript ").last!
            times[i][0].append(Double(line.prefix { $0.isNumber })! / 1000)
            times[i][1].append(page.text.read!.timeIntervalSince(released))
            times[i][2].append(arrived.timeIntervalSince(released))
            if times[i][0].last! > 1 {
                print("  slow: \(side.rym.host) \(line.prefix { $0.isNumber }) ms at \(released.formatted(date: .omitted, time: .standard))")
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
