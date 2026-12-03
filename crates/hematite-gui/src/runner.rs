// SPDX-License-Identifier: GPL-3.0-or-later
//! Running titles.
//!
//! Each title runs in a child process (this same binary with a hidden
//! `__run-guest` argument). Guest code shares the address space it runs in,
//! so a crash or an `ExitProcess` call must not take the UI down with it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const GUEST_ARG: &str = "__run-guest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
    /// Messages from the front end itself.
    Info,
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub stream: Stream,
    pub text: String,
}

impl LogLine {
    /// Name of the import if this is the loader's "unimplemented import" report.
    pub fn missing_import(&self) -> Option<&str> {
        self.text.split("unimplemented import ").nth(1).map(str::trim)
    }
}

#[derive(Default)]
pub struct Log {
    pub lines: Vec<LogLine>,
    pub dropped: usize,
    /// Lines removed by "Clear" (not shown as dropped).
    pub cleared: usize,
    pub max_lines: usize,
}

impl Log {
    pub fn push(&mut self, stream: Stream, text: String) {
        self.lines.push(LogLine { stream, text });
        let max = self.max_lines.max(100);
        if self.lines.len() > max {
            let excess = self.lines.len() - max;
            self.lines.drain(..excess);
            self.dropped += excess;
        }
    }

    pub fn clear(&mut self) {
        self.cleared += self.lines.len();
        self.lines.clear();
    }

    /// Lines ever pushed (kept, dropped or cleared); marks where a session's output starts.
    pub fn total_pushed(&self) -> usize {
        self.dropped + self.cleared + self.lines.len()
    }

    /// Index into `lines` of the line that was number `total` when pushed.
    pub fn index_of(&self, total: usize) -> usize {
        total.saturating_sub(self.dropped + self.cleared)
    }
}

pub type SharedLog = Arc<Mutex<Log>>;

pub enum State {
    Running,
    Exited { code: Option<i32>, signal: Option<i32> },
}

pub struct Session {
    pub title: String,
    /// The title's path in the library (what "Run again" runs).
    pub path: PathBuf,
    pub started: Instant,
    pub ended: Option<Instant>,
    pub state: State,
    child: Child,
}

impl Session {
    pub fn start(
        title: &str,
        title_path: &Path,
        force_relocate: bool,
        env: &[(String, String)],
        log: &SharedLog,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Session, String> {
        let me = crate::self_exe().map_err(|e| format!("locating hematite-gui: {e}"))?;
        let mut child = Command::new(me)
            .arg(GUEST_ARG)
            .arg(title_path)
            .env("HEMATITE_FORCE_RELOCATE", if force_relocate { "1" } else { "0" })
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("starting guest process: {e}"))?;

        log.lock().unwrap().push(
            Stream::Info,
            format!(
                "hematite {} · starting {title} ({})",
                crate::VERSION,
                title_path.display()
            ),
        );
        if !env.is_empty() {
            let shown: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            log.lock()
                .unwrap()
                .push(Stream::Info, format!("title settings: {}", shown.join(" ")));
        }
        let repaint = Arc::new(repaint);
        pump(
            child.stdout.take().unwrap(),
            Stream::Stdout,
            log.clone(),
            repaint.clone(),
        );
        pump(child.stderr.take().unwrap(), Stream::Stderr, log.clone(), repaint);

        Ok(Session {
            title: title.to_string(),
            path: title_path.to_path_buf(),
            started: Instant::now(),
            ended: None,
            state: State::Running,
            child,
        })
    }

    /// Check whether the child has exited. Returns true on the transition.
    pub fn poll(&mut self) -> bool {
        if !matches!(self.state, State::Running) {
            return false;
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                use std::os::unix::process::ExitStatusExt;
                self.state = State::Exited {
                    code: status.code(),
                    signal: status.signal(),
                };
                self.ended = Some(Instant::now());
                true
            }
            _ => false,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, State::Running)
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
    }

    /// Kill the child and wait for it, so its state (and play time) is final.
    pub fn stop_and_wait(&mut self) {
        if !self.is_running() {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.poll_exited();
    }

    fn poll_exited(&mut self) {
        if let Ok(Some(status)) = self.child.try_wait() {
            use std::os::unix::process::ExitStatusExt;
            self.state = State::Exited {
                code: status.code(),
                signal: status.signal(),
            };
            self.ended = Some(Instant::now());
        }
    }

    pub fn status_text(&self) -> String {
        match &self.state {
            State::Running => format!("Running {} — {:.0}s", self.title, self.started.elapsed().as_secs_f32()),
            State::Exited { code: Some(c), .. } => format!("{} exited with code {c}", self.title),
            State::Exited { signal: Some(s), .. } => format!("{} was killed by signal {s}", self.title),
            State::Exited { .. } => format!("{} exited", self.title),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.is_running() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn pump(
    pipe: impl Read + Send + 'static,
    stream: Stream,
    log: SharedLog,
    repaint: Arc<impl Fn() + Send + Sync + 'static>,
) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']).to_string();
                    log.lock().unwrap().push(stream, text);
                    repaint();
                }
            }
        }
    });
}

/// Body of the `__run-guest` child process: prepare the title (extracting
/// package files if needed), load it and run it, then exit.
pub fn guest_main(title_path: PathBuf) -> std::process::ExitCode {
    use std::process::ExitCode;
    let result = (|| -> Result<u32, String> {
        let title = hematite_package::open(&title_path)?;
        if title.path.is_file() && hematite_package::appx::is_package_file(&title.path) {
            eprintln!("hematite: extracting package…");
        }
        let path = hematite_package::prepare_for_run(&title)?;
        hematite_kernel::set_package(
            &hematite_package::identity(&title),
            &title.name,
            &hematite_package::install_root(&path),
        );
        let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let pe = hematite_pe::PeFile::parse(&data).map_err(|e| e.to_string())?;
        let abs = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        hematite_kernel::set_args(vec![format!("C:{}", abs.display()).replace('/', "\\")]);
        hematite_kernel::enable_guest_dlls(&path);
        let image = hematite_loader::load(&pe, &hematite_kernel::resolve_import).map_err(|e| e.to_string())?;
        eprintln!(
            "hematite: loaded at {:#x}{} ({} unimplemented imports)",
            image.base,
            if image.relocated() { " (relocated)" } else { "" },
            image.unresolved.len()
        );
        let code = hematite_loader::run(&image).map_err(|e| e.to_string())?;
        eprintln!("hematite: guest returned {code}");
        Ok(code)
    })();
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("hematite: {e}");
            ExitCode::FAILURE
        }
    }
}
