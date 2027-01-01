import AppKit

/// An MCP client. It starts the `rym-mcp` of the tested RYM.app, as Claude Code does.
final class Agent {
    static let program = RYM.Host.app.url.deletingLastPathComponent().appending(path: "rym-mcp")

    private let process = Process()
    private let (input, output, errors) = (Pipe(), Pipe(), Pipe())
    private var received = Data()
    private var count = 0

    init(_ rym: RYM) throws {
        process.executableURL = Self.program
        process.environment = ["RYM_DATA_DIR": rym.folder.path]
        process.standardInput = input
        process.standardOutput = output
        process.standardError = errors
        try process.run()
        let handle = output.fileHandleForReading
        try check("stdout does not block", fcntl(handle.fileDescriptor, F_SETFL, O_NONBLOCK) == 0)
    }

    /// Calls a tool and returns its text.
    func call(_ tool: String, _ arguments: [String: String] = [:]) throws -> String {
        count += 1
        let about: [String: Any] = [
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": ["name": "desktop-test", "version": "1"],
            "io.modelcontextprotocol/clientCapabilities": [String: String](),
        ]
        let request: [String: Any] = [
            "jsonrpc": "2.0", "id": count, "method": "tools/call",
            "params": ["name": tool, "arguments": arguments, "_meta": about],
        ]
        let line = try JSONSerialization.data(withJSONObject: request) + Data("\n".utf8)
        try input.fileHandleForWriting.write(contentsOf: line)
        var answer: [String: Any]?
        try waitFor("the answer of rym-mcp") {
            var buffer = [UInt8](repeating: 0, count: 65_536)
            let size = read(output.fileHandleForReading.fileDescriptor, &buffer, buffer.count)
            if size > 0 { received.append(contentsOf: buffer[0..<size]) }
            guard let end = received.firstIndex(of: 10) else { return false }
            answer = try JSONSerialization.jsonObject(with: received[..<end]) as? [String: Any]
            received = Data(received[(end + 1)...])
            return true
        }
        try check("the answer is for this request", answer?["id"] as? Int == count)
        let result = answer?["result"] as? [String: Any]
        guard let text = (result?["content"] as? [[String: Any]])?.first?["text"] as? String else {
            throw Failure("the answer has no text")
        }
        return text
    }

    func list() throws -> String { try call("list_shares") }

    func expect(_ text: String, _ when: String) throws {
        let answer = try list()
        try check("a client gets \"\(text)\" \(when), not \(answer)", answer.contains(text))
    }

    /// Ends like a client that quits.
    func finish() throws {
        try input.fileHandleForWriting.close()
        try waitFor("rym-mcp to end") { !process.isRunning }
        let said = errors.fileHandleForReading.readDataToEndOfFile()
        try check("rym-mcp ends without an error or a log", process.terminationStatus == 0 && said.isEmpty)
    }

    func stop() { if process.isRunning { process.terminate() } }
}

/// Reads with the signed `rym-mcp` while the user turns sharing on and off, quits, or RYM crashes.
func testSharing() throws {
    // The path of a socket must be short, and the temporary folder of macOS is long.
    let rym = try RYM(.app, hears: wav, in: URL(filePath: "/private/tmp"))
    defer { rym.stop() }
    let app = App(rym)
    let socket = rym.folder.appending(path: "mcp/socket").path
    let (off, nothing) = ("RYM is not running, or sharing is off", "Nothing is shared now")

    /// What macOS says about who signed it.
    func signer(_ program: URL) throws -> [Substring] {
        try run("/usr/bin/codesign", ["--verify", "--strict", program.path])
        let errors = Pipe()
        let codesign = Process()
        codesign.executableURL = URL(filePath: "/usr/bin/codesign")
        codesign.arguments = ["-dvv", program.path]
        codesign.standardError = errors
        try codesign.run()
        let printed = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        codesign.waitUntilExit()
        return printed.split(separator: "\n").filter { $0.hasPrefix("TeamIdentifier") || $0.hasPrefix("Authority") }
    }
    let helper = RYM.Host.app.url.deletingLastPathComponent().appending(path: "rym-language-model")
    try check("rym-mcp is signed like the other helper", try signer(Agent.program) == signer(helper))
    print("PASS rym-mcp is in RYM.app, signed like the other helper")

    func toggle() throws {
        try app.press("the switch") { app.inSettings(kAXCheckBoxRole, "Let agents read what you share") }
    }
    let agent = try Agent(rym)
    defer { agent.stop() }
    try agent.expect(off, "before RYM runs")
    try rym.start()
    try agent.expect(off, "at first")
    try check("nothing listens at first", access(socket, F_OK) != 0)
    try app.openSettings()
    let path = URL(filePath: Agent.program.path).standardizedFileURL.path
    try app.expect("claude mcp add --scope user rym -- \(path)")
    try app.expect("claude mcp remove --scope user rym")
    try app.expect("A connected agent may send the text to its own provider over the internet.")
    print("PASS sharing is off at first, and Settings explains it and has the command with the real path")

    try toggle()
    try app.expect("Nothing is shared.")
    try agent.expect(nothing, "once sharing is on")
    var info = stat()
    try check("only this user can use the socket", stat(socket, &info) == 0 && info.st_mode & 0o777 == 0o600)
    try picture("sharing", rym, .normal)
    try toggle()
    try waitFor("sharing to be off") { !app.settingsSay.contains("Nothing is shared.") }
    try agent.expect(off, "once sharing is off")
    try check("nothing listens once it is off", access(socket, F_OK) != 0)
    print("PASS the user turns sharing on and off for a connected client")

    try toggle()
    try app.expect("Nothing is shared.")
    try rym.quit()
    try agent.expect(off, "after Quit")
    try check("no socket is left after Quit", access(socket, F_OK) != 0)
    try rym.start()
    try agent.expect(off, "after a new start")
    try app.openSettings()
    try toggle()
    try app.expect("Nothing is shared.")
    try agent.expect(nothing, "once it is on again")
    kill(rym.pid, SIGKILL)
    try waitFor("RYM to be gone") { kill(rym.pid, 0) != 0 }
    try agent.expect(off, "after kill -9")
    try rym.start()
    try agent.expect(off, "after a start that follows kill -9")
    try app.openSettings()
    try toggle()
    try app.expect("Nothing is shared.")
    try agent.expect(nothing, "although a crash left the socket")
    print("PASS sharing is off again after Quit and after kill -9")
    try agent.finish()
    try rym.quit()
}
