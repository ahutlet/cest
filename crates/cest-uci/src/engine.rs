use std::collections::VecDeque;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{self, Child, ChildStdin, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::parse::{Info, UciOption, parse_bestmove, parse_info, parse_option, split_word};

/// How to start an engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: Option<PathBuf>,
}

impl Command {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Command {
            program: program.into(),
            args: Vec::new(),
            dir: None,
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// For `uciok` and each `readyok`.
    pub startup: Duration,
    /// For `bestmove`, however the search is limited.
    pub search: Duration,
    /// For `bestmove` after a timed-out search is sent `stop`.
    pub stop: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            startup: Duration::from_secs(30),
            search: Duration::from_secs(300),
            stop: Duration::from_secs(5),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    /// `None` is the standard starting position.
    pub fen: Option<String>,
    pub moves: Vec<String>,
}

impl Position {
    pub fn startpos() -> Self {
        Position {
            fen: None,
            moves: Vec::new(),
        }
    }

    pub fn from_fen(fen: impl Into<String>) -> Self {
        Position {
            fen: Some(fen.into()),
            moves: Vec::new(),
        }
    }

    fn command(&self) -> String {
        let mut cmd = match &self.fen {
            Some(fen) => format!("position fen {fen}"),
            None => "position startpos".to_string(),
        };
        if !self.moves.is_empty() {
            cmd.push_str(" moves ");
            cmd.push_str(&self.moves.join(" "));
        }
        cmd
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Nodes(u64),
    Depth(u32),
    MoveTime(Duration),
}

impl Limit {
    fn command(&self) -> String {
        match self {
            Limit::Nodes(n) => format!("go nodes {n}"),
            Limit::Depth(d) => format!("go depth {d}"),
            Limit::MoveTime(t) => format!("go movetime {}", t.as_millis()),
        }
    }
}

/// What one `go` produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    /// `None` when the engine said it has no legal move.
    pub best: Option<String>,
    pub ponder: Option<String>,
    pub info: Vec<Info>,
    pub elapsed: Duration,
}

impl Search {
    /// The last scored line for a MultiPV index (1 for the main line).
    /// Engines that do not send `multipv` count as index 1.
    pub fn last(&self, multipv: u32) -> Option<&Info> {
        self.info
            .iter()
            .rev()
            .find(|i| i.score.is_some() && i.multipv.unwrap_or(1) == multipv)
    }

    /// The highest node count the engine reported.
    pub fn nodes(&self) -> Option<u64> {
        self.info.iter().filter_map(|i| i.nodes).max()
    }
}

#[derive(Debug)]
pub enum Error {
    Spawn {
        program: PathBuf,
        source: io::Error,
    },
    Io(io::Error),
    /// The engine closed its output or could not be written to. `stderr`
    /// holds its last lines there, if any.
    Exited {
        status: Option<ExitStatus>,
        stderr: Vec<String>,
    },
    Timeout {
        waiting_for: &'static str,
    },
    UnknownOption(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spawn { program, source } => {
                write!(f, "could not start {}: {source}", program.display())
            }
            Error::Io(e) => write!(f, "engine I/O failed: {e}"),
            Error::Exited { status, stderr } => {
                match status {
                    Some(s) => write!(f, "engine exited ({s})")?,
                    None => write!(f, "engine closed its output")?,
                }
                // The last line alone is often a footer, such as Node's version
                // after a stack trace, so show the last few that say something.
                let mut tail: Vec<&str> = stderr
                    .iter()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .rev()
                    .take(3)
                    .collect();
                tail.reverse();
                if !tail.is_empty() {
                    write!(f, "; it last wrote to stderr: {}", tail.join(" | "))?;
                }
                Ok(())
            }
            Error::Timeout { waiting_for } => write!(f, "no {waiting_for} from the engine in time"),
            Error::UnknownOption(name) => write!(f, "engine has no option named {name:?}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Spawn { source, .. } => Some(source),
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

const STDERR_LINES: usize = 50;

/// A running engine. Dropping it sends `quit` and kills the process if it
/// does not exit within half a second.
#[derive(Debug)]
pub struct Engine {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    stderr_reader: JoinHandle<()>,
    timeouts: Timeouts,
    name: Option<String>,
    author: Option<String>,
    options: Vec<UciOption>,
}

impl Engine {
    /// Starts the program and completes the `uci` handshake.
    pub fn start(cmd: &Command, timeouts: Timeouts) -> Result<Engine, Error> {
        let mut process = process::Command::new(&cmd.program);
        process
            .args(&cmd.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = &cmd.dir {
            process.current_dir(dir);
        }
        let mut child = process.spawn().map_err(|source| Error::Spawn {
            program: cmd.program.clone(),
            source,
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            unreachable!("all three streams were piped");
        };

        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for_each_line(stdout, |line| tx.send(line).is_ok());
        });
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let stderr_reader = {
            let tail = Arc::clone(&tail);
            thread::spawn(move || {
                for_each_line(stderr, |line| {
                    let mut tail = tail.lock().unwrap();
                    if tail.len() == STDERR_LINES {
                        tail.pop_front();
                    }
                    tail.push_back(line);
                    true
                });
            })
        };

        let mut engine = Engine {
            child,
            stdin,
            lines,
            stderr: tail,
            stderr_reader,
            timeouts,
            name: None,
            author: None,
            options: Vec::new(),
        };
        engine.send("uci")?;
        let deadline = Instant::now() + timeouts.startup;
        loop {
            let line = engine.recv(deadline, "uciok")?;
            match split_word(&line) {
                ("id", rest) => match split_word(rest) {
                    ("name", name) => engine.name = Some(name.to_string()),
                    ("author", author) => engine.author = Some(author.to_string()),
                    _ => {}
                },
                ("option", rest) => engine.options.extend(parse_option(rest)),
                ("uciok", _) => return Ok(engine),
                _ => {}
            }
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    pub fn options(&self) -> &[UciOption] {
        &self.options
    }

    /// Looks an option up by name, ignoring case as the UCI protocol asks.
    pub fn option(&self, name: &str) -> Option<&UciOption> {
        self.options
            .iter()
            .find(|o| o.name.eq_ignore_ascii_case(name))
    }

    pub fn set_option(&mut self, name: &str, value: &str) -> Result<(), Error> {
        let Some(option) = self.option(name) else {
            return Err(Error::UnknownOption(name.to_string()));
        };
        let cmd = format!("setoption name {} value {value}", option.name);
        self.send(&cmd)
    }

    pub fn ready(&mut self) -> Result<(), Error> {
        self.send("isready")?;
        let deadline = Instant::now() + self.timeouts.startup;
        while self.recv(deadline, "readyok")?.trim() != "readyok" {}
        Ok(())
    }

    /// Sends `ucinewgame` and waits until the engine is ready again.
    pub fn new_game(&mut self) -> Result<(), Error> {
        self.send("ucinewgame")?;
        self.ready()
    }

    pub fn search(&mut self, position: &Position, limit: Limit) -> Result<Search, Error> {
        self.send(&position.command())?;
        self.send(&limit.command())?;
        let start = Instant::now();
        let deadline = start + self.timeouts.search;
        let mut info = Vec::new();
        loop {
            let line = match self.recv(deadline, "bestmove") {
                Err(Error::Timeout { .. }) => return Err(self.abort_search()),
                line => line?,
            };
            match split_word(&line) {
                ("info", rest) => info.push(parse_info(rest)),
                ("bestmove", rest) => {
                    let (best, ponder) = parse_bestmove(rest);
                    return Ok(Search {
                        best,
                        ponder,
                        info,
                        elapsed: start.elapsed(),
                    });
                }
                _ => {}
            }
        }
    }

    /// Sends `stop` after a search timed out. An engine that still does not
    /// answer is killed, so later calls fail with `Error::Exited`.
    fn abort_search(&mut self) -> Error {
        let timeout = Error::Timeout {
            waiting_for: "bestmove",
        };
        if self.send("stop").is_ok() {
            let deadline = Instant::now() + self.timeouts.stop;
            while let Ok(line) = self.recv(deadline, "bestmove") {
                if split_word(&line).0 == "bestmove" {
                    return timeout;
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        timeout
    }

    fn send(&mut self, cmd: &str) -> Result<(), Error> {
        let written = writeln!(self.stdin, "{cmd}").and_then(|()| self.stdin.flush());
        match written {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Err(self.exited()),
            Err(e) => match self.child.try_wait() {
                Ok(Some(_)) => Err(self.exited()),
                _ => Err(Error::Io(e)),
            },
        }
    }

    fn recv(&mut self, deadline: Instant, waiting_for: &'static str) -> Result<String, Error> {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.lines.recv_timeout(left) {
            Ok(line) => Ok(line),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout { waiting_for }),
            Err(RecvTimeoutError::Disconnected) => Err(self.exited()),
        }
    }

    fn exited(&mut self) -> Error {
        let child = &mut self.child;
        let mut status = None;
        wait_until(Duration::from_secs(1), || {
            status = child.try_wait().ok().flatten();
            status.is_some()
        });
        // Stderr is read on its own thread and may still be catching up.
        wait_until(Duration::from_millis(200), || {
            self.stderr_reader.is_finished()
        });
        let stderr = self.stderr.lock().unwrap().iter().cloned().collect();
        Error::Exited { status, stderr }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = writeln!(self.stdin, "quit").and_then(|()| self.stdin.flush());
            let child = &mut self.child;
            if !wait_until(Duration::from_millis(500), || {
                matches!(child.try_wait(), Ok(Some(_)))
            }) {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

/// Reads lines until end of file or until `f` returns false. Engines are not
/// all UTF-8 or Unix: invalid bytes are replaced and `\r\n` is accepted.
fn for_each_line(stream: impl Read, mut f: impl FnMut(String) -> bool) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                if !f(line.trim_end_matches(['\r', '\n']).to_string()) {
                    return;
                }
            }
        }
    }
}

fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
}
