import Darwin
import Foundation
import SQLite3

/// Looks at RYM from outside while a test drives it: the memory of each process, what the meeting takes on the
/// disk, when each segment appears, and whether any process has a network socket.
final class Watch {
    private struct Use {
        var footprint = 0.0
        var resident = 0.0
    }

    private let saved: Saved
    private let queue = DispatchQueue(label: "watch")
    private var timer: DispatchSourceTimer?
    private var pid: pid_t = 0
    private var meeting: URL?
    private var database: OpaquePointer?
    private var most: [String: Use] = [:]
    private var mostTogether = Use()
    private var mostSwap = 0.0
    private var last = 0
    private var ends: [(end: Double, seen: Double)] = []
    private var stages: [(name: String, seen: Date)] = []
    private var sizes: [(seconds: Double, bytes: Int)] = []
    private var ticks = 0
    private var count = 0
    private var open: Set<String> = []

    var connections: Set<String> { queue.sync { open } }
    /// How often the sockets of all processes of RYM were seen.
    var looks: Int { queue.sync { count } }

    /// How many segments of the meeting it saw.
    var segments: Int { queue.sync { ends.count } }

    init(_ saved: Saved) { self.saved = saved }

    func start(_ pid: pid_t) {
        queue.sync {
            self.pid = pid
            guard timer == nil else { return }
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now(), repeating: 1)
            timer.setEventHandler { [weak self] in self?.look() }
            timer.resume()
            self.timer = timer
        }
    }

    /// Measures this meeting from now on.
    func follow(_ meeting: URL) {
        queue.sync {
            close()
            self.meeting = meeting
            (last, ends, stages, sizes) = (0, [], [], [])
        }
    }

    func stop() {
        queue.sync {
            timer?.cancel()
            timer = nil
            close()
        }
    }

    private func close() {
        sqlite3_close(database)
        database = nil
        meeting = nil
    }

    private func look() {
        ticks += 1
        if ticks % 2 == 0 { lookAtProcesses() }
        lookAtMeeting()
    }

    /// RYM and what it started, also the pages, which macOS starts for it.
    private func family() -> [pid_t] {
        typealias Responsible = @convention(c) (pid_t) -> pid_t
        let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid")
        let responsible = unsafeBitCast(symbol, to: Responsible.self)
        var all = [pid_t](repeating: 0, count: 4096)
        let found = proc_listallpids(&all, Int32(MemoryLayout<pid_t>.size * all.count))
        return all.prefix(Int(found)).filter { $0 == pid || $0 > 0 && responsible($0) == pid }
    }

    private func lookAtProcesses() {
        let family = family()
        var together: [String: Use] = [:]
        for pid in family {
            var usage = rusage_info_v4()
            let worked = withUnsafeMutablePointer(to: &usage) {
                $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
            }
            var name = [CChar](repeating: 0, count: 256)
            proc_name(pid, &name, 256)
            guard worked == 0 else { continue }
            let key = String(cString: name)
            together[key, default: Use()].footprint += Double(usage.ri_phys_footprint) / 1e6
            together[key, default: Use()].resident += Double(usage.ri_resident_size) / 1e6
        }
        for (name, use) in together {
            most[name, default: Use()].footprint = max(most[name]?.footprint ?? 0, use.footprint)
            most[name, default: Use()].resident = max(most[name]?.resident ?? 0, use.resident)
        }
        mostTogether.footprint = max(mostTogether.footprint, together.values.reduce(0) { $0 + $1.footprint })
        mostTogether.resident = max(mostTogether.resident, together.values.reduce(0) { $0 + $1.resident })
        var swap = xsw_usage()
        var size = MemoryLayout<xsw_usage>.size
        sysctlbyname("vm.swapusage", &swap, &size, nil, 0)
        mostSwap = max(mostSwap, Double(swap.xsu_used) / 1e6)

        guard !family.isEmpty else { return }
        let (list, output, errors) = (Process(), Pipe(), Pipe())
        list.executableURL = URL(filePath: "/usr/sbin/lsof")
        list.arguments = ["-nP", "-i", "-a", "-p", family.map(String.init).joined(separator: ","), "-Fcn"]
        list.standardOutput = output
        list.standardError = errors
        guard (try? list.run()) != nil else {
            open.insert("lsof did not run")
            return
        }
        let printed = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        let problem = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        list.waitUntilExit()
        // It ends with 1 if there is no socket, and then says nothing.
        if problem.isEmpty && list.terminationReason == .exit && list.terminationStatus <= 1 { count += 1 } else { open.insert("lsof: \(problem)") }
        if !printed.isEmpty { open.insert(printed.replacingOccurrences(of: "\n", with: " ")) }
    }

    private func ask(_ select: String, _ row: (OpaquePointer) -> Void) {
        var statement: OpaquePointer?
        if sqlite3_prepare_v2(database, select, -1, &statement, nil) == SQLITE_OK {
            while sqlite3_step(statement) == SQLITE_ROW { row(statement!) }
        }
        sqlite3_finalize(statement)
    }

    private func lookAtMeeting() {
        guard let meeting else { return }
        if database == nil {
            let path = meeting.appending(path: "meeting.sqlite3").path
            sqlite3_open_v2(path, &database, SQLITE_OPEN_READONLY, nil)
            sqlite3_busy_timeout(database, 2000)
        }
        ask("SELECT id, end FROM segments WHERE id > \(last) ORDER BY id") { row in
            last = Int(sqlite3_column_int64(row, 0))
            ends.append((Double(sqlite3_column_int64(row, 1)) / 1e9, Date().timeIntervalSince1970))
        }
        for (name, condition) in [
            ("text of all of it", "SELECT 1 FROM meeting WHERE ended IS NOT NULL AND NOT EXISTS (SELECT 1 FROM tracks WHERE samples IS NULL OR passed < samples)"),
            ("speakers", "SELECT 1 FROM notes WHERE name = 'speakers' AND json LIKE '%\"problem\":null%' AND json LIKE '%\"analysis\":{%'"),
            ("done", "SELECT 1 FROM meeting WHERE state = '\"done\"'"),
        ] where !stages.contains(where: { $0.name == name }) {
            ask(condition) { _ in stages.append((name, Date())) }
        }
        let files = (try? FileManager.default.contentsOfDirectory(at: meeting, includingPropertiesForKeys: nil)) ?? []
        let bytes = files.compactMap { try? FileManager.default.attributesOfItem(atPath: $0.path)[.size] as? Int }
        sizes.append((Date().timeIntervalSince1970, bytes.reduce(0, +)))
    }

    /// Prints what it measured of the meeting that began at this time and was stopped at the other one.
    func report(since stopped: Date, from began: Double) {
        queue.sync {
            // What is missing here was never written while this looked.
            let late = ends.filter { $0.seen >= stopped.timeIntervalSince1970 }.count
            let lags = ends.map { $0.seen - began - $0.end }
            func of(_ lags: [Double]) -> String {
                let sorted = lags.sorted()
                guard !sorted.isEmpty else { return "nothing" }
                func at(_ share: Double) -> Double { sorted[min(sorted.count - 1, Int(Double(sorted.count) * share))] }
                return String(format: "median %.1f s, 95%% %.1f s, worst %.1f s", at(0.5), at(0.95), sorted.last!)
            }
            print("  from the end of a segment to its text (all \(lags.count) segments, \(late) of them after Stop, looked at once a second): \(of(lags))")
            let quarter = (stopped.timeIntervalSince1970 - began) / 4
            for number in 0..<4 {
                let part = ends.filter { min(3, Int($0.end / quarter)) == number }
                print("    quarter \(number + 1) of the meeting: \(of(part.map { $0.seen - began - $0.end }))")
            }
            for (name, seen) in stages {
                print(String(format: "  %.1f s from Stop to: %@", seen.timeIntervalSince(stopped), name))
            }
            if let first = sizes.first, let last = sizes.last {
                let minutes = (stopped.timeIntervalSince1970 - began) / 60
                print(String(
                    format: "  the files of the meeting had %.1f MB at the end, %.1f min from Start to Stop, %.2f MB a minute, %.1f MB at first",
                    Double(last.bytes) / 1e6, minutes, Double(last.bytes) / 1e6 / minutes, Double(first.bytes) / 1e6))
            }
            reportMemory()
        }
    }

    private func reportMemory() {
        for (name, use) in most.sorted(by: { $0.key < $1.key }) {
            print(String(format: "  most memory seen of %@: %.0f MB footprint, %.0f MB resident", name, use.footprint, use.resident))
        }
        print(String(
            format: "  most seen of all together, looked at every 2 s: %.0f MB footprint, %.0f MB resident; swap in use on the Mac: %.0f MB",
            mostTogether.footprint, mostTogether.resident, mostSwap))
    }

    func reportMemoryNow() { queue.sync { reportMemory() } }
}
