import AppKit
import ApplicationServices
import Carbon

signal(SIGINT, SIG_IGN)  // Finish within the timeouts so that everything is put back.
signal(SIGHUP, SIG_IGN)
setvbuf(stdout, nil, _IOLBF, 0)

let wav = URL(filePath: "tests/fixtures/meeting.wav")
let expected = try String(contentsOfFile: "tests/fixtures/meeting.txt", encoding: .utf8)
    .trimmingCharacters(in: .newlines)
let rounds = Int(ProcessInfo.processInfo.environment["RYM_ROUNDS"] ?? "") ?? 10
let tests: KeyValuePairs = [
    "textedit-cli": { try testTextEdit(.cli, wav, expected) },
    "textedit-app": { try testTextEdit(.app, wav, expected) },
    "overlay": { try testOverlay(wav, expected) },
    "starting": { try testStarting(wav, expected) },
    "preview": { try testPreview(wav, expected, rounds: rounds) },
    "shortcuts": { try testShortcuts() },
    "menu": { try testMenu(wav, expected) },
    "modes": { try testModes(wav, expected) },
    "formatting": { try testFormatting(wav, expected) },
    "apps": { try testApps(wav, expected) },
    "context": { try testContext(wav, expected) },
    "cloud": { try testCloud(wav, expected) },
    "history": { try testHistory(wav, expected) },
    "vocabulary": { try testVocabulary(wav, expected) },
    "language-model": { try testLanguageModel() },
    "paths": { try testPaths(wav, expected) },
    "models": { try testModels(wav, expected) },
    "meeting": { try testMeeting(wav, expected) },
    "saved-meetings": { try testSavedMeetings(wav, expected) },
    "speakers": { try testSpeakers(wav) },
    "review": { try testReview(wav, expected) },
    "summary": { try testSummary() },
    "written-summary": { try testWrittenSummary() },
    "sharing": { try testSharing() },
    "journey": { try testJourney(wav, expected) },
    "full-disk": { try testFullDisk(wav) },
    "together": { try testTogether(wav, expected) },
    "quit": { try testQuit() },
    "first-launch": { try measureFirstLaunch(wav) },
    "timings": {
        try measure(wav, expected, rounds: rounds)
        try measureFormatting(wav, expected, rounds: rounds)
    },
]
let names = CommandLine.arguments.dropFirst()
guard names.allSatisfy(tests.map(\.key).contains) else {
    print("tests: \(tests.map(\.key).joined(separator: " "))")
    exit(2)
}
guard rounds > 0 else {
    print("RYM_ROUNDS must be at least 1")
    exit(2)
}
guard AXIsProcessTrusted() else {
    print("FAIL needs Accessibility permission")
    exit(1)
}

app.setActivationPolicy(.regular)
addPasteMenu()
app.finishLaunching()
watchForOtherKeys()
let previousApp = NSWorkspace.shared.frontmostApplication
let clipboard = readClipboard()
let layout = TISCopyCurrentKeyboardInputSource().takeRetainedValue()

var failed = false
for (name, run) in tests where names.isEmpty || names.contains(name) {
    print("== \(name)")
    RYM.logs = ""
    otherKeys = 0
    withheld = 0
    do {
        try run()
    } catch {
        failed = true
        print(RYM.logs)
        print("FAIL \(name): \(error); keys from elsewhere: \(otherKeys), withheld: \(withheld)")
    }
    releaseEveryKey()
    // Fn can also change it.
    TISSelectInputSource(layout)
    writeClipboard(clipboard)
}
for leftover in leftovers { print("FAIL cleanup: \(leftover)") }
pump(0.1)
previousApp?.activate()
exit(failed || !leftovers.isEmpty ? 1 : 0)
