import AppKit
import ApplicationServices
import Network

/// Stands in for the publisher of the models on this Mac.
final class Publisher {
    enum Answer {
        /// The first bytes of a file of this size, then nothing.
        case stalls(size: Int)
        case refuses
        /// This file, in place of what RYM asked for.
        case sends(Data)
    }

    private let listener = try! NWListener(using: .tcp, on: .any)
    private let queue = DispatchQueue(label: "publisher")
    private var answer = Answer.refuses
    private var kept: [String] = []

    /// The paths that RYM asked for.
    var requests: [String] { queue.sync { kept } }
    func next(_ answer: Answer) { queue.sync { self.answer = answer } }

    func start() throws -> URL {
        listener.newConnectionHandler = { [weak self] connection in
            guard let self else { return }
            connection.start(queue: self.queue)
            connection.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { data, _, _, _ in
                let request = String(decoding: data ?? Data(), as: UTF8.self)
                self.kept.append(request.split(separator: " ").dropFirst().first.map(String.init) ?? "")
                self.reply(on: connection)
            }
        }
        listener.start(queue: queue)
        try waitFor("the publisher to listen") { (listener.port?.rawValue ?? 0) != 0 }
        return URL(string: "http://127.0.0.1:\(listener.port!.rawValue)")!
    }

    func stop() { listener.cancel() }

    private func reply(on connection: NWConnection) {
        func head(_ status: Int, _ length: Int) -> Data {
            Data("HTTP/1.1 \(status) X\r\nConnection: close\r\nContent-Length: \(length)\r\n\r\n".utf8)
        }
        let close = NWConnection.SendCompletion.contentProcessed { _ in connection.cancel() }
        switch answer {
        case .refuses: connection.send(content: head(404, 0), completion: close)
        case .stalls(let size):
            let start = head(200, size) + Data(count: 50_000_000)
            connection.send(content: start, completion: .contentProcessed { _ in })
        case .sends(let file):
            connection.send(content: head(200, file.count), completion: .contentProcessed { _ in })
            connection.send(content: file, completion: close)
        }
    }
}

/// The memory of a process, as Activity Monitor shows it.
func memory(_ pid: pid_t) -> UInt64 {
    var usage = rusage_info_v4()
    _ = withUnsafeMutablePointer(to: &usage) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
            proc_pid_rusage(pid, RUSAGE_INFO_V4, $0)
        }
    }
    return usage.ri_phys_footprint
}

/// Marks a file as RYM does it with its downloads.
private func pretendDownload(_ file: URL, _ sha256: String) throws {
    let result = setxattr(file.path, "io.github.odumpling.rym.download", sha256, sha256.utf8.count, 0, 0)
    try check("the file has the mark", result == 0)
}

/// Switches, unloads and removes models in Settings, also during a take, and downloads one from a server
/// on this Mac that fails. All files are copies. Needs the default model.
func testModels(_ wav: URL, _ expected: String) throws {
    let offline = ProcessInfo.processInfo.environment["RYM_OFFLINE"] == "1"
    let files = FileManager.default
    let publisher = Publisher()
    let url = try publisher.start()
    defer { publisher.stop() }
    let page = Page("models page")
    defer { page.window.close() }
    let rym = try RYM(.app, hears: wav)
    defer { rym.stop() }
    rym.publisher = url

    // A folder for models of its own, because this deletes some. A copy on the same disk takes no space.
    let installed = ProcessInfo.processInfo.environment["RYM_SPEECH_MODEL"].map { URL(filePath: $0) }
        ?? URL.applicationSupportDirectory.appending(path: "rym/models/ggml-large-v3-turbo-q5_0.bin")
    let folder = rym.folder.appending(path: "models")
    try files.removeItem(at: folder)
    try files.createDirectory(at: folder.appending(path: "downloads"), withIntermediateDirectories: true)
    let standard = folder.appending(path: "ggml-large-v3-turbo-q5_0.bin")
    try files.copyItem(at: installed.resolvingSymlinksInPath(), to: standard)
    /// The user's own files: one in the folder of RYM, and a link to one elsewhere.
    let inside = folder.appending(path: "mine.bin")
    let target = rym.folder.appending(path: "elsewhere.bin"), link = rym.folder.appending(path: "link.bin")
    try files.copyItem(at: standard, to: inside)
    try files.copyItem(at: standard, to: target)
    try files.createSymbolicLink(at: link, withDestinationURL: target)
    /// A download that another program wrote to: only its content is wrong. It takes no space.
    let gemma = folder.appending(path: "downloads/gemma-4-E2B_q4_0-it.gguf")
    try Data("GGUF".utf8).write(to: gemma)
    try FileHandle(forWritingTo: gemma).truncate(atOffset: 3_349_516_256)
    try pretendDownload(gemma, "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634")
    let letters = rym.folder.appending(path: "letters.gguf")
    try Data("not a model".utf8).write(to: letters)

    func settings(_ name: String) -> URL { rym.folder.appending(path: "settings/\(name).json") }
    // As a RYM without a library left them.
    try JSONEncoder().encode(["path": inside.path]).write(to: settings("model"))
    try JSONEncoder().encode(["path": letters.path]).write(to: settings("language-model"))
    let mode: [String: Any] = [
        "id": "1", "name": "Email", "prompt": "", "examples": [], "model": "local",
        "context": ["selected_text": "off", "clipboard": "off"],
    ]
    try JSONSerialization.data(withJSONObject: ["selected": "plain", "custom": [mode]]).write(to: settings("modes"))
    func chosen(_ name: String) -> String? {
        let file = try? JSONSerialization.jsonObject(with: Data(contentsOf: settings(name))) as? [String: Any]
        return file?["path"] as? String
    }

    let app = App(rym)
    let whisper = "Whisper large-v3-turbo"
    func says(_ model: String) -> String {
        app.model(model).map { texts(tree($0)).joined(separator: "\n") } ?? "nothing"
    }
    func expect(_ model: String, _ text: String, timeout: Double = 60) throws {
        try waitFor("\(model) to say \(text), not \(says(model))", timeout: timeout) { says(model).contains(text) }
    }
    func button(_ label: String, of model: String) -> AXUIElement? {
        app.modelButton(label, of: model)
    }
    func click(_ label: String, of model: String) throws {
        try app.press("\(label) of \(model)") { button(label, of: model) }
    }
    func dictate(_ during: () throws -> Void = {}) throws {
        try page.focus()
        page.text.string = ""
        try hold(in: page) {
            pump(0.4)
            try during()
        }
        try waitFor("the text, not \(page.text.string)", timeout: 90) { page.text.string == expected }
    }
    func shot(_ name: String, _ model: String) throws {
        app.row(model).map { _ = AXUIElementPerformAction($0, "AXScrollToVisible" as CFString) }
        pump(0.3)
        try picture(name, rym, .normal)
    }

    // MARK: What is there

    try rym.start()
    try app.openLibrary()
    try expect("mine.bin", "your own file · works with RYM")
    try expect("mine.bin", "In use. Loaded.")
    // Also the real model, if RYM did not download it.
    try expect(whisper, "your own file · works with RYM")
    try check("RYM does not offer to delete it", button("Remove…", of: whisper) == nil)
    try expect("letters.gguf", "RYM cannot use letters.gguf: the file is not a GGUF model.")
    try expect("Gemma 4 E2B", "3.35 GB · downloaded by RYM · does not work with RYM")
    try shot("models", whisper)
    try shot("models-formatting", "Gemma 4 E2B")
    try dictate()
    print("PASS an earlier choice is still in use, and each file shows its size, owner, use and defect")

    // MARK: Switching

    try dictate { try click("Use", of: whisper) }
    try expect(whisper, "In use. Loaded.")
    try expect("mine.bin", "your own file")
    try check("the default is the choice", chosen("model") == nil)
    // Two takes, so that the switch comes while one is transcribed and one waits.
    try page.focus()
    page.text.string = ""
    for _ in 0..<2 { try hold(in: page) { pump(0.4) } }
    try click("Use", of: "mine.bin")
    try waitFor("both texts, not \(page.text.string)", timeout: 120) {
        page.text.string.components(separatedBy: expected).count == 3
    }
    try expect("mine.bin", "In use. Loaded.")
    print("PASS a switch during a recording and during a transcription loses no take, and the old model stays in the list")

    // MARK: Unloading

    let before = memory(rym.pid)
    try dictate {
        try click("Unload", of: "mine.bin")
        try expect("mine.bin", "Not loaded")
    }
    try expect("mine.bin", "In use. Loaded.")
    try click("Unload", of: "mine.bin")
    try expect("mine.bin", "Not loaded")
    let after = memory(rym.pid)
    print("memory: \(before / 1_000_000) MB loaded, \(after / 1_000_000) MB unloaded")
    try check("unloading frees memory", after + 50_000_000 < before)
    try shot("models-unloaded", "mine.bin")
    try dictate()
    try expect("mine.bin", "In use. Loaded.")
    print("PASS unloading frees the memory, and the next take loads the model again")

    // MARK: Removing

    try click("Remove…", of: "mine.bin")
    try expect("mine.bin", "Use another speech model before you remove this one.")
    try click("Use", of: whisper)
    try expect(whisper, "In use. Loaded.")
    try click("Remove…", of: "mine.bin")
    try waitFor("the question") { app.dialog.contains { $0.contains("The file stays at") } }
    try app.click("Cancel")
    try expect("mine.bin", "your own file")
    try click("Remove…", of: "mine.bin")
    try app.click("Remove")
    try waitFor("the row to go") { app.row("mine.bin") == nil }
    try check("the user's file in RYM's folder stays", files.contentsEqual(atPath: inside.path, andPath: standard.path))

    try JSONEncoder().encode(["path": link.path]).write(to: settings("model"))
    try rym.quit()
    try rym.start()
    try app.openLibrary()
    try expect("link.bin", "In use. Loaded.")
    try click("Use", of: whisper)
    try expect(whisper, "In use. Loaded.")
    try click("Remove…", of: "link.bin")
    try app.click("Remove")
    try waitFor("the row to go") { app.row("link.bin") == nil }
    try check("the link stays", (try? files.destinationOfSymbolicLink(atPath: link.path)) == target.path)
    try check("its target stays", files.contentsEqual(atPath: target.path, andPath: standard.path))

    try click("Remove…", of: "letters.gguf")
    try waitFor("the warning") {
        app.dialog.contains { $0.contains("The mode needs it") && $0.hasSuffix("choose another model: Email.") }
    }
    try picture("models-remove", rym, .normal)
    try app.click("Remove")
    try waitFor("the row to go") { app.row("letters.gguf") == nil }
    try check("the file stays", files.fileExists(atPath: letters.path))
    try check("no language model is the choice", chosen("language-model") == nil)

    try click("Remove…", of: "Gemma 4 E2B")
    try waitFor("the question") { app.dialog.contains { $0.contains("which frees 3.35 GB") } }
    try app.click("Remove")
    // It reads the whole file first.
    try waitFor("the refusal", timeout: 60) {
        app.dialog.contains { $0.contains("not the one that RYM downloaded") }
    }
    try app.click("OK")
    try check("a file that is not the download stays", files.fileExists(atPath: gemma.path))
    try files.removeItem(at: gemma)
    try dictate()
    print("PASS a file of the user stays, also in RYM's folder, behind a link, or in place of a download")

    // MARK: What a mode needs

    try app.openPage("Dictate")
    try app.click("Edit")
    try waitFor("what the mode needs") {
        app.row("Edit Email").map { texts(tree($0)).joined() }?.contains("3.35 GB, from huggingface.co/google/") ?? false
    }
    try shot("models-required", "Edit Email")
    try app.click("Cancel")
    try app.openLibrary()
    print("PASS a mode for a model on this Mac shows the download that it needs")

    // MARK: Downloads

    if offline {
        try click("Download", of: "Gemma 4 E2B")
        try expect("Gemma 4 E2B", "The download failed: ")
        try dictate()
        return print("PASS without a network, the installed models work, and a download says that it failed")
    }
    let partial = URL(filePath: standard.path + ".part")
    let size = 574_041_195
    guard try files.attributesOfItem(atPath: standard.path)[.size] as? Int != size else {
        // The published model, so this can download it.
        try rym.quit()
        try JSONEncoder().encode(["path": target.path]).write(to: settings("model"))
        try files.removeItem(at: standard)
        try rym.start()
        try app.openLibrary()
        try expect("elsewhere.bin", "In use. Loaded.")
        publisher.next(.sends(try Data(contentsOf: installed, options: .mappedIfSafe)))
        try click("Download", of: whisper)
        try expect(whisper, "574 MB · downloaded by RYM · works with RYM")
        try check("the download is complete", files.contentsEqual(atPath: standard.path, andPath: target.path))
        try expect("elsewhere.bin", "In use. Loaded.")
        try click("Use", of: whisper)
        try expect(whisper, "In use. Loaded.")
        try dictate()
        // In use through a link of the user.
        let alias = rym.folder.appending(path: "alias.bin")
        try files.createSymbolicLink(at: alias, withDestinationURL: standard)
        try JSONEncoder().encode(["path": alias.path]).write(to: settings("model"))
        try rym.quit()
        try rym.start()
        try app.openLibrary()
        try expect("alias.bin", "In use. Loaded.")
        try click("Remove…", of: whisper)
        try expect(whisper, "Use another speech model before you remove this one.")
        try click("Use", of: "elsewhere.bin")
        try expect("elsewhere.bin", "In use. Loaded.")
        try click("Remove…", of: whisper)
        try waitFor("the question") { app.dialog.contains { $0.contains("which frees 574 MB") } }
        try app.click("Remove")
        try waitFor("the download to go") { !files.fileExists(atPath: standard.path) }
        try check("the user's files stay", files.contentsEqual(atPath: inside.path, andPath: target.path))
        return print("PASS a download is used only when the user says so, and Remove deletes it")
    }
    let old = try Data(contentsOf: standard, options: .mappedIfSafe)
    func unchanged(_ when: String) throws {
        try check("the old file stays \(when)", try Data(contentsOf: standard, options: .mappedIfSafe) == old)
        try waitFor("nothing to be left \(when)") { !files.fileExists(atPath: partial.path) }
    }
    try expect(whisper, "A download replaces it.")
    publisher.next(.refuses)
    try click("Download", of: whisper)
    try expect(whisper, "The download failed: the server refused the download")
    try unchanged("after a refusal")
    publisher.next(.sends(Data(count: 1000)))
    try click("Download", of: whisper)
    try expect(whisper, "The download failed: the server sent a different file than expected.")
    try unchanged("after a wrong file")
    try shot("models-failed", whisper)
    publisher.next(.stalls(size: size))
    try click("Download", of: whisper)
    try expect(whisper, " of 574 MB")
    try check("a download goes to another file", files.fileExists(atPath: partial.path))
    try shot("models-downloading", whisper)
    try dictate()
    try click("Cancel Download", of: whisper)
    try waitFor("the download to end") { button("Download", of: whisper) != nil }
    try unchanged("after a cancelled one")
    try click("Download", of: whisper)
    try expect(whisper, " of 574 MB")
    try rym.quit()
    try rym.start()
    try unchanged("after RYM quit during one")
    try check("RYM asks for the same file each time", Set(publisher.requests).count == 1)
    try check("RYM asks for the pinned file", publisher.requests[0].hasPrefix("/ggerganov/whisper.cpp/resolve/5359861c"))
    try dictate()
    print("PASS a refused, wrong, cancelled or interrupted download leaves the working model as it was")
    try rym.quit()
}

/// The model library in Settings.
extension App {
    func openLibrary() throws {
        try openSettings("Models")
        try press("the library") { inSettings(kAXButtonRole, "Model library") }
        try waitFor("the library to show") { inSettings(kAXButtonRole, "Back to Models") != nil }
    }

    /// The row of a model, which it opens to show everything.
    func model(_ title: String) -> AXUIElement? {
        guard let row = row(title) else { return nil }
        let name = find(row) { string($0, kAXRoleAttribute) == kAXButtonRole && isNamed(title, $0) }
        if let name, attribute(name, kAXExpandedAttribute) as? Bool == false {
            AXUIElementPerformAction(name, kAXPressAction as CFString)
            pump(0.1)
        }
        return row
    }

    /// WebKit shows the one that uses a model as a check box.
    func modelButton(_ label: String, of title: String) -> AXUIElement? {
        let name = label == "Use" ? "Use \(title)" : label
        return model(title).flatMap {
            find($0) { [kAXButtonRole, kAXCheckBoxRole].contains(string($0, kAXRoleAttribute)) && isNamed(name, $0) }
        }
    }
}

private extension App {
    /// The texts of a question that RYM asks.
    var dialog: [String] {
        windows(element).filter { !isNamed("RYM", $0) }.flatMap { texts(tree($0)) }
            + (window.map { children($0).filter { string($0, kAXRoleAttribute) == kAXSheetRole } } ?? [])
            .flatMap { texts(tree($0)) }
    }
}
