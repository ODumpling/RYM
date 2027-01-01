import AVFoundation
import AppKit
import ApplicationServices

private let speakerModel = "Nemotron 3 Diarization"

/// What two people say in turn, and a word that only the first or the second one says.
private let conversation = [
    ("Daniel", "The new version goes out on Thursday, unless the tests find more problems until then."),
    ("Samantha", "That is fine for me. I need one more day to finish my part of the documentation."),
    ("Daniel", "Good. Then please send me the final version of it on Wednesday afternoon."),
    ("Samantha", "I will. The documentation is nearly complete, only the pictures are missing."),
]

/// Downloads the speaker model, finds the speakers of a meeting, corrects them, and has it fail, wait
/// for a dictation and die. Both people are in the sound of this Mac.
func testSpeakers(_ wav: URL) throws {
    let files = FileManager.default
    let published = ProcessInfo.processInfo.environment["RYM_SPEAKER_MODEL"].map { URL(filePath: $0) }
        ?? files.homeDirectoryForCurrentUser
            .appending(path: ".cache/rym-test-models/Nemotron-3-Diarization.q8_0.gguf")
    guard files.fileExists(atPath: published.path) else {
        return print("SKIP needs the speaker model at \(published.path)")
    }
    try withMicrophone { microphone in
        let publisher = Publisher()
        defer { publisher.stop() }
        let rym = try RYM(.app, hears: nil)
        rym.publisher = try publisher.start()
        rym.meeting = rym.folder.deletingLastPathComponent().appending(path: "\(rym.folder.lastPathComponent)-events")
        let page = Page("speakers page")
        defer {
            page.window.close()
            rym.stop()
            try? files.removeItem(at: rym.meeting!)
        }
        let folder = rym.folder.appending(path: "models")
        let installed = folder.resolvingSymlinksInPath()
            .appending(path: "ggml-large-v3-turbo-q5_0.bin").resolvingSymlinksInPath()
        try files.removeItem(at: folder)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        try files.copyItem(at: installed, to: folder.appending(path: "ggml-large-v3-turbo-q5_0.bin"))
        let downloaded = folder.appending(path: "downloads/Nemotron-3-Diarization.q8_0.gguf")

        let voices = try conversation.enumerated().map { index, line in
            let file = rym.folder.appending(path: "voice\(index).wav")
            try run("/usr/bin/say", ["-v", line.0, "--data-format=LEI16@22050", "-o", file.path, line.1])
            return try AVAudioPlayer(contentsOf: file)
        }
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)

        /// Records everything that both say, and returns the meeting.
        func record() throws -> URL {
            let before = Set(saved.meetings)
            try controls.choose("Start Meeting")
            try controls.expect("Recording a meeting")
            for voice in voices {
                voice.play()
                pump(voice.duration + 0.8)
            }
            try controls.click("Stop")
            return try saved.meetings.first { !before.contains($0) }.map { $0 } ?? { throw Failure("no meeting") }()
        }
        func note(_ meeting: URL, _ name: String) throws -> [String: Any]? {
            let rows = try saved.ask(meeting, "SELECT json FROM notes WHERE name = '\(name)'")
            return try rows.first.map { row in
                try JSONSerialization.jsonObject(with: Data(row[0].utf8)) as? [String: Any] ?? [:]
            }
        }
        func analysis(_ meeting: URL) throws -> NSDictionary? {
            try note(meeting, "speakers")?["analysis"] as? NSDictionary
        }
        func done(_ meeting: URL) throws {
            try waitFor("the meeting to be done", timeout: 90) { try saved.state(meeting) == "done" }
        }
        /// Each segment of the sound of this Mac in the transcript: who is chosen, and all it says.
        func said() -> [(picker: AXUIElement, speaker: String, says: String)] {
            (app.transcript.map(children) ?? []).compactMap { item in
                find(item) { string($0, kAXRoleAttribute) == kAXPopUpButtonRole }.map {
                    ($0, string($0, kAXValueAttribute) ?? "", texts(tree(item)).joined(separator: " "))
                }
            }
        }
        /// The people are folded at first.
        func unfold() throws {
            try waitFor("the names to unfold") {
                let shown = app.meetings.flatMap { find($0) { isNamed("Speakers", $0) } }
                if shown.map({ !children($0).isEmpty }) == true { return true }
                app.meetings.flatMap {
                    find($0) { title($0).hasPrefix("Speakers: ") && string($0, kAXRoleAttribute) != kAXStaticTextRole }
                }.map(press)
                pump(0.3)
                return false
            }
        }
        func speakers(of word: String) -> Set<String> {
            Set(said().filter { $0.says.lowercased().contains(word) && $0.speaker != "Echo" }.map(\.speaker))
        }
        /// Opens a menu and types the first two letters of the choice.
        func choose(_ letters: [Key], in popup: () -> AXUIElement?) throws {
            try app.press("the menu", popup)
            pump(0.5)
            letters.forEach { tap($0) }
            pump(0.2)
            tap(Key(name: "Return", code: 36))
        }
        let (s, o, p) = (Key(name: "S", code: 1), Key(name: "O", code: 31), Key(name: "P", code: 35))
        func popup(_ name: String) -> () -> AXUIElement? { { app.inMeetings(kAXPopUpButtonRole, name) } }

        // MARK: Without a model

        try rym.start()
        let first = try record()
        try done(first)
        try app.openSettings("Meetings")
        try app.expect("and none is ready.")
        try app.expect("107 MB")
        try check("nothing is noted about speakers", try note(first, "speakers") == nil)
        try check("RYM downloads nothing by itself", publisher.requests.isEmpty)
        try picture("speakers-off", rym, .normal)
        try app.openMeetings()
        try app.expectInMeetings("RYM needs a speaker model. Download one in Settings.")
        try check("nothing offers to find them", app.inMeetings(kAXButtonRole, "Find Speakers") == nil)
        print("PASS without a speaker model, the transcript is done, and Settings says what is missing")

        // MARK: Found later

        try app.openSettings("Models")
        publisher.next(.sends(try Data(contentsOf: published, options: .mappedIfSafe)))
        let offer = { app.row(speakerModel).flatMap { find($0) { isNamed("Download", $0) } } }
        try app.press("Download of the speaker model", offer)
        func modelRow() -> String? { app.row(speakerModel).map { texts(tree($0)).joined(separator: " ") } }
        try waitFor("the speaker model to be in use", timeout: 60) { modelRow()?.contains("In use.") == true }
        try check("the download is complete", files.contentsEqual(atPath: downloaded.path, andPath: published.path))
        try picture("speakers-model", rym, .normal)
        try check("the meeting still has no speakers", try note(first, "speakers") == nil)
        // Settings has the keyboard after the change of its page.
        try app.openMeetings()
        try app.clickInMeetings("Find Speakers")
        try waitFor("two speakers, not \(said().map(\.speaker))", timeout: 30) {
            speakers(of: "documentation") != speakers(of: "thursday") && !speakers(of: "thursday").isEmpty
        }
        for line in said() { print("  \(line.speaker): \(line.says)") }
        try check("one speaker for the first voice", speakers(of: "thursday") == ["Speaker 1"])
        try check("the same one later", speakers(of: "wednesday") == ["Speaker 1"])
        try check("the other one for the second voice", speakers(of: "documentation") == ["Speaker 2"])
        print("PASS once the model is downloaded, the speakers of an old meeting are found")

        // MARK: Corrected

        let found = try analysis(first)
        try unfold()
        try app.fillInMeetings("Name of Speaker 1", "Anna")
        try waitFor("Anna in the transcript") { speakers(of: "thursday") == ["Anna"] }
        func segment(_ word: String) -> () -> AXUIElement? {
            { said().first { $0.says.lowercased().contains(word) && $0.speaker != "Echo" }?.picker }
        }
        try choose([s, o], in: segment("pictures"))
        try waitFor("a third person") { speakers(of: "pictures") == ["Speaker 3"] }
        try picture("speakers-corrected", rym, .normal)
        try choose([s, p], in: popup("Speaker 2 is the same person as"))
        try waitFor("one person for both") { speakers(of: "documentation") == ["Speaker 3"] }
        try app.expectInMeetings("Also Speaker 2")
        let edits = try note(first, "speaker-edits").map { $0 as NSDictionary }
        try check("the analysis is as it was", try analysis(first) == found)

        try app.clickInMeetings("Find Speakers Again")
        try waitFor("the new analysis", timeout: 30) { app.inMeetings(kAXButtonRole, "Find Speakers Again") != nil }
        pump(1)
        try check("the names stay", speakers(of: "wednesday") == ["Anna"])
        try check("the merge stays", speakers(of: "documentation") == ["Speaker 3"])
        try check("the file has the same corrections", try note(first, "speaker-edits").map { $0 as NSDictionary } == edits)
        try rym.quit()
        try rym.start()
        try app.openMeetings()
        try waitFor("the corrections after a restart") {
            speakers(of: "thursday") == ["Anna"] && speakers(of: "documentation") == ["Speaker 3"]
        }
        try unfold()
        try app.clickInMeetings("Separate Speaker 2")
        try waitFor("two people again") { speakers(of: "documentation").contains("Speaker 2") }
        print("PASS a name, a merge and a corrected segment survive a new analysis and a restart")

        // MARK: Behind a dictation, and killed

        try page.focus()
        try hold(in: page) {
            pump(0.5)
            try app.press("Find Speakers Again") { app.inMeetings(kAXButtonRole, "Find Speakers Again") }
            try app.expectInMeetings("Finding the speakers: 0:00")
            pump(3)
            try check("it waits for the dictation", app.meetingsSay.contains("Finding the speakers: 0:00"))
        }
        try waitFor("it to go on", timeout: 30) { app.inMeetings(kAXButtonRole, "Find Speakers Again") != nil }
        print("PASS a dictation comes first")

        // MARK: Failed

        try app.openSettings("Meetings")
        try app.press("Keep the audio") { app.inSettings(kAXCheckBoxRole, "Keep the audio after transcription") }
        try files.removeItem(at: downloaded)
        try Data("GGUF".utf8).write(to: downloaded)
        let second = try record()
        try done(second)
        try app.openMeetings()
        try app.press("the newest meeting") { app.meetingList.first }
        try app.expectInMeetings("RYM could not find the speakers. RYM cannot use")
        try app.expectInMeetings("The audio is still there, so that you can try again.")
        // RYM looks at the file when its window comes to the front, so this can be a moment later.
        try app.expectInMeetings("The speaker model does not work.")
        try check("nothing offers another try", app.inMeetings(kAXButtonRole, "Find Speakers") == nil)
        try check("the transcript is there", try !saved.segments(second).isEmpty)
        try check("the audio is there", !saved.audio(second).isEmpty)
        try picture("speakers-failed", rym, .normal)
        try app.openSettings("Models")
        publisher.next(.sends(try Data(contentsOf: published, options: .mappedIfSafe)))
        try app.press("Download of the speaker model", offer)
        try waitFor("the good model to be loaded", timeout: 60) { modelRow()?.contains("In use. Loaded.") == true }
        try app.openMeetings()
        try app.clickInMeetings("Find Speakers")
        try waitFor("the audio to go", timeout: 30) { saved.audio(second).isEmpty }
        try check("the speakers are found", try analysis(second) != nil)
        try check("the reason is gone", try note(second, "speakers")?["problem"] is NSNull)
        print("PASS after a failure, the transcript and the audio stay, and another try works")

        // The same without a failure, with `kill -9` before the end.
        let third = try record()
        try page.focus()
        try hold(in: page) {
            // The transcript waits too, so this can be before or after its end.
            pump(2)
            kill(rym.pid, SIGKILL)
        }
        try waitFor("RYM to be gone") { kill(rym.pid, 0) != 0 }
        try rym.start()
        try app.clickInMeetings("Finish Transcript")
        try done(third)
        try check("the speakers are found", try analysis(third) != nil)
        try waitFor("the audio to go") { saved.audio(third).isEmpty }
        print("PASS after kill -9, Finish Transcript also finds the speakers, and then deletes the audio")

        try check("the log has no text and no name", !["thursday", "documentation", "anna"].contains {
            rym.log.lowercased().contains($0)
        })
        try rym.quit()
    }
}
