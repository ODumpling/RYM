import AppKit
import ApplicationServices

/// Creates modes in Settings, switches them in the menu bar and in Settings, and looks for them after
/// a restart. With `RYM_SCREENSHOTS`, takes pictures of the Settings window.
func testModes(_ wav: URL, _ expected: String) throws {
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    let app = App(rym)
    let page = Page("modes page")
    defer { page.window.close() }

    /// The menu item with the default mode, and then one for each mode.
    func items() -> [AXUIElement] {
        let active = app.menu().flatMap { find($0) { title($0).hasPrefix("Default Mode: ") } }
        return active.map { tree($0).filter { string($0, kAXRoleAttribute) == kAXMenuItemRole } } ?? []
    }
    func expect(_ active: String, _ names: [String], _ when: String) throws {
        var shown: [String] = []
        let expected = ["Default Mode: \(active)"] + names.map { $0 == active ? "✓ \($0)" : $0 }
        try waitFor("the menu to say \(expected) \(when), not \(shown)") {
            try app.openMenu()
            shown = items().map {
                (string($0, kAXMenuItemMarkCharAttribute) == nil ? "" : "✓ ") + title($0)
            }
            app.menu().map { _ = AXUIElementPerformAction($0, kAXCancelAction as CFString) }
            // macOS goes on listing the items of a closed menu.
            pump(0.3)
            return shown == expected
        }
    }
    func restart() throws {
        try rym.quit()
        try rym.start()
    }
    func dictate() throws {
        try page.focus()
        let before = page.text.string
        try hold(in: page) { pump(0.4) }
        try waitFor("the plain transcript") { page.text.string == before + expected }
    }

    try rym.start()
    try expect("Plain", ["Plain", "Clean"], "at first")
    try app.openPage("Dictate")
    try app.click("New Mode")
    try app.fill(kAXTextFieldRole, "Name", "Q&A email")
    try app.fill(kAXTextAreaRole, "Instructions", "Write a short, friendly email.")
    try app.click("Add Example")
    try app.fill(kAXTextAreaRole, "You say", "tell bob the meeting moved to three")
    try app.fill(kAXTextAreaRole, "RYM writes", "Hi Bob,\n\nThe meeting is now at 3 pm.")
    try app.inSettings(kAXTextAreaRole, "RYM writes").map { field in
        AXUIElementPerformAction(field, "AXScrollToVisible" as CFString)
        try picture("modes-editor", rym, .normal)
    }
    func source(_ name: String) throws -> AXUIElement {
        guard let box = app.inSettings(kAXCheckBoxRole, name) else { throw Failure("no switch \(name)") }
        return box
    }
    for name in ["Selected text", "Clipboard"] {
        try check("\(name) is off at first", attribute(source(name), kAXValueAttribute) as? Int == 0)
    }
    try press(source("Selected text"))
    try waitFor("the switch to be on") {
        try attribute(source("Selected text"), kAXValueAttribute) as? Int == 1
    }
    try AXUIElementPerformAction(source("Clipboard"), "AXScrollToVisible" as CFString)
    try picture("modes-context", rym, .normal)
    try check("a new mode has no language model without one", app.inSettings(kAXPopUpButtonRole, "Language model")
        .map { string($0, kAXValueAttribute) } == "None")
    try app.click("Save")
    try waitFor("the switch to be saved") {
        let file = try? Data(contentsOf: rym.folder.appending(path: "settings/modes.json"))
        let saved = try file.map { try JSONSerialization.jsonObject(with: $0) } as? [String: Any]
        let mode = (saved?["custom"] as? [[String: Any]])?.first
        return mode?["context"] as? [String: String] == ["selected_text": "local", "clipboard": "off"]
    }
    try expect("Plain", ["Plain", "Clean", "Q&A email"], "after creating one")
    try app.click("Duplicate")
    try expect("Plain", ["Plain", "Clean", "Q&A email", "Q&A email Copy"], "after duplicating it")

    try app.openMenu()
    try app.press("Q&A email in the menu") { items().first { title($0) == "Q&A email" } }
    let names = ["Plain", "Clean", "Q&A email", "Q&A email Copy"]
    try expect("Q&A email", names, "after switching in the menu")
    try waitFor("Settings to show the switch") {
        app.inSettings(kAXRadioButtonRole, "Q&A email")
            .map { attribute($0, kAXValueAttribute) as? Int == 1 } ?? false
    }
    try app.inSettings(kAXRadioButtonRole, "Q&A email Copy").map { choice in
        AXUIElementPerformAction(choice, "AXScrollToVisible" as CFString)
        try picture("modes", rym, .normal)
    }
    try dictate()
    try restart()
    try expect("Q&A email", names, "after a restart")
    try dictate()
    print("PASS created, duplicated and switched; the mode is there after a restart and pastes the plain transcript")

    try app.openPage("Dictate")
    try app.click("Edit")
    try app.fill(kAXTextFieldRole, "Name", "plain")
    try app.click("Save")
    try waitFor("the reason") {
        app.window.map { texts(tree($0)).contains("Another mode is named plain. Choose another name.") } ?? false
    }
    try app.fill(kAXTextFieldRole, "Name", "Letter")
    try app.click("Save")
    try expect("Letter", ["Plain", "Clean", "Letter", "Q&A email Copy"], "after renaming it")
    print("PASS a taken name is refused; the active mode stays active under its new name")

    try app.click("Delete…")
    try app.click("Cancel")
    try expect("Letter", ["Plain", "Clean", "Letter", "Q&A email Copy"], "after a cancelled delete")
    try app.click("Delete…")
    try app.click("Delete Mode")
    try expect("Plain", ["Plain", "Clean", "Q&A email Copy"], "after deleting the active mode")
    try restart()
    try expect("Plain", ["Plain", "Clean", "Q&A email Copy"], "after that and a restart")
    try dictate()
    print("PASS deleting the active mode returns to Plain, also after a restart")
    try rym.quit()
}
