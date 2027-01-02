import AppKit
import CoreAudio

func audio<T>(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector, _ value: T) -> T? {
    var address = AudioObjectPropertyAddress(
        mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain)
    var (value, size) = (value, UInt32(MemoryLayout<T>.size))
    let status = withUnsafeMutablePointer(to: &value) {
        AudioObjectGetPropertyData(object, &address, 0, nil, &size, $0)
    }
    return status == noErr ? value : nil
}

/// Whether Core Audio has a running input for this process.
func hasMicrophone(_ pid: pid_t) -> Bool {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyTranslatePIDToProcessObject,
        mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
    var (pid, process, size) = (pid, AudioObjectID(0), UInt32(MemoryLayout<AudioObjectID>.size))
    let status = AudioObjectGetPropertyData(
        AudioObjectID(kAudioObjectSystemObject), &address, UInt32(MemoryLayout<pid_t>.size), &pid,
        &size, &process)
    guard status == noErr, process != kAudioObjectUnknown else { return false }
    return audio(process, kAudioProcessPropertyIsRunningInput, UInt32(0)) == 1
}

/// Whether any app has the default input running, as the orange dot in the menu bar shows.
func isInputInUse() -> Bool {
    let system = AudioObjectID(kAudioObjectSystemObject)
    let input = audio(system, kAudioHardwarePropertyDefaultInputDevice, AudioObjectID(0)) ?? 0
    return audio(input, kAudioDevicePropertyDeviceIsRunningSomewhere, UInt32(0)) == 1
}

/// How many event taps this process has. RYM has one while it listens for its shortcuts.
func eventTaps(_ pid: pid_t) -> Int {
    var count: UInt32 = 0
    CGGetEventTapList(0, nil, &count)
    var taps = [CGEventTapInformation](repeating: .init(), count: Int(count) + 8)
    CGGetEventTapList(UInt32(taps.count), &taps, &count)
    return taps.prefix(Int(count)).filter { $0.tappingProcess == pid }.count
}

/// Quits RYM while it records with the real microphone, and asks macOS what it still holds.
func testQuit() throws {
    let page = Page("quit page")
    defer { page.window.close() }
    try check("no other app uses the microphone", !isInputInUse())
    for host in RYM.Host.allCases {
        let rym = try RYM(host, hears: nil)
        defer { rym.stop() }
        try rym.start()
        let pid = rym.pid
        try check("\(host) listens to the keyboard", eventTaps(pid) > 0)
        try check("\(host) leaves the microphone off while it waits", !hasMicrophone(pid) && !isInputInUse())
        try page.focus()
        try hold(in: page) {
            try waitFor("\(host) to record") { hasMicrophone(pid) && isInputInUse() }
            try rym.quit()
        }
        try check("no event tap is left", eventTaps(pid) == 0)
        try waitFor("the microphone to be off", timeout: 2) { !hasMicrophone(pid) && !isInputInUse() }
        try check("nothing was pasted", page.text.string == "")
        print("PASS the \(host) quits during a recording: no event tap, microphone off, no text")
    }
}
