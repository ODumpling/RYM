import AVFoundation
import AppKit
import ApplicationServices

/// A meeting that `speakers meeting` has made: one sound for each track, and who says what when.
private struct Spoken {
    struct Line {
        let start: Double
        let end: Double
        let here: Bool
        let voice: String
        let text: String
        var words: Set<String> { meaningful(text) }
    }

    let lines: [Line]
    let call: Call

    init(_ folder: URL, _ input: AudioObjectID) throws {
        let files = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        guard let script = files.first(where: { $0.pathExtension == "tsv" }) else {
            throw Failure("\(folder.path) has no meeting")
        }
        lines = try String(contentsOf: script, encoding: .utf8).split(separator: "\n").map { line in
            let part = line.components(separatedBy: "\t")
            return Line(
                start: Double(part[0])!, end: Double(part[1])!, here: part[2] == "here", voice: part[3], text: part[4])
        }
        let name = script.deletingPathExtension()
        call = try Call(
            microphone: name.appendingPathExtension("microphone.wav"), others: name.appendingPathExtension("system.wav"),
            on: input)
    }

    var length: Double { call.length }
}

private func meaningful(_ text: String) -> Set<String> {
    Set(text.lowercased().split { !$0.isLetter }.map(String.init).filter { $0.count > 4 })
}

/// Takes a whole meeting from Start Meeting to Delete, with everything that a person does with it, while
/// `Watch` measures RYM from outside. `RYM_JOURNEY` is a folder that `speakers meeting` has made, so its
/// length is the length of the meeting. See "A whole meeting" in README.md.
func testJourney(_ wav: URL, _ expected: String) throws {
    let environment = ProcessInfo.processInfo.environment
    guard let folder = environment["RYM_JOURNEY"].map({ URL(filePath: $0) }) else {
        return print("SKIP needs a meeting in RYM_JOURNEY, see README.md")
    }
    guard let languageModel else { return print("SKIP needs the language model") }
    let files = FileManager.default
    let speakerModel = environment["RYM_SPEAKER_MODEL"].map { URL(filePath: $0) }
        ?? files.homeDirectoryForCurrentUser.appending(path: ".cache/rym-test-models/Nemotron-3-Diarization.q8_0.gguf")
    guard files.fileExists(atPath: speakerModel.path) else { return print("SKIP needs the speaker model") }

    try withMicrophone { microphone in
        let spoken = try Spoken(folder, microphone)
        // The path of the socket for sharing must be short, and the temporary folder of macOS is long.
        let rym = try RYM(.app, hears: nil, in: URL(filePath: "/private/tmp"))
        rym.opensAlone = true
        let page = Page("journey page")
        let (saved, app) = (Saved(rym: rym), App(rym))
        let controls = Controls(app: app)
        let settings = rym.folder.appending(path: "settings")
        for (name, model) in [("language-model", languageModel), ("speaker-model", speakerModel)] {
            try JSONEncoder().encode(["path": model.path]).write(to: settings.appending(path: "\(name).json"))
        }
        let watch = Watch(saved)
        var isDone = false
        defer {
            watch.stop()
            page.window.close()
            if !isDone {
                // Nobody real is in it, and an hour of it takes an hour.
                let kept = URL(filePath: "/private/tmp/rym-journey-failed")
                do {
                    // 0 would be this test.
                    if rym.pid != 0 { kill(rym.pid, SIGKILL) }
                    try waitFor("RYM to be gone") { rym.pid == 0 || kill(rym.pid, 0) != 0 }
                    if files.fileExists(atPath: kept.path) { try files.removeItem(at: kept) }
                    try files.copyItem(at: saved.folder, to: kept)
                    print("  the meetings so far are in \(kept.path)")
                } catch { print("  the meetings so far are not kept: \(error)") }
            }
            rym.stop()
        }
        var logs = ""
        /// What no segment of this meeting has, said only while it is paused or cancelled.
        let secret = "marzipan"
        let hidden = rym.folder.appending(path: "hidden.wav")
        try run("/usr/bin/say", ["-v", "Daniel", "--data-format=LEI16@22050", "-o", hidden.path, "Marzipan, marzipan, and more marzipan."])
        let fixture = meaningful(expected)

        /// One dictation must arrive once, and change nothing else.
        @discardableResult
        func dictate(_ when: String) throws -> ClosedRange<Double> {
            let began = Date().timeIntervalSince1970
            page.text.string = ""
            try page.focus()
            let (clipboard, pastes) = (readClipboard(), page.text.pastes)
            let released = try hold(in: page) {
                try waitFor("RYM to record") { app.status.hasPrefix("Recording") }
                let voice = try Call(microphone: wav, on: microphone)
                try voice.play()
                pump(voice.length + 0.3)
            }
            try waitFor("the text of the dictation \(when)", timeout: 90) { !page.text.string.isEmpty }
            let took = Date().timeIntervalSince(released)
            let heard = began...released.timeIntervalSince1970
            let once = page.text.string
            try check("it is what was said: \(once)", meaningful(once).intersection(fixture).count * 3 > fixture.count * 2)
            pump(3)
            try check("it is pasted once", page.text.string == once && page.text.pastes == pastes + 1)
            try check("the clipboard is as it was", readClipboard() == clipboard)
            print(String(format: "PASS a dictation %@ is pasted once, %.1f s after the key", when, took))
            return heard
        }
        /// An Escape must leave nothing, not even later.
        func cancel(_ when: String) throws {
            page.text.string = ""
            try page.focus()
            let (clipboard, pastes) = (readClipboard(), page.text.pastes)
            try hold(in: page) {
                try waitFor("RYM to record") { app.status.hasPrefix("Recording") }
                let voice = try Call(microphone: wav, on: microphone)
                try voice.play()
                pump(voice.length)
                try check("RYM still records", app.status.hasPrefix("Recording"))
                tap(escape)
                try waitFor("Escape to end the take, not \(app.status)") { app.status.hasPrefix("Ready") }
            }
            pump(8)
            try check("a cancelled take inserts nothing: \(page.text.string)", page.text.string.isEmpty && page.text.pastes == pastes)
            try check("the clipboard is as it was", readClipboard() == clipboard)
            print("PASS a cancelled take \(when) inserts nothing")
        }

        // MARK: The meeting

        func sayNetwork() {
            let isThere = (try? run("/usr/bin/curl", ["--silent", "--max-time", "3", "--output", "/dev/null", "http://1.1.1.1"])) != nil
            print(isThere ? "NOT OFFLINE: 1.1.1.1 answers, see scripts/no-network.sh" : "  no answer from 1.1.1.1")
        }
        sayNetwork()
        try rym.start()
        watch.start(rym.pid)
        try cancel("before a meeting")
        try dictate("before a meeting")
        let (copied, pasted) = (NSPasteboard.general.changeCount, page.text.string)
        try controls.choose("Start Meeting")
        try controls.expect("Recording a meeting")
        let meeting = saved.meetings[0]
        let began = Double(meeting.lastPathComponent)! / 1000
        watch.follow(meeting)
        /// When the call was at which second, at both ends of each part without a stop.
        var clock: [(from: Call.Moment, to: Call.Moment)] = []
        /// Plays both sides until this second of the call.
        func play(until end: Double) throws {
            let call = spoken.call
            try call.play()
            try waitFor("the call to get to \(end) s, not \(call.second)", timeout: spoken.length + 60) { call.second >= end }
            guard let part = call.pause() else { throw Failure("the call did not play") }
            clock.append(part)
            let (wall, file) = (part.to.time - part.from.time, part.to.second - part.from.second)
            print(String(
                format: "  played %.1f to %.1f s, %.0f ms faster than the clock of the Mac",
                part.from.second, part.to.second, (file - wall) * 1000))
        }
        /// The next moment after this share of the meeting in which nobody speaks.
        func quiet(after share: Double) -> Double {
            let after = spoken.length * share
            let lines = zip(spoken.lines, spoken.lines.dropFirst())
            return lines.first { $0.0.end > after }.map { ($0.0.end + $0.1.start) / 2 } ?? after
        }

        try play(until: quiet(after: 0.25))
        try check("the meeting pastes nothing", page.text.string == pasted && NSPasteboard.general.changeCount == copied)
        pump(1)
        let dictation = try dictate("during a meeting")
        try cancel("during a meeting")
        try play(until: quiet(after: 0.5))

        // Sound that nobody may keep.
        pump(1)
        try controls.click("Pause")
        try controls.expect("Meeting paused")
        try waitFor("the microphone to be released") { !hasMicrophone(rym.pid) }
        pump(1)
        func sound() throws -> [String] {
            try ["microphone", "system"].map { track in
                let file = meeting.appending(path: "\(track).pcm").path
                return try run("/sbin/md5", ["-q", file])
            }
        }
        let before = try sound()
        for device in [microphone, nil] {
            let voice = try AVAudioPlayer(contentsOf: hidden)
            if let device { voice.currentDevice = text(device, kAudioDevicePropertyDeviceUID) }
            try check("it plays", voice.play())
            pump(voice.duration / 2)
            try check("it still plays", voice.isPlaying && voice.currentTime > 0)
            pump(voice.duration / 2 + 0.5)
        }
        try dictate("while a meeting is paused")
        try check("a paused meeting writes no sound", try sound() == before)
        print("PASS both sound files are the same, byte by byte, after 2 sentences and a dictation during a pause")
        page.text.string = ""
        try controls.click("Resume")
        try controls.expect("Recording a meeting")
        pump(1)
        try play(until: spoken.length)
        pump(2)
        try check("the meeting pasted nothing", page.text.string.isEmpty)
        try picture("journey-recording", rym, .floating)
        let stopped = Date()
        try controls.click("Stop")
        try waitFor("the microphone to be released") { !hasMicrophone(rym.pid) }
        try waitFor("the meeting to be done", timeout: 7200) {
            pump(1)
            return try saved.state(meeting) == "done"
        }
        pump(2)
        try check("it saw all segments", try watch.segments == saved.segments(meeting).count)
        watch.report(since: stopped, from: began)
        let speakers = try saved.ask(meeting, "SELECT json FROM notes WHERE name = 'speakers'").first?[0] ?? ""
        try check("the speakers were found, not \(speakers.prefix(300))", speakers.contains("\"problem\":null") && speakers.contains("\"analysis\":{"))

        // MARK: What is in the files

        try checkWhole(saved, meeting)
        // From the mark of each loss to the next one of the same track, when sound came again.
        let losses = try saved.ask(meeting, """
            SELECT track, at, next - at FROM (SELECT track, at, gap, LEAD(at, 1, (SELECT length FROM meeting)) OVER (PARTITION BY track ORDER BY id) AS next FROM marks)
            WHERE gap LIKE '%ropped%'
            """)
        for track in ["microphone", "system"] {
            let own = losses.filter { $0[0] == track }
            print(String(format: "  %@: %d times sound was lost, %.0f ms in all", track, own.count, own.reduce(0) { $0 + (Double($1[2]) ?? 0) } / 1e6))
            for loss in own {
                let at = (Double(loss[1]) ?? 0) / 1e9
                print(String(format: "    %.0f ms at %.2f s of the meeting, ", (Double(loss[2]) ?? 0) / 1e6, at)
                    + Date(timeIntervalSince1970: began + at).formatted(date: .omitted, time: .standard))
            }
        }
        let segments = try saved.segments(meeting)
        func all(_ track: String) -> [Saved.Segment] { segments.filter { $0.track == track } }
        try check("nothing of the pause is there", !segments.contains { $0.text.lowercased().contains(secret) })
        /// The second of the meeting when this second of the files was heard.
        func heard(_ file: Double) -> Double {
            let part = clock.last { $0.from.second <= file } ?? clock[0]
            let speed = (part.to.time - part.from.time) / (part.to.second - part.from.second)
            return part.from.time + (file - part.from.second) * speed - began
        }
        var times: [String: Int] = [:]
        for line in spoken.lines { for word in line.words { times[word, default: 0] += 1 } }
        for track in ["microphone", "system"] {
            let own = spoken.lines.filter { $0.here == (track == "microphone") }
            let text = all(track).map { ($0, meaningful($0.text)) }
            var (apart, found, wanted) = ([Double](), 0, 0)
            for line in own {
                for word in line.words where times[word] == 1 && !fixture.contains(word) {
                    wanted += 1
                    let there = text.filter { $0.1.contains(word) }
                    guard there.count == 1, let segment = there.first?.0 else { continue }
                    found += 1
                    let (start, end) = (Double(segment.start) / 1000, Double(segment.end) / 1000)
                    apart.append(max(0, max(start - heard(line.end), heard(line.start) - end)))
                }
            }
            print(String(
                format: "  %@: %d of %d words that were said once are there once; %.0f%% in a segment of their own time, the worst %.2f s beside it",
                track, found, wanted, 100 * Double(apart.filter { $0 == 0 }.count) / Double(max(1, apart.count)),
                apart.max() ?? 0))
            // Each line, also with words that come more than once: nothing long is missing or there twice.
            var (silent, longLines, said, written) = ([Spoken.Line](), 0, 0, 0)
            func long(_ text: String) -> [String] {
                text.lowercased().split { !$0.isLetter }.map(String.init).filter { $0.count > 4 && !fixture.contains($0) }
            }
            for line in own {
                said += long(line.text).count
                let wanted = line.words.subtracting(fixture)
                let (from, to) = (heard(line.start) - 2, heard(line.end) + 2)
                let near = text.filter { Double($0.0.start) / 1000 < to && Double($0.0.end) / 1000 > from }
                let there = near.reduce(into: Set<String>()) { $0.formUnion($1.1) }
                guard wanted.count >= 4 else { continue }
                longLines += 1
                if wanted.intersection(there).count * 3 < wanted.count { silent.append(line) }
            }
            for (segment, _) in text { written += long(segment.text).count }
            print("  \(track): \(said) long words said, \(written) written; \(silent.count) of \(longLines) long lines with less than a third of their words: \(silent.map { Int($0.start) })")
            try check("\(track) has all parts", silent.count * 50 <= longLines)
            try check("\(track) has nothing twice", written * 100 <= said * 110)
            try check("\(track) has most of the words", found * 10 > wanted * 7)
            try check("\(track) has each at its time, not \(apart.max() ?? 0) s off", (apart.max() ?? 0) < 2)
        }
        for (track, here) in [("microphone", false), ("system", true)] {
            let others = spoken.lines.filter { $0.here == here }.reduce(into: Set<String>()) { $0.formUnion($1.words) }
                .filter { times[$0] == 1 && !fixture.contains($0) }
            let leaked = others.intersection(all(track).reduce(into: Set()) { $0.formUnion(meaningful($1.text)) })
            print("  \(track) has \(leaked.count) of the \(others.count) words that were only on the other side: \(leaked.sorted())")
            // Whisper can write one of them for another word.
            try check("\(track) has only its own side", leaked.count * 20 <= others.count)
        }
        // The dictation during the meeting was on the microphone.
        let others = spoken.lines.reduce(into: Set<String>()) { $0.formUnion($1.words) }
        let dictated = fixture.subtracting(others)
        /// How many of them a track has in the time of the dictation, or at any time.
        func has(_ track: String, _ time: ClosedRange<Double>?) -> Int {
            let part = all(track).filter { segment in
                time.map { Double(segment.start) / 1000 + began < $0.upperBound && Double(segment.end) / 1000 + began > $0.lowerBound } ?? true
            }
            return dictated.intersection(part.reduce(into: Set()) { $0.formUnion(meaningful($1.text)) }).count
        }
        print("  words only of the dictations: \(dictated.count), on the microphone at that time \(has("microphone", dictation)), on the system audio at any time \(has("system", nil))")
        try check("a dictation is only on the microphone", has("microphone", dictation) * 2 > dictated.count && has("system", nil) == 0)
        print("PASS each track has the lines that it heard, at their time: a third of the long words or more in 98 of 100 long lines, and at most 110 written long words for 100 said ones")

        // MARK: Speakers

        try app.openMeetings()
        try app.press("the meeting") { app.meetingList.first }
        try app.expectInMeetings("Transcribed")
        try app.fillInMeetings("Title", "Journey")
        try waitFor("the title") { app.listed("Journey") != nil }
        struct Row {
            let element: AXUIElement
            let picker: AXUIElement
            let start: Double
            var speaker: String { string(picker, kAXValueAttribute) ?? "" }
        }
        func seconds(_ clock: String) -> Double { clock.split(separator: ":").reduce(0) { $0 * 60 + (Double($1) ?? 0) } }
        func rows() -> [Row] {
            (app.transcript.map(children) ?? []).compactMap { item in
                find(item) { string($0, kAXRoleAttribute) == kAXPopUpButtonRole }.map { picker in
                    let name = [kAXTitleAttribute, kAXDescriptionAttribute].compactMap { string(picker, $0) }
                        .first { $0.hasPrefix("Speaker at ") } ?? ""
                    return Row(element: item, picker: picker, start: seconds(String(name.dropFirst(11))))
                }
            }
        }
        var found: [String: [String: Int]] = [:]
        var example: [String: Row] = [:]
        let shown = rows()
        for row in shown {
            // The start of a segment is shown in whole seconds.
            guard let line = spoken.lines.first(where: { heard($0.start) - 1 <= row.start && row.start < heard($0.end) - 1 })
            else { continue }
            let speaker = row.speaker
            found[line.voice, default: [:]][speaker, default: 0] += 1
            if speaker.hasPrefix("Speaker"), example[speaker] == nil { example[speaker] = row }
        }
        for (voice, speakers) in found.sorted(by: { $0.key < $1.key }) {
            print("  \(voice): \(speakers.sorted { $0.value > $1.value }.map { "\($0.key) \($0.value)" }.joined(separator: ", "))")
        }
        let daniel = found["Daniel"]?.filter { $0.key.hasPrefix("Speaker") }.max { $0.value < $1.value }?.key ?? ""
        try check("Daniel has a speaker", !daniel.isEmpty)
        try app.press("the names") {
            app.meetings.flatMap {
                find($0) { title($0).hasPrefix("Speakers: ") && string($0, kAXRoleAttribute) != kAXStaticTextRole }
            }
        }
        try app.fillInMeetings("Name of \(daniel)", "Benjamin")
        try waitFor("the name in the transcript") { example[daniel]!.speaker == "Benjamin" }
        /// Opens a menu and types the start of the choice.
        func choose(_ letters: [Key], in popup: () -> AXUIElement?) throws {
            try app.press("the menu", popup)
            pump(0.5)
            letters.forEach { tap($0) }
            pump(0.2)
            tap(Key(name: "Return", code: 36))
        }
        let (s, o, b, e) = (Key(name: "S", code: 1), Key(name: "O", code: 31), Key(name: "B", code: 11), Key(name: "E", code: 14))
        try choose([s, o], in: { example[daniel]!.picker })
        try waitFor("somebody new, not \(example[daniel]!.speaker)") { example[daniel]!.speaker.hasPrefix("Speaker") }
        let new = example[daniel]!.speaker
        try choose([b, e], in: { app.inMeetings(kAXPopUpButtonRole, "\(new) is the same person as") })
        try waitFor("both to be Benjamin, not \(example[daniel]!.speaker)") { example[daniel]!.speaker == "Benjamin" }
        try app.expectInMeetings("Also \(new)")
        try check("the corrections are saved", try !saved.ask(meeting, "SELECT json FROM notes WHERE name = 'speaker-edits'").isEmpty)
        try picture("journey-speakers", rym, .normal)
        print("PASS a speaker gets a name, a segment another speaker, and two speakers become one")

        // MARK: Search

        // Something that is in one segment only.
        var places: [String: [Int]] = [:]
        for segment in segments { for word in meaningful(segment.text) where word.count > 6 { places[word, default: []].append(segment.id) } }
        // A search also finds words that only start with it.
        let single = places.filter { word, ids in ids.count == 1 && places.keys.filter { $0.hasPrefix(word) }.count == 1 }
        guard let (word, id) = single.sorted(by: { $0.key < $1.key }).first.map({ ($0.key, $0.value[0]) }) else {
            throw Failure("no word is there once")
        }
        try app.focusInMeetings(kAXTextFieldRole, "Search meetings")
        app.paste(word)
        try app.expectInMeetings("1 meeting")
        tap(Key(name: "Return", code: 36))
        try app.expectInMeetings("1 of 1 match")
        let match = (app.transcript.map(children) ?? []).first { texts(tree($0)).joined(separator: " ").lowercased().contains(word) }
        let at = match.flatMap { find($0) { string($0, kAXRoleAttribute) == kAXPopUpButtonRole } }
            .flatMap { string($0, kAXDescriptionAttribute) ?? string($0, kAXTitleAttribute) } ?? ""
        let place = segments.first { $0.id == id }!.start / 1000
        try check("the match is the segment at \(place) s: \(at)", abs(seconds(String(at.dropFirst(11))) - Double(place)) <= 1)
        // Only the lines that the search found have the word as a text of its own, which is the mark.
        let marked = (app.transcript.map(children) ?? []).filter { texts(tree($0)).contains { $0.lowercased() == word } }
        let hit = segments.first { $0.id == id }!
        try check("the one marked line is the segment", marked.count == 1 && texts(tree(marked[0])).joined().contains(hit.text))
        try picture("journey-search", rym, .normal)
        tap(escape)
        print("PASS a search finds the one segment with a word, at its time")

        // MARK: Summary

        try app.expectInMeetings("This can take some minutes.")
        let asked = Date()
        try app.clickInMeetings("Write Summary")
        try waitFor("the summary to begin") { app.meetingsSay.contains("RYM reads the transcript") }
        func version() throws -> [String: Any]? {
            let row = try saved.ask(meeting, "SELECT json FROM notes WHERE name = 'summary'").first
            let note = try row.map { try JSONSerialization.jsonObject(with: Data($0[0].utf8)) as? [String: Any] }
            return note??["current"] as? [String: Any]
        }
        try waitFor("the summary: \(app.meetingsSay.prefix(400))", timeout: 5400) {
            pump(2)
            return try version() != nil
        }
        print(String(format: "  the summary took %.0f s", Date().timeIntervalSince(asked)))
        watch.reportMemoryNow()
        func items(_ group: String) -> [AXUIElement] { app.inMeetings(kAXListRole, group).map(children) ?? [] }
        try waitFor("the summary in the window") { !items("Overview").isEmpty }
        for group in ["Overview", "Decisions", "Tasks"] {
            for item in items(group) { print("  \(group): \(texts(tree(item)).joined(separator: " "))") }
        }
        let written = try version()?["items"] as? [[String: Any]] ?? []
        let claims = written.compactMap { $0["claim"] as? [String: Any] }
        let sources = claims.flatMap { $0["sources"] as? [Int] ?? [] }
        let ids = Set(segments.map(\.id))
        try check("each of \(sources.count) sources is a segment", !sources.isEmpty && sources.allSatisfy(ids.contains))
        func name(_ link: AXUIElement) -> String {
            let names = [kAXTitleAttribute, kAXDescriptionAttribute].compactMap { string(link, $0) }
            return names.first { $0.hasPrefix("Go to ") } ?? ""
        }
        // The window shows the claims by their kind, each with the times of its own sources.
        let inWindow = ["overview", "decision", "task"].flatMap { kind in written.filter { $0["kind"] as? String == kind } }
        let shownItems = ["Overview", "Decisions", "Tasks"].flatMap(items)
        try check("the window has each claim", shownItems.count == inWindow.count)
        var followed = 0
        for (item, shown) in zip(inWindow, shownItems) {
            let claim = item["claim"] as? [String: Any] ?? [:]
            let own = (claim["sources"] as? [Int] ?? []).compactMap { id in segments.first { $0.id == id } }
            try check("the window has the text of the claim", texts(tree(shown)).contains(claim["text"] as? String ?? ""))
            let links = tree(shown).filter { string($0, kAXRoleAttribute) == kAXButtonRole && !name($0).isEmpty }
            let times = links.map { Int(seconds(String(name($0).split(separator: " ")[2]))) }
            try check("its links are its sources: \(times)", times == own.map { $0.start / 1000 })
            guard let link = links.first, let source = own.first, followed < 12 else { continue }
            let label = name(link)
            press(link)
            func target() -> AXUIElement? {
                (app.transcript.map(children) ?? []).first { row in
                    find(row) { attribute($0, kAXFocusedAttribute) as? Bool == true } != nil
                }
            }
            try waitFor("the line to have the keyboard, not \(app.focused)") { target() != nil }
            try check("it is the line of the source", texts(tree(target()!)).joined(separator: " ").contains(source.text))
            try app.clickInMeetings("Back to Summary")
            try waitFor("the link to have it again") { app.focused == label }
            followed += 1
        }
        try check("there are links", followed > 0)
        try picture("journey-summary", rym, .normal)
        print("PASS all \(sources.count) references of \(claims.count) claims are segments and links; \(followed) followed, each to its line")
        try app.clickInMeetings("Add Task")
        try waitFor("the new task to have the keyboard") { app.focused == "Task" }
        app.paste("Feed the walrus.")
        try app.clickInMeetings("Save")
        try waitFor("the task") { items("Tasks").contains { texts(tree($0)).joined().contains("walrus") } }

        // MARK: Export

        let plain = try app.exportInMeetings("Export Text…", "journey.txt")
        let markdown = try app.exportInMeetings("Export Markdown…", "journey.md")
        let summary = try app.exportInMeetings("Export Summary…", "summary.md")
        func lines(_ file: String) -> [String] { file.replacingOccurrences(of: "\\", with: "").components(separatedBy: "\n") }
        func stamp(_ second: Int) -> String {
            second < 3600 ? String(format: "%d:%02d", second / 60, second % 60)
                : String(format: "%d:%02d:%02d", second / 3600, second / 60 % 60, second % 60)
        }
        let rowsInOrder = try saved.ask(meeting, "SELECT start / 1000000000, text FROM segments ORDER BY start, id")
        for (name, file) in [("text", plain), ("Markdown", markdown)] {
            try check("the \(name) has the title and the name", file.contains("Journey") && file.contains("Benjamin"))
            // What nobody said is in parentheses, or in italics.
            let notes = lines(file).filter { $0.range(of: #"^\*?\[[0-9:]+\] \("#, options: .regularExpression) != nil }
            try check("the \(name) has the pause once: \(notes)", notes.filter { $0.contains("(Paused for ") }.count == 1)
            print("  what else the \(name) says is missing: \(notes.filter { !$0.contains("(Paused for ") })")
            let body = lines(file).filter { ($0.hasPrefix("[") || $0.hasPrefix("**[")) && !notes.contains($0) }
            try check("the \(name) has \(body.count) lines for \(rowsInOrder.count) segments", body.count == rowsInOrder.count)
            for (line, segment) in zip(body, rowsInOrder) {
                let text = segment[1].replacingOccurrences(of: "\\", with: "")
                let isRight = line.contains("[\(stamp(Int(segment[0])!))]") && line.contains(text)
                try check("the \(name) has each segment in its order, with its time: \(segment), \(line)", isRight)
            }
        }
        try check("the summary has the title and the task", summary.hasPrefix("# Journey\n") && summary.contains("walrus"))
        /// Only warnings may come after it.
        func summaryHas(_ line: String) -> Bool {
            lines(summary).contains {
                $0.hasPrefix(line)
                    && $0.dropFirst(line.count).range(of: #"^( \*\([^*]*\)\*)*$"#, options: .regularExpression) != nil
            }
        }
        for item in written {
            let claim = item["claim"] as? [String: Any] ?? [:]
            let text = (claim["text"] as? String ?? "").replacingOccurrences(of: "\\", with: "")
            func detail(_ name: String) -> String { (item[name] as? [String: Any])?["text"] as? String ?? "not specified" }
            let sources = (claim["sources"] as? [Int] ?? []).compactMap { id in segments.first { $0.id == id } }
            var times = sources.map { stamp($0.start / 1000) }
            times = times.enumerated().filter { $0.offset == 0 || times[$0.offset - 1] != $0.element }.map(\.element)
            let isTask = item["kind"] as? String == "task"
            let line = (isTask ? "- [ ] \(text) **Owner:** \(detail("owner")). **Due:** \(detail("due"))." : "- \(text)")
                + (times.isEmpty ? "" : " [\(times.joined(separator: ", "))]")
            try check("the summary has \(line)", summaryHas(line))
        }
        let added = "- [ ] Feed the walrus. **Owner:** not specified. **Due:** not specified."
        try check("the summary has the added task", summaryHas(added))
        print("PASS the text, the Markdown and the summary are exported: each segment with its time in its order, each claim with its times, owner and date")

        // MARK: Sharing

        let off = "RYM is not running, or sharing is off"
        let agent = try Agent(rym)
        defer { agent.stop() }
        func share(_ button: String) throws -> String {
            let count = try agent.shares().count
            try app.clickInMeetings(button)
            try app.expectInMeetings("Share this with agents?")
            try check("nothing is shared before the approval", try agent.shares().count == count)
            try app.clickInMeetings("Share")
            try waitFor("the share") { try agent.shares().count == count + 1 }
            return try agent.shares().last!["share_id"] as! String
        }
        func received(_ id: String) throws -> String {
            let passages = try agent.quoted(agent.readShare(id))?["passages"] as? [[String: Any]] ?? []
            return passages.compactMap { $0["text"] as? String }.joined()
        }
        func allowSharing() throws {
            try app.openSettings("Agents")
            try app.press("the switch") { app.inSettings(kAXCheckBoxRole, "Let agents read what you share") }
            try app.expect("Nothing is shared.")
            try agent.expect("Nothing is shared now", "once sharing is on")
            try app.openMeetings()
            try app.openMeeting("Journey")
        }
        try agent.expect(off, "at first")
        try allowSharing()
        try waitFor("the transcript") { rows().count > 3 }
        let line = find(rows()[0].element) { string($0, kAXRoleAttribute) == kAXButtonRole }!
        AXUIElementSetAttributeValue(line, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        pump(0.5)
        for _ in 0..<2 { tap(Key(name: "Down", code: 125), with: key("Left Shift").flags!) }
        try waitFor("3 lines to be selected") { app.inMeetings(kAXButtonRole, "Copy 3 Lines") != nil }
        let excerpt = try share("Share…")
        let lines = try received(excerpt)
        let inOrder = segments.sorted { $0.start < $1.start }
        try check("the client gets the 3 lines: \(lines)", inOrder.prefix(3).allSatisfy { lines.contains($0.text) })
        // A note is there only if it is about the time of these lines.
        let isNote = { (line: Substring) in line.range(of: #"^\[[0-9:]+\] \("#, options: .regularExpression) != nil }
        let all = lines.split(separator: "\n").filter { $0.hasPrefix("[") }
        let until = inOrder.prefix(3).map(\.end).max()! / 1000
        try check("and no other: \(lines)", all.filter { !isNote($0) }.count == 3)
        try check("its notes are those of the export, and not later: \(lines)", all.filter(isNote).allSatisfy {
            plain.components(separatedBy: "\n").contains(String($0)) && seconds(String($0.dropFirst().prefix { $0 != "]" })) <= Double(until)
        })
        let shared = try share("Share Summary…")
        try check("the client gets the summary that was exported", try received(shared) == summary)
        try picture("journey-sharing", rym, .normal)
        try app.openSettings("Agents")
        try app.expect("Agents can read 2 items now.")
        try app.click("Stop Sharing")
        try app.expect("Agents can read 1 item now.")
        try check("the lines are gone", try agent.readShare(excerpt).hasPrefix("This is not shared."))
        try check("the summary is not", try received(shared) == summary)
        print("PASS a client reads 3 lines and the summary, and no longer the lines once the user stopped that")

        // MARK: After the meeting, and killed in the middle of another one

        try dictate("after a meeting")
        try cancel("after a meeting")
        let sum = try saved.segments(meeting)
        try check("the meeting is as it was", sum == segments)
        try controls.choose("Start Meeting")
        try controls.expect("Recording a meeting")
        let second = saved.meetings[1]
        watch.follow(second)
        spoken.call.rewind()
        clock = []
        try play(until: max(50, spoken.length / 10))
        let length = Date().timeIntervalSince1970 - Double(second.lastPathComponent)! / 1000
        kill(rym.pid, SIGKILL)
        try waitFor("RYM to be gone") { kill(rym.pid, 0) != 0 && !hasMicrophone(rym.pid) }
        try check("nothing is shared after the crash", try agent.readShare(shared).hasPrefix(off))
        func samples() -> [Data] {
            ["microphone", "system"].map { (try? Data(contentsOf: second.appending(path: "\($0).pcm"))) ?? Data() }
        }
        let (left, recorded) = (try saved.segments(second), samples())
        let onDisk = recorded.map { Double($0.count) / 32_000 }
        print(String(format: "  kill -9 after %.1f s, with %.1f s of the microphone and %.1f s of the system audio on the disk, and %d segments",
            length, onDisk[0], onDisk[1], left.count))
        try check("at most 2 s are lost on each track", onDisk.allSatisfy { abs(length - $0) < 2 })
        logs += rym.log
        try rym.start()
        watch.start(rym.pid)
        try agent.expect(off, "after a new start")
        try app.expectInMeetings("RYM closed during the recording.")
        try app.clickInMeetings("Finish Transcript")
        try waitFor("the transcript", timeout: 3600) {
            pump(1)
            return try saved.state(second) == "done"
        }
        let after = try saved.segments(second)
        try check("the segments from before are the same", Array(after.prefix(left.count)) == left)
        try check("the sound of both tracks is the same", samples() == recorded)
        // What was said just before the end is there, and RYM had not written it yet.
        let (stop, start) = (clock.last!.to, clock.last!.from)
        let end = stop.second - 2.5
        for track in ["microphone", "system"] {
            let own = spoken.lines.filter { $0.here == (track == "microphone") && $0.end < end && $0.words.count >= 3 }
            guard let line = own.last else { throw Failure("nobody spoke") }
            let at = start.time + line.start - start.second - Double(second.lastPathComponent)! / 1000
            func words(_ segments: [Saved.Segment]) -> Set<String> {
                let near = segments.filter { $0.track == track && Double($0.end) / 1000 > at - 2 && Double($0.start) / 1000 < at + line.end - line.start + 2 }
                return near.reduce(into: Set<String>()) { $0.formUnion(meaningful($1.text)) }.intersection(line.words)
            }
            let (before, found) = (words(left), words(after))
            print(String(format: "  the last long line of %@ ended %.1f s before the sound stopped: %d of %d words, %d of them before the kill", track, stop.second - line.end, found.count, line.words.count, before.count))
            try check("\(track) has its last line", found.count * 2 >= line.words.count)
        }
        try check("the recovery wrote more text", after.count > left.count)
        try checkWhole(saved, second)
        try check("the first meeting is as it was", try saved.segments(meeting) == segments)
        print("PASS after kill -9, \(after.count) segments, none twice, and the other meeting is untouched")

        // MARK: What is left

        try allowSharing()
        try check("the old share did not come back", try agent.readShare(shared).hasPrefix("This is not shared."))
        let last = try share("Share Summary…")
        try app.clickInMeetings("Delete Audio…")
        try app.answer("Delete Audio", to: "Delete the audio?")
        try waitFor("the sound of both tracks to go") {
            !(try files.contentsOfDirectory(atPath: meeting.path)).contains { $0.hasSuffix(".pcm") }
        }
        try check("the text stays", try saved.segments(meeting) == segments)
        try check("the files have \(word)", saved.filesHave(word))
        for left in [1, 0] {
            try app.press("a meeting") { app.meetingList.first }
            try app.clickInMeetings("Delete…")
            try app.answer("Delete Meeting", to: "Delete the meeting?")
            try waitFor("\(left) meetings") { saved.meetings.count == left }
            let answer = try agent.readShare(last)
            try check("the share ends with its meeting: \(answer)", answer.hasPrefix("This is not shared.") == (left == 0))
        }
        print("PASS sharing is off after a crash and a new start, and deleting a meeting ends its share")
        try agent.finish()
        // The log of the first start is gone with the second one.
        let log = (logs + rym.log).lowercased()
        try rym.quit()
        watch.stop()
        var traces = try contents(of: rym.folder, except: ["hidden.wav"])
        for place in ["Caches", "WebKit", "HTTPStorages", "Logs"] {
            let folder = URL.libraryDirectory.appending(path: "\(place)/io.github.odumpling.rym")
            if files.fileExists(atPath: folder.path) { traces += try contents(of: folder) }
        }
        traces = traces.lowercased()
        for word in [word, "benjamin", "walrus", secret, "journey"] + fixture.sorted().prefix(3) {
            try check("\(word) is in no file and no log", !traces.contains(word) && !log.contains(word))
        }
        print("PASS the sound and the meetings are deleted, and no file or log of RYM has any of the words looked for")
        sayNetwork()
        try check("no look failed or saw a socket: \(watch.connections)", watch.connections.isEmpty && watch.looks > 50)
        print("PASS in \(watch.looks) looks, one due every 2 s, no process of RYM had an internet socket")
        isDone = true
    }
}

private func spelled(_ text: String) -> [String] {
    text.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)
}

/// No segment and no number is there twice, no part is missing, and no two of a track are from the same time.
private func checkWhole(_ saved: Saved, _ meeting: URL) throws {
    let segments = try saved.segments(meeting)
    try check("there is text", !segments.isEmpty)
    try check("no number is there twice", Set(segments.map(\.id)).count == segments.count)
    for track in ["microphone", "system"] {
        let own = segments.filter { $0.track == track }.sorted { ($0.start, $0.id) < ($1.start, $1.id) }
        for (one, next) in zip(own, own.dropFirst()) {
            try check("no two segments of \(track) are from the same time: \(one), \(next)", one.end <= next.start)
            // Whisper can write a sentence again, in no time. What is said twice takes its time twice.
            let (before, again) = (spelled(one.text), spelled(next.text))
            let isRepeat = !again.isEmpty && next.end - next.start < again.count * 100 && before.suffix(again.count) == again[...]
            try check("no segment of \(track) repeats the one before it: \(one), \(next)", !isRepeat)
        }
        let row = try saved.ask(meeting, "SELECT passed, samples FROM tracks WHERE track = '\(track)'")[0]
        let bytes = try FileManager.default.attributesOfItem(
            atPath: meeting.appending(path: "\(track).pcm").path)[.size] as! Int
        try check("all of \(track) is read: \(row), \(bytes)", row[0] == row[1] && Int(row[0])! * 2 == bytes)
    }
    try check("nothing is missing", try saved.ask(meeting, "SELECT count(*) FROM missing")[0][0] == "0")
}
