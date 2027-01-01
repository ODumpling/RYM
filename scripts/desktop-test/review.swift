import AVFoundation
import AppKit
import ApplicationServices

private let lineCount = 1800
/// Every line of the long meeting takes 2 s.
private let hour = lineCount * 2
/// The tone on each track changes every 10 min, so that it tells where the sound is from.
private func tones(at second: Int) -> (microphone: Double, system: Double) {
    let part = Double(second / 600)
    return (600 + 200 * part, 2100 + 200 * part)
}

/// What somebody could say, or a tone could make Whisper write, to look like something else.
private let hostile = #"<img src=x onerror="document.title='HTML'"><a href="https://example.com">click</a> **bold** [link](https://example.com) # end"#

/// Reads, searches, plays, copies and exports an hour of a meeting, and looks at every state that a
/// meeting can be in.
func testReview(_ wav: URL, _ expected: String) throws {
    try withMicrophone { microphone in
        let files = FileManager.default
        let rym = try RYM(.app, hears: nil)
        rym.meeting = rym.folder.deletingLastPathComponent().appending(path: "\(rym.folder.lastPathComponent)-events")
        let page = Page("review page")
        defer {
            page.window.close()
            rym.stop()
            try? files.removeItem(at: rym.meeting!)
        }
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)
        let command = key("Left Command").flags!
        let (down, up) = (Key(name: "Down", code: 125), Key(name: "Up", code: 126))
        let (enter, end) = (Key(name: "Return", code: 36), Key(name: "End", code: 119))
        func lines() -> [AXUIElement] { app.transcript.map(children) ?? [] }
        func said(_ line: AXUIElement) -> String { texts(tree(line)).joined(separator: " ") }

        // MARK: No meeting, and one that records

        try files.createDirectory(at: rym.folder.appending(path: "settings"), withIntermediateDirectories: true)
        try Data(#"{"enabled":true}"#.utf8).write(to: rym.folder.appending(path: "settings/history.json"))
        try rym.start()
        try app.openMeetings()
        try app.expectInMeetings("No meetings yet.")
        try picture("review-empty", rym, .normal)
        try controls.choose("Start Meeting")
        try app.expectInMeetings("Recording")
        try check("a meeting that records cannot be deleted", app.inMeetings(kAXButtonRole, "Delete…") == nil)
        for _ in 0..<3 {
            let voice = try AVAudioPlayer(contentsOf: wav)
            voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
            voice.play()
            pump(voice.duration + 1)
        }
        try waitFor("text while it records", timeout: 40) { lines().count > 1 }
        try check("it plays nothing meanwhile", app.inMeetings(kAXButtonRole, "Play") == nil)
        try picture("review-recording", rym, .normal)
        try controls.click("Stop")
        let template = saved.meetings[0]
        try waitFor("the meeting to be done", timeout: 60) { try saved.state(template) == "done" }
        try app.expectInMeetings("Transcribed")
        let calendar = Calendar.current
        let weekday = calendar.weekdaySymbols[calendar.component(.weekday, from: Date()) - 1]
        let field = app.inMeetings(kAXTextFieldRole, "Title").flatMap { string($0, kAXValueAttribute) } ?? ""
        try check("the title says when it was: \(field)", field.hasPrefix(weekday) && field.hasSuffix("meeting"))
        try app.fillInMeetings("Title", "Short talk")
        try waitFor("the title in the list, not \(app.meetingList.map(title))") { app.listed("Short talk") != nil }
        print("PASS a meeting shows its text while it records, and has a title that can be changed")

        // MARK: The dictation history is another thing

        func dictate() throws {
            try page.focus()
            try hold(in: page) {
                let voice = try AVAudioPlayer(contentsOf: wav)
                voice.currentDevice = text(microphone, kAudioDevicePropertyDeviceUID)
                pump(0.3)
                voice.play()
                pump(voice.duration + 0.3)
            }
            try waitFor("the text of the dictation", timeout: 30) { !page.text.string.isEmpty }
        }
        func history() throws -> String {
            let file = rym.folder.appending(path: "history.sqlite3").path
            return try run("/usr/bin/sqlite3", ["-cmd", ".timeout 5000", file, "SELECT rowid, text FROM dictations"])
        }
        try dictate()
        try waitFor("one dictation in the history") {
            files.fileExists(atPath: rym.folder.appending(path: "history.sqlite3").path)
        }
        let dictations = try history()
        try check("one dictation, and not the meeting: \(dictations)", dictations.split(separator: "\n").count == 1)
        try check("one meeting, and not the dictation", saved.meetings.count == 1)
        try rym.quit()

        // MARK: An hour, and one of each state

        /// A copy of the short meeting with another content. The number is the time of its start.
        func add(_ id: Int, _ sql: String) throws -> URL {
            let folder = saved.folder.appending(path: "\(id)")
            try files.copyItem(at: template, to: folder)
            for name in try files.contentsOfDirectory(atPath: folder.path) where name.hasSuffix(".pcm") {
                try files.removeItem(at: folder.appending(path: name))
            }
            let script = folder.appending(path: "script")
            try """
                BEGIN;
                DELETE FROM segments; DELETE FROM marks; DELETE FROM missing; DELETE FROM notes;
                INSERT INTO words(words) VALUES ('rebuild');
                UPDATE meeting SET length = \(hour)000000000, audio = 0;
                UPDATE tracks SET settled = \(hour)000000000;
                \(sql)
                COMMIT;
                """.write(to: script, atomically: true, encoding: .utf8)
            try run("/usr/bin/sqlite3", [folder.appending(path: "meeting.sqlite3").path, ".read \(script.path)"])
            try files.removeItem(at: script)
            return folder
        }
        func segment(_ index: Int, _ words: String, unclear: Bool = false) -> String {
            let (track, start) = (index % 2 == 0 ? "microphone" : "system", index * 2)
            let text = words.replacingOccurrences(of: "'", with: "''")
            return """
                INSERT INTO segments(track, start, end, text, unclear) VALUES \
                ('\(track)', \(start)000000000, \(start + 1)900000000, '\(text)', \(unclear ? 1 : 0));
                """
        }
        func seconds(_ time: Int) -> String { #"{"secs":\#(time),"nanos":0}"# }
        func clock(_ time: Int) -> String {
            let (minutes, rest) = (time / 60, String(format: "%02d", time % 60))
            return minutes < 60 ? "\(minutes):\(rest)" : "\(minutes / 60):\(String(format: "%02d", minutes % 60)):\(rest)"
        }
        func words(_ index: Int) -> String {
            switch index {
            case 1200: return "The pelican lands at noon."
            case 1205: return hostile
            case 1500: return "Another pelican, which nobody expected."
            default: return "This is line \(index) of a long talk about the plans for next year."
            }
        }
        // Two people on each side, in turn.
        let turns = (0..<lineCount).map { index in
            let speaker = index % 2 + (index / 20 % 2) * 2 + 1
            return """
                {"start":\(seconds(index * 2)),"end":\(seconds(index * 2 + 2)),"speaker":\(speaker),"certainty":0.9}
                """
        }
        let people = (1...4).map { #"{"id":\#($0),"place":"\#($0 % 2 == 1 ? "here" : "there")"}"# }
        let analysis = """
            {"analysis":{"speakers":[\(people.joined(separator: ","))],"turns":[\(turns.joined(separator: ","))]},\
            "problem":null,"missed":{"speakers":[],"turns":[]}}
            """
        let pcm = Dictionary(uniqueKeysWithValues: ["microphone", "system"].map { track in
            var sound = Data(capacity: hour * 32_000)
            for part in 0..<(hour / 600) {
                let tone = tones(at: part * 600)
                let hertz = track == "microphone" ? tone.microphone : tone.system
                // All tones are the same again after a second.
                let second = (0..<16_000).map { Int16(6000 * sin(Double($0) * hertz * 2 * .pi / 16_000)).littleEndian }
                let bytes = second.withUnsafeBytes { Data($0) }
                for _ in 0..<600 { sound.append(bytes) }
            }
            return (track, sound)
        })
        let start = 1_798_000_000_000
        let long = try add(
            start,
            """
            \((0..<lineCount).map { segment($0, words($0), unclear: $0 == 1201) }.joined(separator: "\n"))
            INSERT INTO marks(track, at, sample, gap) VALUES
                ('microphone', 0, 0, NULL), ('system', 0, 0, NULL);
            UPDATE tracks SET samples = \(hour * 16_000), passed = \(hour * 16_000);
            UPDATE meeting SET audio = 1;
            INSERT INTO missing(track, start, end, first, samples, why) VALUES
                ('system', 2403000000000, 2404000000000, 38448000, 16000, 'a test');
            INSERT INTO notes VALUES ('speakers', '\(analysis)'), ('title', '"Long talk"');
            """)
        for (track, sound) in pcm { try sound.write(to: long.appending(path: "\(track).pcm")) }
        // A day of meetings, without audio, and one of each state.
        for number in 1...8 {
            _ = try add(
                start - number * 3_600_000,
                """
                \((0..<lineCount).map { segment($0, "Meeting \(number) has line \($0) about the lighthouse.") }.joined(separator: "\n"))
                INSERT INTO notes VALUES ('title', '"Day \(number)"');
                """)
        }
        _ = try add(
            start - 100 * 3_600_000,
            """
            UPDATE meeting SET state = '"processing"'; UPDATE tracks SET settled = 60000000000;
            \(segment(0, "Only the start."))
            INSERT INTO notes VALUES ('title', '"Cut off"');
            """)
        _ = try add(
            start - 101 * 3_600_000,
            #"UPDATE meeting SET state = '"failed"', problem = 'no model'; INSERT INTO notes VALUES ('title', '"Went wrong"');"#)
        let broken = saved.folder.appending(path: "\(start - 102 * 3_600_000)")
        try files.createDirectory(at: broken, withIntermediateDirectories: true)
        try Data("not a database".utf8).write(to: broken.appending(path: "meeting.sqlite3"))

        // MARK: States

        try rym.start()
        try waitFor("the meetings to open by themselves") { app.meetings != nil }
        try app.expectInMeetings("The transcript is not finished: 1:00 of 1:00:00.")
        try check("its text ends with a note", lines().last.map(said)?.contains("not finished from here on") == true)
        try check("all 13 meetings are listed, not \(app.meetingList.count)", app.meetingList.count == 13)
        try app.openMeeting("Went wrong")
        try app.expectInMeetings("RYM could not finish the transcript. no model")
        try app.expectInMeetings("There is no text yet.")
        try app.press("the unreadable meeting") { app.meetingList.last }
        try app.expectInMeetings("RYM could not read the transcript")
        try picture("review-unreadable", rym, .normal)
        try app.openMeeting("Day 3")
        try app.expectInMeetings("no audio")
        try waitFor("its transcript") { lines().count == lineCount }
        try check("nothing to play without audio", app.inMeetings(kAXButtonRole, "Play") == nil)
        print("PASS interrupted, failed, unreadable and without audio: each meeting says what it is")

        // MARK: An hour is fast

        func time(_ what: String, _ limit: Double, _ act: () throws -> Void, until done: () -> Bool) throws {
            let before = Date()
            try act()
            try waitFor("\(what), while Meetings says \(app.meetingsSay)", done)
            let took = Date().timeIntervalSince(before)
            print(String(format: "  %@: %.0f ms", what, took * 1000))
            try check("\(what) within \(limit) s", took < limit)
        }
        let talk = app.listed("Long talk")!
        // One more, for the missing part.
        try time("an hour is open", 1, { press(talk) }) { lines().count == lineCount + 1 }
        try picture("review-long", rym, .normal)

        /// The match that the window shows, such as "2 of 7 matches".
        func match() -> String {
            let say = app.meetingsSay
            return say.range(of: "[0-9]+ of [0-9]+ match(es)?", options: .regularExpression).map { String(say[$0]) } ?? ""
        }
        let list = app.meetingList
        try check("the focus can move to the list", list.count == 13)
        // Only with the keyboard from here on.
        tap(Key(name: "F", code: 3), with: command)
        try waitFor("the search field to have the keyboard, not \(app.focused)") { app.focused == "Search meetings" }
        app.paste("lighthouse")
        try time("a search in 13 meetings", 1.5, {}) { app.meetingsSay.contains("8 meetings") }
        tap(enter)
        try waitFor("the first meeting with a match, not \(match())") { match() == "1 of 1800 matches" }
        app.paste("pelican")
        try time("another search", 1.5, {}) { app.meetingList.count == 1 }
        // The meeting that is open has no match, so Return opens the one that has.
        try time("the match in another meeting", 1, { tap(enter) }) { match() == "1 of 2 matches" }
        try check("the list quotes it: \(app.meetingList.map(title))", app.listed("2 matches. 40:00") != nil)
        func isInSight(_ index: Int) -> Bool {
            guard let window = app.meetings.flatMap(frame), let line = frame(lines()[index]) else { return false }
            return window.contains(line)
        }
        // The missing part is one line before.
        let first = lines().firstIndex { said($0).contains("lands at noon") } ?? 0
        try check("the match is in sight", isInSight(first))
        try picture("review-search", rym, .normal)
        try time("the next match", 0.5, { tap(enter) }) { match() == "2 of 2 matches" }
        try time("around to the first", 0.5, { tap(enter) }) { match() == "1 of 2 matches" }
        try time("back to the last", 0.5, { tap(enter, with: shift.flags!) }) { match() == "2 of 2 matches" }
        app.paste("Day 5")
        try waitFor("the meeting with this title") { app.meetingList.count == 1 && app.listed("Day 5") != nil }
        tap(enter)
        try waitFor("it to open") { app.inMeetings(kAXTextFieldRole, "Title").flatMap { string($0, kAXValueAttribute) } == "Day 5" }
        app.paste("walrus")
        try app.expectInMeetings("No meeting has these words.")
        try picture("review-nothing", rym, .normal)
        tap(escape)
        try waitFor("all meetings again") { app.meetingList.count == 13 }
        try app.openMeeting("Day 3")
        try waitFor("a click to give the list the keyboard, not \(app.focused)") { app.focused.contains("Day 3") }
        tap(up)
        tap(up)
        try waitFor("the arrow keys to go to the long meeting, not \(app.focused)") { app.focused.contains("Day 1") }
        tap(up)
        try waitFor("the long meeting") { lines().count == lineCount + 1 }
        print("PASS a search finds a quote in all meetings, and the keyboard goes from match to match")

        // MARK: Names

        try app.press("the names") {
            app.meetings.flatMap {
                find($0) { title($0).hasPrefix("Speakers: ") && string($0, kAXRoleAttribute) != kAXStaticTextRole }
            }
        }
        try app.fillInMeetings("Name of Speaker 1", "Žofia <b>")
        let picker = { find(lines()[0]) { string($0, kAXRoleAttribute) == kAXPopUpButtonRole } }
        try time("a new name everywhere", 1, {}) { picker().flatMap { string($0, kAXValueAttribute) } == "Žofia <b>" }
        try picture("review-names", rym, .normal)
        tap(Key(name: "F", code: 3), with: command)
        pump(0.1)
        app.paste("zofia pelican")
        try waitFor("the line of Žofia about a pelican, not \(match())") {
            match() == "1 of 1 match"
        }
        try app.expectInMeetings("Žofia")
        tap(escape)
        print("PASS a search also finds the names that the user gave")

        // MARK: Keyboard, copy and export

        func focusLine(_ index: Int) throws {
            let button = find(lines()[index]) { string($0, kAXRoleAttribute) == kAXButtonRole }!
            AXUIElementSetAttributeValue(button, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        }
        try focusLine(0)
        try waitFor("the first line to have the keyboard, not \(app.focused)") { app.focused == "Play from 0:00" }
        try time("the next line", 0.3, { tap(down) }) { app.focused == "Play from 0:02" }
        try time("the last line", 0.5, { tap(end) }) { app.focused == "Play from \(clock(hour - 2))" }
        try time("the line above", 0.3, { tap(up) }) { app.focused == "Play from \(clock(hour - 4))" }
        tap(tab)
        try waitFor("Tab to go to the speaker, not \(app.focused)") { app.focused == "Speaker at \(clock(hour - 4))" }

        func copied(_ act: () throws -> Void) throws -> String {
            let count = NSPasteboard.general.changeCount
            try act()
            try waitFor("a copy") { NSPasteboard.general.changeCount > count }
            pump(0.1)
            return NSPasteboard.general.string(forType: .string) ?? ""
        }
        try focusLine(first)
        try waitFor("the pelican to have the keyboard") { app.focused == "Play from 40:00" }
        tap(down, with: shift.flags!)
        tap(down, with: shift.flags!)
        try waitFor("three lines to be selected") { app.inMeetings(kAXButtonRole, "Copy 3 Lines") != nil }
        try picture("review-selected", rym, .normal)
        let part = try copied { tap(Key(name: "C", code: 8), with: command) }
        let missing = "Could not transcribe 1 s of the sound of this Mac: a test."
        try check(
            "the lines with times and speakers: \(part)",
            part == """
                [40:00] Žofia <b>: The pelican lands at noon.
                [40:02] Speaker 2 (guess): \(words(1201)) [unclear]
                [40:03] (\(missing))
                [40:04] Žofia <b>: \(words(1202))

                """)
        try app.press("With times") { app.inMeetings(kAXCheckBoxRole, "With times") }
        try app.press("With speakers") { app.inMeetings(kAXCheckBoxRole, "With speakers") }
        let bare = try copied { try app.clickInMeetings("Copy 3 Lines") }
        try check(
            "the lines alone: \(bare)",
            bare == "The pelican lands at noon.\n\(words(1201)) [unclear]\n(\(missing))\n\(words(1202))\n")
        try app.press("With times") { app.inMeetings(kAXCheckBoxRole, "With times") }
        try app.press("With speakers") { app.inMeetings(kAXCheckBoxRole, "With speakers") }
        try focusLine(first)
        tap(escape)
        let all = try copied { try app.clickInMeetings("Copy Transcript") }
        try check("the copy has a line for each: \(all.split(separator: "\n").count)", all.split(separator: "\n").count == lineCount + 3)

        /// Saves in the folder of RYM, and returns the text.
        func export(_ button: String, _ name: String) throws -> String {
            try app.clickInMeetings(button)
            try waitFor("the dialog to save") {
                app.meetings.map { children($0).contains { string($0, kAXRoleAttribute) == kAXSheetRole } } == true
            }
            pump(0.5)
            // Opens the field for a path.
            tap(Key(name: "G", code: 5), with: command | shift.flags!)
            pump(0.7)
            app.paste(rym.folder.appending(path: name).path)
            pump(0.3)
            tap(enter)
            pump(0.7)
            tap(enter)
            let file = rym.folder.appending(path: name)
            try waitFor("the file \(name)") { files.fileExists(atPath: file.path) }
            try app.expectInMeetings("Exported")
            // The user's own copy, which must not count as one that RYM left behind.
            defer { try? files.removeItem(at: file) }
            return try String(contentsOf: file, encoding: .utf8)
        }
        let plain = try export("Export Text…", "talk.txt")
        try check("the file is the same as the copy", plain == all)
        try check("it begins with the title", plain.hasPrefix("Long talk\n20"))
        try check("it says what is missing", plain.contains("[40:03] (\(missing))"))
        let markdown = try export("Export Markdown…", "talk.md")
        try check("the Markdown begins with the title", markdown.hasPrefix("# Long talk\n\n20"))
        try check(
            "what was said is no Markdown",
            markdown.contains(#"\<img src\=x onerror\="document.title\='HTML'"\>"#)
                && markdown.contains(##"\*\*bold\*\* \[link\](https://example.com) \# end"##)
                && !markdown.contains(" <img") && !markdown.contains("Žofia <b>"))
        // Nor is it HTML in the window.
        let odd = lines().first { said($0).contains("<img src=x") }
        try check("the window shows the text as it is", odd.map { said($0).contains("[link](https://example.com)") } == true)
        try check("there is no link and no picture", odd.flatMap { find($0) {
            [kAXImageRole, "AXLink"].contains(string($0, kAXRoleAttribute))
        } } == nil)
        try check("no script ran", app.meetings != nil)
        print("PASS lines are selected and copied with the keyboard, and both exports have all of it")

        // MARK: Playback

        let other = try RYM(.app, hears: nil)
        other.meeting = other.folder.deletingLastPathComponent().appending(path: "\(other.folder.lastPathComponent)-events")
        defer {
            other.stop()
            try? files.removeItem(at: other.meeting!)
        }
        try other.start()
        let recorder = Controls(app: App(other))
        try recorder.choose("Start Meeting")
        try recorder.expect("Recording a meeting")
        pump(1)
        try app.openMeetings()
        try focusLine(first)
        tap(enter)
        try waitFor("it to play") { app.inMeetings(kAXButtonRole, "Pause") != nil }
        try picture("review-playing", rym, .normal)
        let playing = DispatchTime.now().uptimeNanoseconds
        // Longer than one part of the sound.
        pump(13)
        let memory = try run("/bin/ps", ["-axo", "rss=,comm="]).split(separator: "\n")
            .filter { $0.contains("rym-desktop") || $0.contains("WebKit") }
        try app.expectInMeetings("40:1")
        let marked = lines()[(first + 4)...(first + 9)].contains { attribute($0, "AXARIACurrent") as? String == "true" }
        try check("the line that is heard is marked", marked)
        try app.clickInMeetings("Pause")
        let quiet = DispatchTime.now().uptimeNanoseconds
        try waitFor("it to stop") { app.inMeetings(kAXButtonRole, "Play") != nil }
        pump(1.5)
        try recorder.click("Stop")
        try waitFor("the other meeting to end", timeout: 60) { recorder.frame == nil }
        pump(0.5)
        let recorded = try Recorded(other.meeting!)
        let (from, to) = (playing + 1_000_000_000, quiet - 500_000_000)
        let there = tones(at: 2400), start0 = tones(at: 0)
        let heard = { (hertz: Double) in recorded.median(hertz, "system", from, to) }
        print(String(
            format: "  heard %.3f at %.0f Hz and %.3f at %.0f Hz, and %.3f and %.3f at the tones of the start",
            heard(there.microphone), there.microphone, heard(there.system), there.system,
            heard(start0.microphone), heard(start0.system)))
        try check("both tracks are heard from 40:00 on", heard(there.microphone) > 0.05 && heard(there.system) > 0.05)
        try check("and nothing from the start", heard(start0.microphone) < 0.01 && heard(start0.system) < 0.01)
        let click = recorded.trace(3500, "system", from, to)
        print(String(format: "  the most beside the tones, as a click has: %.4f", click.level))
        try check("nothing clicks between two parts", click.level < 0.01)
        let silence = recorded.peak("system", quiet + 1_000_000_000, quiet + 1_400_000_000)
        try check("it is quiet after Pause: \(silence)", silence < 0.001)
        for line in memory {
            let kilobytes = Int(line.split(separator: " ")[0]) ?? 0
            print("  \(line.split(separator: "/").last ?? ""): \(kilobytes / 1024) MB of memory")
        }
        print("PASS a line plays from its time, with both tracks")

        // MARK: Deleted while it is open

        let log = rym.log.lowercased()
        try check("the log has no text and no name", !["pelican", "žofia", "long talk"].contains(where: log.contains))
        try app.openMeetings()
        try app.clickInMeetings("Play")
        try app.clickInMeetings("Delete…")
        try app.answer("Delete Meeting", to: "Delete the meeting?")
        try app.expectInMeetings("This meeting was deleted.")
        try picture("review-deleted", rym, .normal)
        try check("its folder is gone", !files.fileExists(atPath: long.path))
        try check("the others are listed", app.meetingList.count == 12)
        try check("no file has its words", !saved.filesHave("pelican lands"))
        try check("the history of dictations is as it was", try history() == dictations)
        print("PASS a meeting that is deleted while it is open and plays goes away, and nothing else does")
        try rym.quit()
    }
}

private func frame(_ element: AXUIElement) -> CGRect? {
    guard let position = attribute(element, kAXPositionAttribute), let size = attribute(element, kAXSizeAttribute)
    else { return nil }
    var (origin, extent) = (CGPoint.zero, CGSize.zero)
    AXValueGetValue(position as! AXValue, .cgPoint, &origin)
    AXValueGetValue(size as! AXValue, .cgSize, &extent)
    return CGRect(origin: origin, size: extent)
}
