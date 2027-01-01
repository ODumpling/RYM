//! A client that starts the real `rym-mcp`, and what it needs around it.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use rym_mcp::{Broker, Kind, Material, Passage};
use serde_json::{Value, json};

/// Nothing may take longer than this, also when the app does not answer.
const PATIENCE: Duration = Duration::from_secs(10);

/// The data folder of an app. Not in the temporary folder of macOS, whose path is too long for a
/// socket.
pub struct Home(pub PathBuf);

impl Home {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(format!("/tmp/rym-mcp-{}-{count}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn start(&self) -> Broker {
        Broker::start(&self.0).unwrap()
    }

    pub fn socket(&self) -> PathBuf {
        self.0.join("mcp/socket")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn excerpt(meeting: &str, title: &str, text: &str) -> Material {
    let passage = |start, end, text: &str| Passage {
        start: Duration::from_millis(start),
        end: Duration::from_millis(end),
        text: text.into(),
    };
    Material {
        meeting: meeting.into(),
        title: title.into(),
        kind: Kind::Transcript,
        passages: vec![
            passage(723_250, 726_000, text),
            passage(3_726_000, 3_727_500, "Goodbye."),
        ],
    }
}

/// Text that needs several writes, and that no pipe or socket takes at once.
pub fn long_text() -> String {
    "The red box is on the table. ".repeat(8000)
}

pub struct Client {
    pub child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    count: u64,
}

impl Client {
    pub fn start(home: &Home) -> Self {
        let mut child = Self::spawn(home, Stdio::piped());
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        Self {
            child,
            stdin,
            lines,
            count: 0,
        }
    }

    /// Only the process, for a test that has a stdout of its own.
    pub fn spawn(home: &Home, stdout: Stdio) -> Child {
        Command::new(env!("CARGO_BIN_EXE_rym-mcp-dev"))
            .env("RYM_DATA_DIR", &home.0)
            .stdin(Stdio::piped())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn send(&mut self, message: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(message).unwrap();
        stdin.write_all(b"\n").unwrap();
    }

    pub fn receive(&self) -> Value {
        let line = self.lines.recv_timeout(PATIENCE).expect("an answer");
        serde_json::from_str(&line).unwrap()
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        self.count += 1;
        self.send(request(self.count, method, params).as_bytes());
        let answer = self.receive();
        assert_eq!(answer["id"], self.count);
        // Every result of this revision has both.
        if let Some(result) = answer.get("result") {
            assert_eq!(result["resultType"], "complete", "{answer}");
            let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
            assert_eq!(info["name"], "rym", "{answer}");
        }
        answer
    }

    /// The text that the tool returned, and whether it is an error.
    pub fn call(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        let answer = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        tool_result(&answer)
    }

    pub fn list(&mut self) -> (String, bool) {
        self.call("list_shares", json!({}))
    }

    pub fn read(&mut self, id: &str) -> (String, bool) {
        self.call("read_share", json!({ "share_id": id }))
    }

    /// Closes stdin. Returns what the program wrote to stderr.
    pub fn finish(mut self) -> String {
        drop(self.stdin.take());
        assert!(self.child.wait().unwrap().success());
        let mut stderr = String::new();
        let mut pipe = self.child.stderr.take().unwrap();
        pipe.read_to_string(&mut stderr).unwrap();
        stderr
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A pipe for the stdout of the program, which the test can fill up.
pub struct Pipe {
    reader: BufReader<PipeReader>,
    writer: PipeWriter,
}

impl Pipe {
    pub fn new() -> Self {
        let (reader, writer) = pipe().unwrap();
        let reader = BufReader::new(reader);
        Self { reader, writer }
    }

    pub fn stdout(&self) -> Stdio {
        self.writer.try_clone().unwrap().into()
    }

    /// Fills it with empty lines, until not one byte more fits.
    pub fn fill(&mut self) {
        self.set_flags(libc::O_NONBLOCK);
        for size in [4096, 1] {
            while (&self.writer).write(&vec![b'\n'; size]).is_ok() {}
        }
        self.set_flags(0);
    }

    /// The program has the same ones.
    pub fn set_flags(&self, flags: i32) {
        let result = unsafe { libc::fcntl(self.writer.as_raw_fd(), libc::F_SETFL, flags) };
        assert_eq!(result, 0);
    }

    pub fn flags(&self) -> i32 {
        unsafe { libc::fcntl(self.writer.as_raw_fd(), libc::F_GETFL) }
    }

    /// The next message, after what `fill` wrote.
    pub fn receive(&mut self) -> Value {
        let mut line = String::new();
        while line.trim().is_empty() {
            line.clear();
            self.reader.read_line(&mut line).unwrap();
        }
        serde_json::from_str(&line).unwrap()
    }
}

pub fn request(id: u64, method: &str, mut params: Value) -> String {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

pub fn tool_result(answer: &Value) -> (String, bool) {
    let result = &answer["result"];
    assert!(result.is_object(), "{answer}");
    let text = result["content"][0]["text"].as_str().unwrap();
    (text.into(), result["isError"].as_bool().unwrap())
}

/// The JSON after the notice.
pub fn quoted(text: &str) -> Value {
    let (notice, json) = text.split_once("\n\n").unwrap();
    assert!(notice.contains("quoted source material"));
    serde_json::from_str(json).unwrap()
}

/// An app in a process of its own, which can crash or freeze.
pub struct App {
    pub child: Child,
    /// Of its only share.
    pub id: String,
}

impl App {
    pub fn start(home: &Home) -> Self {
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "the_app", "--ignored", "--nocapture"])
            .env("RYM_DATA_DIR", &home.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("sharing ") {
            line.clear();
            assert_ne!(stdout.read_line(&mut line).unwrap(), 0);
        }
        let id = line.trim().rsplit(' ').next().unwrap().into();
        // The test harness writes to it again at the end.
        child.stdout = Some(stdout.into_inner());
        Self { child, id }
    }

    pub fn signal(&self, signal: i32) {
        signal_to(&self.child, signal);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn signal_to(child: &Child, signal: i32) {
    assert_eq!(unsafe { libc::kill(child.id() as i32, signal) }, 0);
}
