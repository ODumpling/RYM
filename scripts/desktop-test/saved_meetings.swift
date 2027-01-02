import AVFoundation
import AppKit
import ApplicationServices

/// Runs a tool of macOS and returns what it prints.
@discardableResult
func run(_ tool: String, _ arguments: [String]) throws -> String {
    let (process, output) = (Process(), Pipe())
    process.executableURL = URL(filePath: tool)
    process.arguments = arguments
    process.standardOutput = output
    try process.run()
    let printed = output.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    try check("\(tool) \(arguments) works", process.terminationStatus == 0)
    return String(decoding: printed, as: UTF8.self)
}

/// What RYM has saved.
struct Saved {
    struct Segment: Equatable {
        let id: Int
        let track: String
        let start: Int
        let end: Int
        let text: String
    }

    let rym: RYM
    var folder: URL { rym.folder.appending(path: "meetings") }

    /// The folders of the meetings, the oldest first.
    var meetings: [URL] {
        let all = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        return (all ?? []).sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    func ask(_ meeting: URL, _ select: String) throws -> [[String]] {
        let database = meeting.appending(path: "meeting.sqlite3").path
        // `.timeout` waits while RYM writes.
        let rows = try run("/usr/bin/sqlite3", ["-cmd", ".timeout 5000", "-separator", "\u{1f}", database, select])
        return rows.split(separator: "\n").map { $0.components(separatedBy: "\u{1f}") }
    }

    func state(_ meeting: URL) throws -> String {
        try ask(meeting, "SELECT state FROM meeting")[0][0].trimmingCharacters(in: ["\""])
    }

    func segments(_ meeting: URL) throws -> [Segment] {
        try ask(meeting, "SELECT id, track, start / 1000000, end / 1000000, text FROM segments ORDER BY id").map {
            Segment(id: Int($0[0])!, track: $0[1], start: Int($0[2])!, end: Int($0[3])!, text: $0[4])
        }
    }

    /// The samples of the microphone.
    func audio(_ meeting: URL) -> Data {
        (try? Data(contentsOf: meeting.appending(path: "microphone.pcm"))) ?? Data()
    }

    /// Whether any file of RYM, apart from its log, has this word.
    func filesHave(_ word: String) -> Bool {
        let files = FileManager.default.enumerator(at: rym.folder, includingPropertiesForKeys: nil)
        return files!.compactMap { $0 as? URL }.contains { file in
            guard !file.pathComponents.contains("models"), file.lastPathComponent != "log",
                let data = try? Data(contentsOf: file)
            else { return false }
            return String(decoding: data, as: UTF8.self).lowercased().contains(word)
        }
    }
}

/// Uses `loopback` as the microphone while `body` runs.
func withMicrophone(_ body: (AudioObjectID) throws -> Void) throws {
    if ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1" {
        return print("SKIP needs RYM.app's own permissions, which it does not have in a sandbox")
    }
    guard let microphone = devices().first(where: { text($0, kAudioObjectPropertyName) == loopback }) else {
        return print("SKIP needs the audio device \(loopback)")
    }
    let input = audio(system, kAudioHardwarePropertyDefaultInputDevice, AudioObjectID(0)) ?? 0
    defer { try? setDefault(kAudioHardwarePropertyDefaultInputDevice, input) }
    try setDefault(kAudioHardwarePropertyDefaultInputDevice, microphone)
    try body(microphone)
}

extension App {
    /// The sheet of Settings or Meetings that has this text.
    func question(_ text: String) -> AXUIElement? {
        [window, meetings].compactMap { $0 }.flatMap(children).first {
            string($0, kAXRoleAttribute) == kAXSheetRole && texts(tree($0)).contains { $0.contains(text) }
        }
    }

    /// Presses a button of that sheet.
    func answer(_ button: String, to text: String) throws {
        try press("\(button) under \(text)") {
            question(text).flatMap {
                find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(button, $0) }
            }
        }
    }

    /// WebKit gives a sentence in several parts, with their spaces.
    var settingsSay: String {
        let parts = window.map { texts(tree($0)) } ?? []
        return parts.joined(separator: " ").split(separator: " ").joined(separator: " ")
    }

    func expect(_ text: String, timeout: Double = 10) throws {
        try waitFor("Settings to say \(text), not \(settingsSay)", timeout: timeout) { settingsSay.contains(text) }
    }
}

/// Kills RYM during a meeting and during its transcription, then finishes one meeting and discards
/// another, with a look at the files after each step.
func testSavedMeetings(_ wav: URL, _ expected: String) throws {
    try withMicrophone { microphone in
        let rym = try RYM(.app, hears: nil)
        // Makes RYM use its own permissions.
        let events = rym.folder.deletingLastPathComponent().appending(path: "\(rym.folder.lastPathComponent)-events")
        rym.meeting = events
        defer {
            rym.stop()
            try? FileManager.default.removeItem(at: events)
        }
        try FileManager.default.removeItem(at: rym.folder.appending(path: "settings/archive.json"))
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)
        let words = expected.lowercased().components(separatedBy: .letters.inverted)
        let word = words.max { $0.count < $1.count }!

        func speak(_ times: Int) throws {
            for _ in 0..<times {
                let voice = try AVAudioPlayer(contentsOf: wav)
                voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
                voice.play()
                pump(voice.duration + 1.2)
            }
        }
        func killed() throws {
            kill(rym.pid, SIGKILL)
            try waitFor("RYM to be gone") { !hasMicrophone(rym.pid) && kill(rym.pid, 0) != 0 }
            try waitFor("macOS to show no input as in use") { !isInputInUse() }
        }

        try rym.start()
        try controls.choose("Start Meeting")
        try waitFor("the explanation") { app.question("230 MB") != nil }
        try picture("explanation", rym, .normal)
        try check("nothing records or is saved before the answer", !hasMicrophone(rym.pid) && saved.meetings.isEmpty)
        try app.answer("Cancel", to: "230 MB")
        pump(1)
        try check("nothing records or is saved after Cancel", !hasMicrophone(rym.pid) && saved.meetings.isEmpty)
        print("PASS RYM explains what it saves before the first meeting, and Cancel starts none")

        try controls.choose("Start Meeting")
        try app.answer("Start Meeting", to: "230 MB")
        try controls.expect("RYM saves the audio and the transcript on this Mac.")
        try speak(3)
        try waitFor("two sentences in the transcript", timeout: 60) {
            try saved.meetings.first.map { try saved.segments($0).count >= 2 } ?? false
        }
        let first = saved.meetings[0]
        // In the middle of a sentence.
        let voice = try AVAudioPlayer(contentsOf: wav)
        voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
        voice.play()
        pump(2)
        try killed()
        voice.stop()
        let (before, heard) = (try saved.segments(first), saved.audio(first))
        print("  kill -9 after \(heard.count / 32_000) s of audio and \(before.count) segments")

        // The meetings open by themselves, because there is something to decide.
        try rym.start()
        try app.expectInMeetings("RYM closed during the recording.")
        try app.expectInMeetings("The transcript is not finished")
        try picture("interrupted", rym, .normal)
        try check("the audio is as it was", saved.audio(first) == heard)
        try app.clickInMeetings("Finish Transcript")
        try app.expectInMeetings("RYM closed during the recording. Transcribed", timeout: 120)
        let after = try saved.segments(first)
        try check("the segments from before are the same: \(before), \(after)", Array(after.prefix(before.count)) == before)
        try check("no audio was added", saved.audio(first) == heard)
        for track in ["microphone", "system"] {
            let own = after.filter { $0.track == track }
            let apart = zip(own, own.dropFirst()).allSatisfy { $0.end <= $1.start }
            try check("no two segments of \(track) are from the same time: \(own)", apart)
        }
        let spoken = after.filter { $0.track == "microphone" }.map(\.text).joined(separator: " ")
        let times = spoken.lowercased().components(separatedBy: word).count - 1
        try check("\(word) was said 3 times, or 4 with the last one, not \(times)", (3...4).contains(times))
        try picture("transcribed", rym, .normal)
        print("PASS kill -9 during a meeting: the transcript is finished, and nothing is lost or twice")

        // Once more, and then also while RYM transcribes what was left.
        try controls.choose("Start Meeting")
        try controls.expect("Recording a meeting")
        try speak(2)
        try killed()
        try rym.start()
        try app.expectInMeetings("The transcript is not finished")
        try app.clickInMeetings("Finish Transcript")
        pump(0.3)
        try killed()
        let second = saved.meetings[1]
        let state = try saved.state(second)
        try rym.start()
        print("  the second kill -9 left a meeting that is \(state)")
        if state == "processing" {
            try app.expectInMeetings("The transcript is not finished")
            try app.clickInMeetings("Discard…")
        } else {
            try app.openMeetings()
            try app.clickInMeetings("Delete…")
        }
        try app.answer("Delete Meeting", to: "Delete the meeting?")
        try waitFor("the second meeting to be gone") { saved.meetings == [first] }
        try check("the first one is still there", try saved.segments(first) == after)
        print("PASS kill -9 during the transcription, then the meeting is discarded")

        // Without the audio.
        try app.openSettings("Meetings")
        try app.press("Keep the audio") { app.inSettings(kAXCheckBoxRole, "Keep the audio after transcription") }
        try app.expect("deletes the audio once all of it is transcribed.")
        try controls.choose("Start Meeting")
        try controls.expect("deletes the audio once all of it is transcribed.")
        try speak(1)
        try controls.click("Stop")
        try waitFor("the third meeting to be done", timeout: 60) { try saved.state(saved.meetings[1]) == "done" }
        let third = saved.meetings[1]
        try waitFor("its audio to be gone") {
            try FileManager.default.contentsOfDirectory(atPath: third.path) == ["meeting.sqlite3"]
        }
        let left = try saved.segments(third).map(\.text).joined(separator: " ")
        try check("its text stays: \(left)", left.lowercased().contains(word))
        print("PASS without Keep the audio, only the transcript stays")

        try check("the files have \(word)", saved.filesHave(word))
        try app.openMeetings()
        for _ in 0..<2 {
            let left = saved.meetings.count - 1
            try app.press("a meeting") { app.meetingList.first }
            try app.clickInMeetings("Delete…")
            try app.answer("Delete Meeting", to: "Delete the meeting?")
            try waitFor("\(left) meetings") { saved.meetings.count == left }
        }
        try check("no file has \(word)", !saved.filesHave(word))
        try rym.quit()
        try rym.start()
        try check("no meeting comes back", saved.meetings.isEmpty && !saved.filesHave(word))
        print("PASS a deleted meeting leaves no audio, no text and no index in the files of RYM")
        try check("the log has no text", !rym.log.lowercased().contains(word))
        try rym.quit()
    }
}

/// Records on a small disk that gets full.
func testFullDisk(_ wav: URL) throws {
    try withMicrophone { microphone in
        let folder = FileManager.default.temporaryDirectory.appending(path: "rym-disk-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let (image, disk) = (folder.appending(path: "disk.dmg"), folder.appending(path: "disk"))
        try run("/usr/bin/hdiutil", ["create", "-size", "900m", "-fs", "APFS", "-volname", "rym", image.path])
        try run("/usr/bin/hdiutil", ["attach", "-nobrowse", "-mountpoint", disk.path, image.path])
        defer {
            _ = try? run("/usr/bin/hdiutil", ["detach", "-force", disk.path])
            try? FileManager.default.removeItem(at: folder)
        }
        var fillers = 0
        /// Leaves this many bytes on the disk.
        func fill(_ rest: Int) throws {
            var info = statfs()
            try check("the disk has a size", statfs(disk.path, &info) == 0)
            let free = Int(info.f_bavail) * Int(info.f_bsize)
            fillers += 1
            let file = disk.appending(path: "filler\(fillers)").path
            try run("/usr/sbin/mkfile", ["\((free - rest) / 1_048_576)m", file])
        }

        let rym = try RYM(.app, hears: nil, in: disk)
        rym.meeting = folder.appending(path: "events")
        defer { rym.stop() }
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)
        try rym.start()
        try fill(320_000_000)
        try controls.choose("Start Meeting")
        try controls.expect("The disk is almost full. It has room for")
        try picture("low-disk", rym, .floating)
        let voice = try AVAudioPlayer(contentsOf: wav)
        voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
        voice.play()
        pump(voice.duration + 1)
        try check("the meeting still records", hasMicrophone(rym.pid))
        print("PASS a disk with little room gives a warning, and the meeting goes on")

        try fill(240_000_000)
        try waitFor("the meeting to stop", timeout: 20) { controls.frame == nil }
        try waitFor("the microphone to be released") { !hasMicrophone(rym.pid) }
        try app.expect("The disk is almost full, so RYM stopped the meeting.")
        try app.openMeetings()
        try app.expectInMeetings("The recording ended early, because the disk was full. Transcribed", timeout: 60)
        try picture("full-disk", rym, .normal)
        let meeting = saved.meetings[0]
        let seconds = Double(saved.audio(meeting).count) / 32_000
        try check("the audio has all of the sentence, not \(seconds) s", seconds > voice.duration)
        try check("it has its text", try !saved.segments(meeting).isEmpty)
        print("PASS without room, the meeting stops, and its \(Int(seconds)) s are saved and transcribed")

        try controls.choose("Start Meeting")
        try app.expect("Make room, then start the meeting again.")
        try check("no other meeting was made", saved.meetings.count == 1 && !hasMicrophone(rym.pid))
        print("PASS no meeting starts on a full disk")

        // SQLite fails in the same way when there is no room at all: it cannot make its journal.
        for file in try FileManager.default.contentsOfDirectory(at: disk, includingPropertiesForKeys: nil)
        where file.lastPathComponent.hasPrefix("filler") { try FileManager.default.removeItem(at: file) }
        try controls.choose("Start Meeting")
        try waitFor("sound of the second meeting") {
            saved.meetings.count == 2 && saved.audio(saved.meetings[1]).count > 64_000
        }
        let second = saved.meetings[1]
        try check("its folder can be locked", chmod(second.path, 0o500) == 0)
        try controls.click("Stop")
        try app.expect("RYM could not save the end of the meeting. What it saved is in Meetings")
        try check("nothing records", !hasMicrophone(rym.pid))
        try app.openMeetings()
        try app.press("the newest meeting") { app.meetingList.first }
        try app.expectInMeetings("The transcript is not finished")
        try check("its folder can be unlocked", chmod(second.path, 0o700) == 0)
        try app.clickInMeetings("Finish Transcript")
        try waitFor("the transcript", timeout: 60) { try saved.state(second) == "done" }
        print("PASS a meeting whose end cannot be saved can be finished later")
        try rym.quit()
    }
}
