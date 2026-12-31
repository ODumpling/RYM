import AVFoundation
import AppKit
import CoreAudio

private let system = AudioObjectID(kAudioObjectSystemObject)
/// It plays what it gets into its own input, so it is a microphone that the test controls.
private let loopback = "BlackHole 2ch"

private func address(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(
        mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain)
}

private func devices() -> [AudioObjectID] {
    var (address, size) = (address(kAudioHardwarePropertyDevices), UInt32(0))
    AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size)
    var devices = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
    AudioObjectGetPropertyData(system, &address, 0, nil, &size, &devices)
    return devices
}

private func text(_ device: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String {
    audio(device, selector, nil as Unmanaged<CFString>?).flatMap { $0?.takeRetainedValue() as String? } ?? ""
}

private func setDefault(_ selector: AudioObjectPropertySelector, _ device: AudioObjectID) throws {
    var (address, device) = (address(selector), device)
    let size = UInt32(MemoryLayout<AudioObjectID>.size)
    let status = AudioObjectSetPropertyData(system, &address, 0, nil, size, &device)
    try check("the default device changes", status == noErr)
}

private func setRate(_ device: AudioObjectID, _ rate: Double) throws {
    var (address, rate) = (address(kAudioDevicePropertyNominalSampleRate), rate)
    let size = UInt32(MemoryLayout<Double>.size)
    let status = AudioObjectSetPropertyData(device, &address, 0, nil, size, &rate)
    try check("the sample rate changes", status == noErr)
}

/// Nanoseconds on the clock of the events.
private func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }

/// A steady tone on one device, or on the default output.
private final class Tone {
    private let player: AVAudioPlayer

    init(_ hertz: Double, on device: AudioObjectID?, in folder: URL) throws {
        let file = folder.appending(path: "\(Int(hertz)).wav")
        try write((0..<16_000).map { Int16(6000 * sin(Double($0) * hertz * 2 * .pi / 16_000)) }, to: file)
        player = try AVAudioPlayer(contentsOf: file)
        player.numberOfLoops = -1
        if let device { player.currentDevice = text(device, kAudioDevicePropertyDeviceUID) }
        try check("a tone of \(Int(hertz)) Hz plays", player.play())
    }

    func stop() { player.stop() }
    deinit { player.stop() }
}

/// Which sources macOS shows as in use by RYM, as the dot in the menu bar and Control Center do.
private final class Indicators {
    private let process = Process()
    private let file: URL

    init(in folder: URL) throws {
        file = folder.appending(path: "indicators")
        try Data().write(to: file)
        process.executableURL = URL(filePath: "/usr/bin/log")
        process.arguments = [
            "stream", "--style", "compact", "--predicate",
            "subsystem == 'com.apple.controlcenter' && category == 'sensor-indicators'",
        ]
        process.standardOutput = try FileHandle(forWritingTo: file)
        try process.run()
        try waitFor("the system log") { log.contains("Filtering") || log.contains("Timestamp") }
        pump(0.5)
    }

    private var log: String { (try? String(contentsOf: file, encoding: .utf8)) ?? "" }

    var shown: Set<String> {
        let line = log.split(separator: "\n").last { $0.contains("Active activity attributions changed to") }
        return Set(["mic", "aud"].filter { line?.contains("\"\($0):io.github.odumpling.rym\"") == true })
    }

    func expect(_ sources: Set<String>, _ when: String) throws {
        try waitFor("macOS to show \(sources.sorted()) \(when), not \(shown.sorted())", timeout: 5) {
            shown == sources
        }
    }

    func stop() {
        process.terminate()
        process.waitUntilExit()
    }
}

/// What RYM recorded, as `RYM_MEETING_DIR` has it.
private struct Recorded {
    struct Line: Decodable {
        let kind: String
        let track: String
        let at: UInt64
        var to: UInt64?
        var count: Int?
        var input: String?
        var why: String?
        var end: UInt64 { at + UInt64(count ?? 0) * 62_500 }
    }

    let events: [Line]
    private let samples: [String: [Float]]

    init(_ folder: URL) throws {
        let lines = try String(contentsOf: folder.appending(path: "events.jsonl"), encoding: .utf8)
        events = lines.split(separator: "\n").compactMap {
            try? JSONDecoder().decode(Line.self, from: Data($0.utf8))
        }
        samples = try Dictionary(uniqueKeysWithValues: ["microphone", "system"].map { track in
            let data = try Data(contentsOf: folder.appending(path: "\(track).f32"))
            return (track, data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) })
        })
    }

    func of(_ track: String, _ kind: String) -> [Line] { events.filter { $0.track == track && $0.kind == kind } }

    /// The samples from one time to another, and the time of the first one.
    func sound(_ track: String, _ from: UInt64, _ to: UInt64) -> (at: UInt64, samples: ArraySlice<Float>) {
        var (first, index, found) = (UInt64(0), 0, samples[track]![..<0])
        for buffer in of(track, "audio") {
            let next = index + buffer.count!
            if buffer.end > from, buffer.at < to {
                let skip = buffer.at < from ? Int((from - buffer.at) / 62_500) : 0
                let keep = min(buffer.count!, Int((to - buffer.at) / 62_500))
                if found.isEmpty {
                    first = buffer.at + UInt64(skip) * 62_500
                    found = samples[track]![(index + skip)..<(index + max(skip, keep))]
                } else {
                    found = samples[track]![found.startIndex..<(index + keep)]
                }
            }
            index = next
        }
        return (first, found)
    }

    /// The amplitude of a tone in this time, where the tones of this test have 0.18.
    private func level(_ hertz: Double, _ track: String, _ from: UInt64, _ to: UInt64) -> Double {
        let samples = sound(track, from, to).samples
        var (a, b) = (0.0, 0.0)
        for (i, sample) in samples.enumerated() {
            let phase = Double(i) * hertz * 2 * .pi / 16_000
            a += Double(sample) * cos(phase)
            b += Double(sample) * sin(phase)
        }
        return samples.isEmpty ? 0 : 2 * (a * a + b * b).squareRoot() / Double(samples.count)
    }

    /// The sound in this time in parts of 50 ms.
    private func windows(_ track: String, _ from: UInt64, _ to: UInt64) -> [(UInt64, UInt64)] {
        let step: UInt64 = 50_000_000
        return of(track, "audio").filter { $0.end > from && $0.at < to }.flatMap { buffer in
            let end = min(buffer.end, to)
            return stride(from: max(buffer.at, from), to: end, by: Int(step)).map {
                (min($0, end - step), min($0, end - step) + step)
            }
        }
    }

    /// How loud the tone is for most of this time. A tone that skips keeps it, unlike in one long piece.
    func median(_ hertz: Double, _ track: String, _ from: UInt64, _ to: UInt64) -> Double {
        let levels = windows(track, from, to).map { level(hertz, track, $0, $1) }.sorted()
        return levels.isEmpty ? 0 : levels[levels.count / 2]
    }

    /// The loudest sample in this time.
    func peak(_ track: String, _ from: UInt64, _ to: UInt64) -> Float {
        sound(track, from, to).samples.reduce(0) { max($0, abs($1)) }
    }

    /// The most that the tone stands out from its neighbours in any 50 ms, and when. A click or a cut
    /// in another tone is as loud at the frequencies beside it.
    func trace(_ hertz: Double, _ track: String, _ from: UInt64, _ to: UInt64) -> (level: Double, at: UInt64) {
        windows(track, from, to).map { start, end in
            let level = { level($0, track, start, end) }
            return (level(hertz) - max(level(hertz - 200), level(hertz + 200)), start)
        }.max { $0.0 < $1.0 } ?? (0, from)
    }

    /// When the first sound after this time comes.
    func onset(_ track: String, after from: UInt64) -> UInt64? {
        let (at, samples) = sound(track, from, from + 2_000_000_000)
        return samples.firstIndex { abs($0) > 0.02 }.map { at + UInt64($0 - samples.startIndex) * 62_500 }
    }

    /// Checks that from each `on` to its `off`, sound or a reported loss covers all time.
    func checkCovered(_ track: String) throws {
        var end: UInt64?
        for line in events where line.track == track {
            func near(_ time: UInt64) -> Bool {
                guard let end else { return false }
                return max(end, time) - min(end, time) < 6_000_000
            }
            switch line.kind {
            case "on": end = line.at
            case "audio":
                try check("no hole in \(track) at \(line.at)", near(line.at))
                end = line.end
            case "dropped":
                try check("no hole in \(track) at \(line.at)", near(line.at))
                end = line.to
            case "off":
                try check("\(track) ends at its last sound", end == nil || near(line.at))
                end = nil
            default: break
            }
        }
        try check("\(track) has ended", end == nil)
    }
}

/// The window of a meeting.
private struct Controls {
    let app: App

    var window: AXUIElement? { windows(app.element).first { isNamed("RYM Meeting", $0) } }
    var says: String { window.map { texts(tree($0)).joined(separator: " ") } ?? "" }

    var frame: CGRect? {
        let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        let found = all.first {
            $0[kCGWindowOwnerPID as String] as? pid_t == app.rym.pid
                && $0[kCGWindowLayer as String] as? Int == NSWindow.Level.floating.rawValue
        }
        return found.flatMap { CGRect(dictionaryRepresentation: $0[kCGWindowBounds as String] as! CFDictionary) }
    }

    func click(_ name: String) throws {
        var button: AXUIElement?
        try waitFor("\(name) in the meeting window: \(says)") {
            button = window.flatMap {
                find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(name, $0) }
            }
            return button != nil && frame != nil
        }
        try clickWithMouse(button!, in: frame)
    }

    func expect(_ text: String) throws {
        try waitFor("the meeting window to say \(text), not \(says)") { says.contains(text) }
    }

    /// As a person does, without Settings.
    func choose(_ name: String) throws {
        try app.openMenu()
        try app.press("\(name) in the menu") { app.menu().flatMap { find($0) { title($0) == name } } }
    }
}

/// Records a meeting from the microphone and the sound of this Mac, and checks the samples. RYM.app
/// needs its own permission for both.
func testMeeting(_ wav: URL, _ expected: String) throws {
    if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
        return print("SKIP needs RYM.app's own permissions, which it does not have in a sandbox")
    }
    guard let microphone = devices().first(where: { text($0, kAudioObjectPropertyName) == loopback }) else {
        return print("SKIP needs the audio device \(loopback)")
    }
    let folder = FileManager.default.temporaryDirectory.appending(path: "rym-meeting-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    var isDone = false
    defer {
        if isDone {
            try? FileManager.default.removeItem(at: folder)
        } else {
            print("The recording is in \(folder.path)")
        }
    }
    let input = audio(system, kAudioHardwarePropertyDefaultInputDevice, AudioObjectID(0)) ?? 0
    let output = audio(system, kAudioHardwarePropertyDefaultOutputDevice, AudioObjectID(0)) ?? 0
    try check("the output is not \(loopback)", output != microphone)
    defer {
        try? setDefault(kAudioHardwarePropertyDefaultInputDevice, input)
        try? setDefault(kAudioHardwarePropertyDefaultOutputDevice, output)
    }
    try setDefault(kAudioHardwarePropertyDefaultInputDevice, microphone)
    let indicators = try Indicators(in: folder)
    defer { indicators.stop() }

    let rym = try RYM(.app, hears: nil)
    rym.meeting = folder.appending(path: "one")
    defer { rym.stop() }
    let page = Page("meeting page")
    defer { page.window.close() }
    try rym.start()
    let controls = Controls(app: App(rym))
    try page.focus()
    let copied = NSPasteboard.general.changeCount
    try check("RYM records nothing before a meeting", indicators.shown.isEmpty && !hasMicrophone(rym.pid))

    /// Speaks into the microphone while the shortcut is down, and waits for the text.
    func dictate() throws {
        try hold(in: page) {
            let voice = try AVAudioPlayer(contentsOf: wav)
            voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
            pump(0.3)
            voice.play()
            pump(voice.duration + 0.3)
        }
        try waitFor("the text of the dictation", timeout: 30) { !page.text.string.isEmpty }
        let words = Set(expected.lowercased().split { !$0.isLetter })
        let heard = Set(page.text.string.lowercased().split { !$0.isLetter })
        try check(
            "the dictation has its words: \(page.text.string)",
            words.intersection(heard).count * 2 > words.count)
    }

    try controls.choose("Start Meeting")
    try controls.expect("Recording a meeting")
    try controls.expect("RYM does not save or transcribe meetings yet.")
    try controls.expect(loopback)
    try controls.expect("What you hear on this Mac")
    try indicators.expect(["mic", "aud"], "during a meeting")
    try page.focus()
    try picture("meeting", rym, .floating)

    // The same sound into both tracks at once, then one that only the Mac plays.
    pump(0.5)
    let together = now()
    let both = try Tone(500, on: microphone, in: folder)
    pump(1.5)
    both.stop()
    let apart = now()
    let others = try Tone(1200, on: nil, in: folder)
    pump(1.5)
    others.stop()
    let after = now()
    // Quiet on both sides of the pause, so that anything of it would stand out.
    pump(1)

    let pausing = now()
    try controls.click("Pause")
    try controls.expect("Meeting paused")
    try indicators.expect([], "while paused")
    try check("both inputs are released while paused", !hasMicrophone(rym.pid) && !isInputInUse())
    let paused = now()
    for device in [microphone, nil] {
        let secret = try Tone(2000, on: device, in: folder)
        pump(1)
        secret.stop()
    }
    pump(0.3)
    let resumed = now()
    try controls.click("Resume")
    try controls.expect("Recording a meeting")
    try indicators.expect(["mic", "aud"], "after Resume")
    pump(0.5)
    let resounding = now()

    // Across both changes, so that sound outside of the reported times would show.
    let aside = try Tone(2600, on: microphone, in: folder)
    pump(0.8)
    let muting = now()
    try controls.click("Mute Me")
    let clicked = now()
    try controls.expect("Muted")
    try indicators.expect(["aud"], "while muted")
    let muted = now()
    pump(1.2)
    let unmuted = now()
    try controls.click("Unmute Me")
    try indicators.expect(["mic", "aud"], "after Unmute")
    pump(0.8)
    let aloud = now()
    aside.stop()
    try check("the window never takes the keyboard", page.hasKeyboard && page.text.string.isEmpty)

    // A headset, made in software from the same input. macOS removes it as if someone unplugged it.
    let headset = "RYM test headset"
    var second = AudioObjectID(0)
    let description: [String: Any] = [
        kAudioAggregateDeviceNameKey: headset, kAudioAggregateDeviceUIDKey: UUID().uuidString,
        kAudioAggregateDeviceSubDeviceListKey: [
            [kAudioSubDeviceUIDKey: text(microphone, kAudioDevicePropertyDeviceUID)]
        ],
    ]
    try check(
        "a second input appears",
        AudioHardwareCreateAggregateDevice(description as CFDictionary, &second) == noErr)
    var isPluggedIn = true
    defer { if isPluggedIn { AudioHardwareDestroyAggregateDevice(second) } }
    pump(0.5)
    try setDefault(kAudioHardwarePropertyDefaultInputDevice, second)
    try controls.expect(headset)
    let changed = now()
    let speech = try Tone(500, on: microphone, in: folder)
    pump(1.5)
    AudioHardwareDestroyAggregateDevice(second)
    isPluggedIn = false
    try waitFor("the first input to come back: \(controls.says)") {
        controls.says.contains(loopback) && !controls.says.contains(headset)
    }
    let unplugged = now()
    pump(1.5)
    speech.stop()

    // The output changes too, while one app stays on the old one and another starts on the new one.
    let playing = now()
    let music = try Tone(1200, on: output, in: folder)
    pump(1)
    try setDefault(kAudioHardwarePropertyDefaultOutputDevice, microphone)
    let moved = now()
    let call = try Tone(700, on: nil, in: folder)
    pump(1.5)
    call.stop()
    let alone = now()
    // Long enough for RYM to notice it if the tap has lost the first app.
    pump(3)
    music.stop()
    let played = now()

    // As a headset does once its microphone is in use.
    let rate = audio(microphone, kAudioDevicePropertyNominalSampleRate, 0.0) ?? 0
    let changing = now()
    let voice = try Tone(700, on: nil, in: folder)
    pump(1)
    try setRate(microphone, 16_000)
    defer { try? setRate(microphone, rate) }
    pump(1.5)
    let slower = now()
    pump(1.5)
    voice.stop()
    try setRate(microphone, rate)
    pump(1)
    // An app that stalls while it plays. A tap can lose its sound then, but the user does not.
    let song = folder.appending(path: "song.wav")
    try write((0..<(16_000 * 34)).map { Int16(6000 * sin(Double($0) * 900 * 2 * .pi / 16_000)) }, to: song)
    let app = Process()
    app.executableURL = URL(filePath: "/usr/bin/afplay")
    app.arguments = [song.path]
    let stalling = now()
    try app.run()
    defer { app.terminate() }
    pump(1.5)
    // It does not happen each time. The recording grows while the meeting goes on.
    var stalls = 0
    func isLost() throws -> Bool {
        try Recorded(rym.meeting!).of("system", "dropped").contains { $0.at > stalling && $0.to! - $0.at > 500_000_000 }
    }
    while try stalls < 6 || (stalls < 20 && !isLost()) {
        kill(app.processIdentifier, SIGSTOP)
        usleep(40_000)
        kill(app.processIdentifier, SIGCONT)
        pump(1.4)
        stalls += 1
    }
    pump(2)
    let stalled = now()
    app.terminate()
    app.waitUntilExit()
    try setDefault(kAudioHardwarePropertyDefaultOutputDevice, output)
    try check("a meeting pastes nothing", page.text.string.isEmpty)
    try check("a meeting leaves the clipboard alone", NSPasteboard.general.changeCount == copied)

    // A dictation wants the microphone too.
    try page.focus()
    let dictated = now()
    try dictate()
    let spoken = now()
    try controls.expect("Recording a meeting")
    let once = page.text.string
    try controls.click("Stop")
    try waitFor("the meeting window to go") { controls.frame == nil }
    try indicators.expect([], "after Stop")
    try check("nothing else is pasted", page.text.string == once)

    let recorded = try Recorded(rym.meeting!)
    for track in ["microphone", "system"] { try recorded.checkCovered(track) }
    let margin: UInt64 = 400_000_000
    func hears(_ hertz: Double, _ track: String, _ from: UInt64, _ to: UInt64, _ is: Bool = true) throws {
        let (from, to) = (from + margin, to - margin / 4)
        if `is` {
            let level = recorded.median(hertz, track, from, to)
            try check("\(track) has \(Int(hertz)) Hz, which is at \(level)", level > 0.1)
        } else {
            let (level, at) = recorded.trace(hertz, track, from, to)
            try check("\(track) does not have \(Int(hertz)) Hz, which is at \(level) at \(at)", level < 0.01)
        }
    }
    try hears(500, "microphone", together, apart)
    try hears(500, "system", together, apart)
    try hears(1200, "microphone", apart, after, false)
    try hears(1200, "system", apart, after)
    print("PASS two sources at once stay on their own tracks")

    guard let one = recorded.onset("microphone", after: together),
        let other = recorded.onset("system", after: together)
    else { throw Failure("no start of the tone") }
    let offset = (Double(one) - Double(other)) / 1e6
    try check("both tracks have the tone at the same time, not \(offset) ms apart", abs(offset) < 60)
    print("PASS the same sound is \(String(format: "%.1f", offset)) ms later on the microphone than on the system track")

    for track in ["microphone", "system"] {
        let inside = recorded.of(track, "audio").filter { $0.end > paused && $0.at < resumed }
        try check("no sound of \(track) is from the pause", inside.isEmpty)
        let near = max(
            recorded.peak(track, after + 500_000_000, pausing), recorded.peak(track, paused, resounding))
        try check("\(track) is silent next to the pause, not at \(near)", near < 0.001)
        let (level, at) = recorded.trace(2000, track, 0, dictated)
        try check("the tone of the pause is not on \(track), at \(level) at \(at)", level < 0.01)
    }
    print("PASS a pause of \((resumed - paused) / 1_000_000) ms left no buffer and no trace of its tone")

    guard let off = recorded.of("microphone", "off").first(where: { $0.why == "Muted" })?.at,
        let on = recorded.of("microphone", "on").first(where: { $0.at > off })?.at
    else { throw Failure("no mute on the microphone") }
    let wait = (Int(off) - Int(clicked)) / 1_000_000
    try check("Mute Me works at once, not \(wait) ms after the click", off > muting && wait < 100)
    try check("the microphone comes back only after Unmute Me", on > unmuted)
    let quiet = recorded.of("microphone", "audio").filter { $0.end > off + 6_000_000 && $0.at < on }
    try check("the muted microphone has no sound, not \(quiet.count) buffers", quiet.isEmpty)
    try hears(2600, "microphone", resounding, off)
    try hears(2600, "microphone", on, aloud)
    for (from, to) in [(resounding, muting), (muted, unmuted), (unmuted, aloud)] {
        try hears(2600, "system", from, to)
    }
    let missing = recorded.of("system", "dropped").filter { $0.at > muting && $0.at < aloud }
        .reduce(0) { $0 + ($1.to! - $1.at) } / 1_000_000
    try check("the system audio goes on during the mute, and does not miss \(missing) ms", missing < 300)
    print("PASS a muted microphone records nothing while the system audio goes on")

    let inputs = recorded.of("microphone", "on").map { $0.input! }
    // Again after the pause, the mute, the headset and both changes of the sample rate.
    let thrice = [loopback, loopback, loopback]
    try check("the inputs were \(inputs)", inputs == thrice + [headset] + thrice)
    try hears(500, "microphone", changed, changed + 1_400_000_000)
    try hears(500, "microphone", unplugged, unplugged + 1_400_000_000)
    let whys = recorded.of("microphone", "off").map { $0.why! }
    print("PASS a headset is followed when it comes and when it goes: \(whys)")
    try hears(1200, "system", playing, moved)
    try hears(1200, "system", played - 1_000_000_000, played)
    try hears(700, "microphone", moved, alone)
    let levels = [1200.0, 700].map { recorded.median($0, "system", moved + margin, alone - margin / 4) }
    if levels[0] < 0.1 {
        // A known limit. RYM notices it as soon as the other app is quiet.
        let found = recorded.of("system", "dropped").contains {
            $0.at > alone - margin && $0.at < played && $0.to! - $0.at > 500_000_000
        }
        try check("the system track lost the first app because of its tap, which RYM then replaced", found)
        print("  the tap lost the first app while the second one played")
    } else if levels[1] < 0.1 {
        print("  the tap lost the second app while the first one played")
    }
    for track in ["microphone", "system"] {
        try hears(700, track, slower, slower + 1_500_000_000)
        // At three times the speed, if the new rate were read as the old one.
        try hears(2100, track, changing, stalling, false)
    }
    let gaps = recorded.events.filter { $0.track == "system" && $0.at > playing && $0.at < stalling }
    print("  the system track had \(gaps.filter { $0.kind == "dropped" }.count) gaps then")
    try check("the system track went on", recorded.of("system", "on").count == 2)
    print("PASS a change of the output does not end the system track")
    for track in ["microphone", "system"] {
        let during = recorded.events.filter {
            $0.track == track && $0.at > dictated && $0.at < spoken && ["on", "off"].contains($0.kind)
        }
        try check("the dictation does not interrupt \(track)", during.isEmpty)
    }
    print("PASS a dictation during the meeting gets its text, and the meeting hears it too")
    try hears(900, "microphone", stalling, stalled)
    let step: UInt64 = 100_000_000
    let missed = stride(from: stalling + margin, to: stalled - step, by: Int(step)).filter {
        recorded.median(900, "microphone", $0, $0 + step) > 0.1
            && recorded.median(900, "system", $0, $0 + step) < 0.05
    }
    try hears(900, "system", stalled - 1_500_000_000, stalled)
    let longest = missed.reduce((run: 0, longest: 0, last: UInt64(0))) {
        let run = $1 == $0.last + step ? $0.run + 1 : 1
        return (run, max($0.longest, run), $1)
    }.longest
    try check("a lost sound comes back in 1.6 s, not after \(longest * 100) ms", longest <= 16)
    // A reader must be able to tell it from a silence.
    let recordedThen = missed.map { recorded.sound("system", $0, $0 + step).samples }
    let silent = recordedThen.reduce(0) { $0 + $1.filter { abs($0) < 0.001 }.count } / 16
    try check("a loss is reported and not \(silent) ms of silence", silent <= 200)
    print("  the longest loss was \(longest * 100) ms, with \(silent) ms as silence")
    let losses = recorded.of("system", "dropped").filter { $0.at > stalling && $0.at < stalled }
    if losses.contains(where: { $0.to! - $0.at > 500_000_000 }) {
        print("PASS the sound of an app that stalls comes back, and the loss is reported")
    } else {
        print("SKIP \(stalls) stalls of an app made the tap lose nothing")
    }
    let dropped = recorded.events.filter { $0.kind == "dropped" }
    let lost = dropped.reduce(0) { $0 + ($1.to! - $1.at) } / 1_000_000
    print("  \(dropped.count) dropped parts, \(lost) ms in all")

    // Every other end.
    for end in ["Quit", "kill -9"] {
        let again = try RYM(.app, hears: nil)
        again.meeting = folder.appending(path: end)
        defer { again.stop() }
        try again.start()
        try Controls(app: App(again)).choose("Start Meeting")
        try indicators.expect(["mic", "aud"], "before \(end)")
        let asked = Date()
        if end == "Quit" { try again.quit() } else { kill(again.pid, SIGKILL) }
        try indicators.expect([], "after \(end)")
        let time = Int(Date().timeIntervalSince(asked) * 1000)
        try check("\(end) releases the microphone", !hasMicrophone(again.pid) && !isInputInUse())
        print("PASS \(end) releases both sources, and macOS shows none after \(time) ms")
    }
    isDone = true
}
