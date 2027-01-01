import AppKit
import ApplicationServices

/// The window with the saved meetings, as a screen reader uses it.
extension App {
    var meetings: AXUIElement? { windows(element).first { isNamed("RYM Meetings", $0) } }

    /// The lines of the transcript. Each question to one of its elements takes time, and there are many.
    var transcript: AXUIElement? {
        meetings.flatMap {
            find($0) { string($0, kAXRoleAttribute) == kAXListRole && isNamed("Transcript", $0) }
        }
    }

    var meetingList: [AXUIElement] {
        let list = meetings.flatMap {
            find($0) { string($0, kAXRoleAttribute) == kAXListRole && isNamed("Meetings, newest first", $0) }
        }
        return (list.map(children) ?? []).compactMap { item in
            find(item) { string($0, kAXRoleAttribute) == kAXButtonRole }
        }
    }

    func openMeetings() throws {
        try openMenu()
        try press("Meetings… in the menu") { menu().flatMap { find($0) { title($0) == "Meetings…" } } }
        try waitFor("the window with the meetings") { hasKeyboard("RYM Meetings") }
    }

    /// Everything but the transcript.
    private func parts(_ element: AXUIElement) -> [AXUIElement] {
        if string(element, kAXRoleAttribute) == kAXListRole, isNamed("Transcript", element) { return [] }
        return [element] + children(element).flatMap(parts)
    }

    func inMeetings(_ role: String, _ name: String) -> AXUIElement? {
        meetings.flatMap { parts($0).first { string($0, kAXRoleAttribute) == role && isNamed(name, $0) } }
    }

    func clickInMeetings(_ name: String) throws {
        try press("\(name) in Meetings") { inMeetings(kAXButtonRole, name) }
    }

    /// WebKit gives a sentence in several parts, with their spaces.
    var meetingsSay: String {
        let all = meetings.map { texts(parts($0)) } ?? []
        return all.joined(separator: " ").split(separator: " ").joined(separator: " ")
    }

    func expectInMeetings(_ text: String, timeout: Double = 10) throws {
        try waitFor("Meetings to say \(text), not \(meetingsSay)", timeout: timeout) { meetingsSay.contains(text) }
    }

    /// The meeting in the list whose title, date or state has this text. All of it is the title of a button.
    func listed(_ text: String) -> AXUIElement? { meetingList.first { title($0).contains(text) } }

    func openMeeting(_ text: String) throws {
        try press("the meeting \(text)") { listed(text) }
    }

    /// Gives the keyboard to an element of the window.
    func focusInMeetings(_ role: String, _ name: String) throws {
        try waitFor("the focus in \(name)") {
            guard let field = inMeetings(role, name) else { return false }
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            pump(0.05)
            return isInFront && attribute(field, kAXFocusedAttribute) as? Bool == true
        }
    }

    func fillInMeetings(_ name: String, _ text: String) throws {
        try focusInMeetings(kAXTextFieldRole, name)
        paste(text)
        tap(Key(name: "Return", code: 36))
    }

    /// Saves a file in the folder of RYM, and returns its text.
    func exportInMeetings(_ button: String, _ name: String) throws -> String {
        let command = key("Left Command").flags!
        let enter = Key(name: "Return", code: 36)
        try clickInMeetings(button)
        try waitFor("the dialog to save") {
            meetings.map { children($0).contains { string($0, kAXRoleAttribute) == kAXSheetRole } } == true
        }
        pump(0.5)
        // Opens the field for a path.
        tap(Key(name: "G", code: 5), with: command | shift.flags!)
        pump(0.7)
        let file = rym.folder.appending(path: name)
        paste(file.path)
        pump(0.3)
        tap(enter)
        pump(0.7)
        tap(enter)
        try waitFor("the file \(name)") { FileManager.default.fileExists(atPath: file.path) }
        try expectInMeetings("Exported")
        // The user's own copy, which must not count as one that RYM left behind.
        defer { try? FileManager.default.removeItem(at: file) }
        return try String(contentsOf: file, encoding: .utf8)
    }

    /// The name of what has the keyboard.
    var focused: String {
        guard let focus = attribute(element, kAXFocusedUIElementAttribute).map({ $0 as! AXUIElement }) else {
            return ""
        }
        let names = [kAXTitleAttribute, kAXDescriptionAttribute].compactMap { string(focus, $0) }
        return names.first { !$0.isEmpty } ?? ""
    }
}
