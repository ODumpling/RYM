import AVFoundation
import AppKit
import ApplicationServices

/// The lines that the summary of the long meeting is from: what was decided, and who does what.
private let lineCount = 78

/// What a model could write to look like something else.
private let hostile = "The plan <b>holds</b> **for now**."

/// Reads, corrects and exports a summary with every kind of warning.
func testSummary() throws { try testSummary(with: nil) }

/// Has the language model write a summary, while the user cancels, dictates, corrects, quits and deletes.
func testWrittenSummary() throws {
    guard let languageModel else { return print("SKIP written-summary: the model is not on this Mac") }
    try testSummary(with: languageModel)
}

private func testSummary(with model: URL?) throws {
    try withMicrophone { microphone in
        let files = FileManager.default
        let rym = try RYM(.app, hears: nil)
        rym.meeting = rym.folder.deletingLastPathComponent().appending(path: "\(rym.folder.lastPathComponent)-events")
        let page = Page("summary page")
        defer {
            page.window.close()
            rym.stop()
            try? files.removeItem(at: rym.meeting!)
        }
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)
        let settings = rym.folder.appending(path: "settings")

        func item(_ group: String, _ text: String) -> AXUIElement? {
            let list = app.inMeetings(kAXListRole, group)
            return (list.map(children) ?? []).first { said($0).contains(text) }
        }
        func said(_ item: AXUIElement) -> String {
            texts(tree(item)).joined(separator: " ").split(separator: " ").joined(separator: " ")
        }
        func items(_ group: String) -> [String] {
            (app.inMeetings(kAXListRole, group).map(children) ?? []).map(said)
        }
        /// What the file of the meeting has.
        func kept(_ meeting: URL, _ version: String = "current") throws -> [String: Any]? {
            let row = try saved.ask(meeting, "SELECT json FROM notes WHERE name = 'summary'").first
            let all = try row.map { try JSONSerialization.jsonObject(with: Data($0[0].utf8)) as? [String: Any] }
            return all??[version] as? [String: Any]
        }
        func write(_ meeting: URL, _ sql: String) throws {
            let script = rym.folder.appending(path: "script")
            try sql.write(to: script, atomically: true, encoding: .utf8)
            defer { try? files.removeItem(at: script) }
            let database = meeting.appending(path: "meeting.sqlite3").path
            try run("/usr/bin/sqlite3", ["-cmd", ".timeout 5000", database, ".read \(script.path)"])
        }
        func note(_ name: String, _ value: Any) throws -> String {
            let json = try JSONSerialization.data(withJSONObject: value, options: .fragmentsAllowed)
            let text = String(decoding: json, as: UTF8.self).replacingOccurrences(of: "'", with: "''")
            return "INSERT OR REPLACE INTO notes(name, json) VALUES ('\(name)', '\(text)');\n"
        }
        func seconds(_ time: Int) -> [String: Int] { ["secs": time, "nanos": 0] }

        // MARK: Two meetings

        try rym.start()
        try controls.choose("Start Meeting")
        try controls.expect("Recording a meeting")
        pump(2)
        try controls.click("Stop")
        let template = saved.meetings[0]
        try waitFor("the meeting to be done", timeout: 60) { try saved.state(template) == "done" }
        try rym.quit()

        /// A copy of it with these lines, 5 s each. Each person is always on the same track.
        func add(_ id: Int, _ name: String, _ lines: [(speaker: Int, text: String)], _ sql: String) throws -> URL {
            let folder = saved.folder.appending(path: "\(id)")
            try files.copyItem(at: template, to: folder)
            for name in try files.contentsOfDirectory(atPath: folder.path) where name.hasSuffix(".pcm") {
                try files.removeItem(at: folder.appending(path: name))
            }
            let length = lines.count * 5
            let segments = lines.enumerated().map { index, line in
                let text = line.text.replacingOccurrences(of: "'", with: "''")
                return """
                    INSERT INTO segments(id, track, start, end, text, unclear) VALUES (\(index + 1), \
                    '\(line.speaker % 2 == 1 ? "microphone" : "system")', \(index * 5)000000000, \
                    \(index * 5 + 4)000000000, '\(text)', 0);
                    """
            }
            let turns = lines.enumerated().map { index, line in
                ["start": seconds(index * 5), "end": seconds(index * 5 + 5), "speaker": line.speaker, "certainty": 0.9]
                    as [String: Any]
            }
            let people = Set(lines.map(\.speaker)).sorted().map { ["id": $0, "place": $0 % 2 == 1 ? "here" : "there"] }
            let speakers: [String: Any] = [
                "analysis": ["speakers": people, "turns": turns], "problem": NSNull(),
                "missed": ["speakers": [], "turns": []] as [String: Any],
            ]
            try write(
                folder,
                """
                BEGIN;
                DELETE FROM segments; DELETE FROM marks; DELETE FROM missing; DELETE FROM notes;
                INSERT INTO words(words) VALUES ('rebuild');
                UPDATE meeting SET length = \(length)000000000, audio = 0;
                UPDATE tracks SET settled = \(length)000000000;
                \(segments.joined(separator: "\n"))
                \(try note("speakers", speakers))\(try note("title", name))\(sql)
                COMMIT;
                """)
            return folder
        }
        let board = try String(contentsOfFile: "tests/fixtures/meetings/club.txt", encoding: .utf8)
            .components(separatedBy: "---\n")[1].split(separator: "\n").prefix(lineCount).map { line in
                let parts = line.split(separator: ":", maxSplits: 1)
                let text = parts[1].split(separator: "{")[0].trimmingCharacters(in: .whitespaces)
                return (Int(parts[0].suffix(1))!, text)
            }
        let start = 1_798_000_000_000
        let missing = """
            INSERT INTO missing(track, start, end, first, samples, why) VALUES
                ('system', 62000000000, 71000000000, 992000, 144000, 'a test');
            """
        let long = try add(start, "Board", board, missing)

        func claim(_ text: String, _ sources: [Int], _ support: String, _ unsupported: [String] = []) -> [String: Any] {
            ["text": text, "sources": sources, "support": support, "unsupported": unsupported]
        }
        let warned: [[String: Any]] = [
            ["id": 1, "kind": "overview", "claim": claim(hostile, [1, 3], "Related")],
            ["id": 2, "kind": "overview", "claim": claim("The budget is approved.", [], "Missing")],
            ["id": 3, "kind": "decision", "claim": claim("The release is on Thursday.", [2], "Related", ["Thursday"])],
            [
                "id": 4, "kind": "task", "claim": claim("Send the notes.", [3], "Related"),
                "owner": ["text": "Anna", "supported": false], "due": ["text": "Monday", "supported": false],
            ],
            ["id": 5, "kind": "task", "claim": claim("Ask the bank.", [3], "Unclear")],
        ]
        let version: [String: Any] = [
            "id": 7, "input": "another one", "items": warned,
            "missing": [["start": seconds(6), "end": seconds(9)]],
        ]
        let short = try add(
            start - 3_600_000, "Short",
            [(1, "The plan holds, I think."), (2, "The release can go out soon."), (1, "Somebody sends the notes.")],
            try note("summary", ["current": version, "next": NSNull()]))

        // MARK: Every warning

        func prepared() throws {
            try rym.start()
            try app.openMeetings()
            try app.openMeeting("Short")
            try app.expectInMeetings("The transcript or its speakers have changed since this summary was written.")
            try app.expectInMeetings("The transcript is incomplete, so this can miss something. Not in it: 0:06 to 0:09.")
            try app.expectInMeetings("So check also what has no warning.")
            try app.expectInMeetings("To write a summary, RYM needs a language model.")
            try check("nothing offers to write one", app.inMeetings(kAXButtonRole, "Write New Summary") == nil)
            try check("the text is no HTML: \(items("Overview"))", item("Overview", hostile) != nil)
            for (group, text, warning) in [
                ("Overview", "The budget", "The language model named no line of the transcript for this."),
                ("Decisions", "The release", "Not in the linked lines: “Thursday”."),
                ("Tasks", "Send the notes.", "The linked lines do not show that “Anna” has to do it."),
                ("Tasks", "Send the notes.", "The linked lines do not say “Monday”."),
                ("Tasks", "Ask the bank.", "Nobody was clearly heard there, so this can be wrong."),
                ("Tasks", "Ask the bank.", "Owner: not specified. Due: not specified."),
            ] {
                try check("\(text) says \(warning), not \(items(group))", item(group, text).map(said)?.contains(warning) == true)
            }
            try picture("summary-warnings", rym, .normal)

            func pressIn(_ item: @autoclosure @escaping () -> AXUIElement?, _ name: String) throws {
                try app.press(name) {
                    item().flatMap { find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(name, $0) } }
                }
            }
            try pressIn(item("Overview", hostile), "Go to 0:10 in the transcript")
            try waitFor("the line to have the keyboard, not \(app.focused)") { app.focused == "0:10" }
            try picture("summary-source", rym, .normal)
            try app.clickInMeetings("Back to Summary")
            try waitFor("the link to have it again, not \(app.focused)") { app.focused == "Go to 0:10 in the transcript" }
            print("PASS a summary shows what is unsupported, unclear, incomplete and out of date, and links to what was said")

            // MARK: Corrected

            try app.clickInMeetings("Edit: Send the notes.")
            try waitFor("the text to have the keyboard, not \(app.focused)") { app.focused == "Task" }
            try picture("summary-edit", rym, .normal)
            try app.fillInMeetings("Owner", "Ben")
            try waitFor("the new owner, not \(items("Tasks"))") {
                item("Tasks", "Send the notes.").map(said)?.contains("Owner: Ben. Due: Monday.") == true
            }
            try check("RYM no longer warns about the owner", !items("Tasks").joined().contains("has to do it"))
            try check("but still about the date", items("Tasks").joined().contains("do not say “Monday”"))
            try check("it says who wrote it", items("Tasks").joined().contains("You changed this."))
            try waitFor("the button to have the keyboard, not \(app.focused)") { app.focused == "Edit: Send the notes." }
            try app.clickInMeetings("Edit: Ask the bank.")
            try waitFor("the text to have the keyboard") { app.focused == "Task" }
            app.paste("Something else")
            tap(escape)
            try waitFor("Escape to leave it as it was") { item("Tasks", "Ask the bank.") != nil }
            try app.clickInMeetings("Add Decision")
            try waitFor("the new one to have the keyboard, not \(app.focused)") { app.focused == "Decision" }
            app.paste("We buy the walrus.")
            try app.clickInMeetings("Save")
            try waitFor("the new decision") { item("Decisions", "walrus").map(said)?.contains("You added this.") == true }
            try app.clickInMeetings("Remove: The release is on Thursday.")
            try waitFor("it to go") { items("Decisions").count == 1 }
            try waitFor("Undo to have the keyboard, not \(app.focused)") { app.focused == "Undo" }
            try app.clickInMeetings("Undo")
            try waitFor("it to be back") { items("Decisions").count == 2 }
            try app.clickInMeetings("Remove: The budget is approved.")
            try waitFor("it to go") { items("Overview").count == 1 }

            let markdown = try app.exportInMeetings("Export Summary…", "summary.md")
            print(markdown.split(separator: "\n").map { "  \($0)" }.joined(separator: "\n"))
            for part in [
                "# Short\n", "## Decisions\n", #"The plan \<b\>holds\</b\> \*\*for now\*\*."#, "We buy the walrus.",
                "- [ ] Send the notes. **Owner:** Ben. **Due:** Monday. [0:10]",
                "- [ ] Ask the bank. **Owner:** not specified. **Due:** not specified.",
                "Not in the linked lines: “Thursday”.", "The transcript is incomplete", "have changed since this summary",
                "So check also what has no warning.",
            ] {
                let plain = markdown.replacingOccurrences(of: "\\[", with: "[").replacingOccurrences(of: "\\]", with: "]")
                try check("the export has \(part)", markdown.contains(part) || plain.contains(part))
            }
            try check("but not what was removed", !markdown.contains("budget"))
            try rym.quit()
            try rym.start()
            try app.openMeetings()
            try app.openMeeting("Short")
            try waitFor("the changes after a restart") {
                item("Decisions", "walrus") != nil && items("Overview").count == 1 && items("Tasks").joined().contains("Ben")
            }
            print("PASS the user changes, adds and removes, and the export and a restart have it")
            try rym.quit()
        }

        // MARK: A real one

        func real(_ model: URL) throws {
            let wav = rym.folder.appending(path: "voice.wav")
            try run("/usr/bin/say", ["-o", wav.path, "--data-format=LEI16@16000", "Make this shorter."])
            try JSONEncoder().encode(["path": model.path]).write(to: settings.appending(path: "language-model.json"))
            let mode: [String: Any] = [
                "id": "1", "name": "Edit", "prompt": "Fix punctuation and capitals.", "examples": [],
                "context": ["selected_text": "local", "clipboard": "off"], "model": "local",
            ]
            try JSONSerialization.data(withJSONObject: ["custom": [mode]]).write(to: settings.appending(path: "modes.json"))
            try rym.start()

            /// Says it into the page, and returns the time from the release of the key to the text.
            func dictate(selecting paragraph: String = "") throws -> Double {
                try page.focus()
                page.text.string = paragraph
                page.text.selectAll(nil)
                let released = try hold(in: page) {
                    let voice = try AVAudioPlayer(contentsOf: wav)
                    voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
                    pump(0.3)
                    voice.play()
                    pump(voice.duration + 0.3)
                }
                try waitFor("the text of the dictation", timeout: 90) {
                    !page.text.string.isEmpty && page.text.string != paragraph
                }
                return Date().timeIntervalSince(released)
            }
            func share() -> Int? {
                let say = app.meetingsSay
                if say.contains("RYM writes the overview.") { return 100 }
                return say.range(of: "reads the transcript: [0-9]+%", options: .regularExpression)
                    .flatMap { Int(say[$0].filter(\.isNumber)) }
            }
            func waitForTheEnd() throws -> Double {
                let before = Date()
                try waitFor("the summary, at \(share() ?? -1)%: \(app.meetingsSay.prefix(300))", timeout: 1500) {
                    pump(1)
                    return share() == nil
                }
                return Date().timeIntervalSince(before)
            }

            _ = try dictate()
            let quiet = try dictate()
            try app.openMeetings()
            try app.openMeeting("Board")
            try app.expectInMeetings("This can take some minutes.")
            try picture("summary-none", rym, .normal)
            try app.clickInMeetings("Write Summary")
            try app.expectInMeetings("RYM reads the transcript: 0%")
            let loading = try dictate()
            print(String(format: "  text after %.1f s while the model loads for a summary", loading))
            try check("a dictation comes before the loading", loading < quiet + 3)
            try app.openMeetings()
            try check("the summary goes on after it", share() != nil)
            try check("it is in the list: \(app.listed("Board").map(title) ?? "")", app.listed("Writing a summary") != nil)
            try picture("summary-progress", rym, .normal)
            try waitFor("the first part", timeout: 600) { (share() ?? 0) > 0 }
            let first = share()!
            pump(3)
            let cancelled = Date()
            try app.clickInMeetings("Cancel")
            try waitFor("it to stop") { app.inMeetings(kAXButtonRole, "Write Summary") != nil }
            print(String(format: "  stopped %.1f s after Cancel, at %d%%", Date().timeIntervalSince(cancelled), first))
            try check("nothing is kept", try kept(long) == nil)
            try app.clickInMeetings("Write Summary")
            try waitFor("it to go on from \(first)%, not \(share() ?? -1)%") { (share() ?? 0) >= first }
            print("PASS a summary shows its progress, can be cancelled, and goes on where it was")

            // MARK: Behind a dictation

            pump(5)
            try check("it still writes", share() != nil)
            let busy = try dictate()
            try check("the text is what was said: \(page.text.string)", page.text.string.lowercased().contains("shorter"))
            try check("the summary waits or goes on", share() != nil)
            print(String(format: "  text after %.1f s without a summary, %.1f s during one", quiet, busy))
            try check("a dictation comes first", busy < quiet + 3)
            pump(8)
            try check("it still writes", share() != nil)
            try app.setDefault("Edit")
            let paragraph = """
                Hi everyone, I just wanted to reach out and let you all know that, after quite a lot of \
                discussion with the team, the planning meeting is going to be moved from Tuesday to Thursday.
                """
            let edited = try dictate(selecting: paragraph)
            print(String(format: "  %.1f s with the same language model: ", edited) + page.text.string)
            try check("the model answers the dictation", page.text.string.contains("Thursday"))
            try check("with only one process", try languageModelHelpers(of: rym).count <= 1)
            try app.openMeetings()
            print(String(format: "  the rest of the summary took %.0f s", try waitForTheEnd()))
            try waitFor("the summary, not \(app.meetingsSay)") { try kept(long) != nil && !items("Overview").isEmpty }
            print("PASS dictations come first, and the summary is written after them")

            for group in ["Overview", "Decisions", "Tasks"] { for text in items(group) { print("  \(group): \(text)") } }
            let ids = Set(try saved.segments(long).map(\.id))
            let claims = (try kept(long)?["items"] as? [[String: Any]] ?? []).compactMap { $0["claim"] as? [String: Any] }
            let sources = claims.flatMap { $0["sources"] as? [Int] ?? [] }
            try check("every source is a segment: \(sources)", !sources.isEmpty && sources.allSatisfy(ids.contains))
            try check("the boat is a decision: \(items("Decisions"))", items("Decisions").joined().lowercased().contains("kingsbridge"))
            try check("there are tasks", !items("Tasks").isEmpty)
            try app.expectInMeetings("The transcript is incomplete, so this can miss something. Not in it: 1:02 to 1:11.")
            try check("it is up to date", !app.meetingsSay.contains("have changed since"))
            try picture("summary-written", rym, .normal)
            let source = app.inMeetings(kAXListRole, "Decisions").flatMap {
                find($0) { string($0, kAXRoleAttribute) == kAXButtonRole && title($0).hasPrefix("Go to") || isNamed("Said at", $0) }
            }
            try check("a decision has a source", source != nil)
            print("PASS the decisions and tasks of a real summary link to lines that exist")

            // MARK: A newer one

            try app.clickInMeetings("Add Task")
            try waitFor("the new one to have the keyboard") { app.focused == "Task" }
            app.paste("Feed the walrus.")
            try app.clickInMeetings("Save")
            try waitFor("the new task") { item("Tasks", "walrus") != nil }
            let before = try kept(long)! as NSDictionary
            try app.press("the names") {
                app.meetings.flatMap {
                    find($0) { title($0).hasPrefix("Speakers: ") && string($0, kAXRoleAttribute) != kAXStaticTextRole }
                }
            }
            try app.fillInMeetings("Name of Speaker 4", "Zelda")
            try app.expectInMeetings("The transcript or its speakers have changed since this summary was written.")
            try app.press("Instructions") {
                app.meetings.flatMap {
                    find($0) { title($0) == "Instructions" && string($0, kAXRoleAttribute) != kAXStaticTextRole }
                }
            }
            let field = "What the overview is about, in every meeting"
            try app.focusInMeetings(kAXTextAreaRole, field)
            app.paste("Write only about the money.")
            try app.clickInMeetings("Save Instructions")
            try app.expectInMeetings("Saved. The next summary uses them.")
            try picture("summary-instructions", rym, .normal)
            try app.clickInMeetings("Write New Summary")
            print(String(format: "  a whole summary took %.0f s", try waitForTheEnd()))
            try app.expectInMeetings("The one that you have stays until you choose. It has your changes, and the new one does not.")
            try check("the changes of the user are as they were", try kept(long).map { $0 as NSDictionary } == before)
            try check("the window shows them", item("Tasks", "walrus") != nil)
            try app.clickInMeetings("Show New Summary")
            try waitFor("the new one") { item("Tasks", "walrus") == nil && !items("Overview").isEmpty }
            try check("it cannot be changed yet", app.inMeetings(kAXButtonRole, "Add Task") == nil)
            for text in items("Overview") { print("  new overview: \(text)") }
            try picture("summary-new", rym, .normal)
            let next = try kept(long, "next")! as NSDictionary
            try app.clickInMeetings("Keep Current Summary")
            try waitFor("the old one to stay") { try kept(long, "next") == nil && item("Tasks", "walrus") != nil }
            try app.expectInMeetings("have changed since this summary was written")
            try rym.quit()
            try write(long, try note("summary", ["current": before, "next": next]))
            try rym.start()
            try app.openMeetings()
            try app.openMeeting("Board")
            try app.clickInMeetings("Use New Summary")
            try waitFor("the new one in its place") { try kept(long).map { $0 as NSDictionary } == next }
            try waitFor("the window to show it") { item("Tasks", "walrus") == nil && !items("Overview").isEmpty }
            print("PASS a newer summary waits, and only the user replaces the one with their changes")

            // MARK: Quit and deleted

            try app.clickInMeetings("Write New Summary")
            try waitFor("the first part", timeout: 600) { (share() ?? 0) > 0 }
            pump(2)
            let helper = try languageModelHelpers(of: rym)[0]
            print("  quit at \(share() ?? 0)%")
            try rym.quit()
            try waitFor("the helper to end with RYM") { kill(helper, 0) != 0 }
            try check("the summary is as it was", try kept(long).map { $0 as NSDictionary } == next)
            try rym.start()
            try app.openMeetings()
            try app.openMeeting("Board")
            try app.clickInMeetings("Write New Summary")
            try waitFor("the first part", timeout: 600) { (share() ?? 0) > 0 }
            try app.clickInMeetings("Delete…")
            try app.answer("Delete Meeting", to: "Delete the meeting?")
            try waitFor("its folder to go") { !files.fileExists(atPath: long.path) }
            pump(3)
            try check("no file has its words", !saved.filesHave("kingsbridge"))
            try check("the other summary is there", try kept(short) != nil)
            try check("the log has no text", !["kingsbridge", "walrus", "zelda", "money"].contains { rym.log.lowercased().contains($0) })
            try rym.quit()
            print("PASS RYM can quit and delete the meeting while it writes, and leaves nothing behind")
        }

        if let model { try real(model) } else { try prepared() }
    }
}
