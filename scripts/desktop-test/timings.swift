import AppKit

func summary(_ values: [Double]) -> String {
    let ms = values.map { Int(($0 * 1000).rounded()) }.sorted()
    return "median \(ms[ms.count / 2]) ms, range \(ms[0])-\(ms[ms.count - 1]) ms, n=\(ms.count)"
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

    print("launch->ready, with the model file in the disk cache")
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
        print("  \(side.rym.host)  first \(Int(starts[i][0] * 1000)) ms; later \(summary(Array(starts[i][1...])))")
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
