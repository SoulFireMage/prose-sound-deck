//! The experimental dependency parser (spec P4): a pinned spaCy script run as a subprocess, given
//! the units as JSON on standard input. Offline and not shipped: the user points `deck` at a
//! Python that has spaCy and at `scripts/deps_spacy.py`.

use deck_core::analysis::{DepParser, UnitParse, UnitText};
use serde::Deserialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long one parse may take before the subprocess is stopped.
const TIMEOUT: Duration = Duration::from_secs(600);

pub struct SpacyParser {
    pub python: PathBuf,
    pub script: PathBuf,
    pub any_version: bool,
}

#[derive(Deserialize)]
struct Reply {
    parser: ParserInfo,
    units: Vec<ReplyUnit>,
}

#[derive(Deserialize)]
struct ParserInfo {
    spacy: String,
    model: String,
    model_version: String,
    pinned: bool,
}

#[derive(Deserialize)]
struct ReplyUnit {
    head: Vec<i64>,
    dep: Vec<String>,
    pos: Vec<String>,
}

impl DepParser for SpacyParser {
    fn parse(&self, units: &[UnitText]) -> Result<(Vec<UnitParse>, String), String> {
        if !self.script.is_file() {
            return Err(format!("dependency script {} not found", self.script.display()));
        }
        let request = serde_json::to_vec(&serde_json::json!({ "units": units })).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&self.python);
        // -I: isolated mode, so nothing from the working folder or PYTHON* variables is imported.
        cmd.arg("-I").arg(&self.script);
        if self.any_version {
            cmd.arg("--any-version");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", self.python.display()))?;
        let mut stdin = child.stdin.take().expect("piped");
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        // Write and read on their own threads, so a full pipe never blocks the other side.
        let (in_tx, in_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = stdin.write_all(&request);
            drop(stdin);
            let _ = in_tx.send(r);
        });
        // The readers report over channels, so the deadline also covers the pipes closing (a
        // process the parser started could hold them open after it exits).
        let (out_tx, out_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out_tx.send(stdout.read_to_end(&mut b).map(|_| b));
        });
        let (err_tx, err_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = stderr.read_to_end(&mut b);
            let _ = err_tx.send(b);
        });
        let start = Instant::now();
        let timed_out = || format!("the dependency parser took longer than {} s", TIMEOUT.as_secs());
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() > TIMEOUT => return Err(stop(&mut child, timed_out())),
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(stop(&mut child, format!("waiting for the dependency parser: {e}"))),
            }
        };
        let left = || TIMEOUT.saturating_sub(start.elapsed()).max(Duration::from_millis(100));
        let stdout = out_rx.recv_timeout(left()).map_err(|_| timed_out())?.map_err(|e| format!("reading the dependency parser's reply: {e}"))?;
        let stderr = String::from_utf8_lossy(&err_rx.recv_timeout(left()).unwrap_or_default()).trim().to_string();
        let wrote = in_rx.recv_timeout(left()).map_err(|_| timed_out())?;
        if !status.success() {
            return Err(if stderr.is_empty() { format!("the dependency parser failed ({status})") } else { stderr });
        }
        wrote.map_err(|e| format!("sending text to the dependency parser: {e}"))?;
        let reply: Reply = serde_json::from_slice(&stdout).map_err(|e| format!("the dependency parser's reply is not valid: {e}"))?;
        if reply.units.len() != units.len() {
            return Err(format!("the dependency parser returned {} parses for {} units", reply.units.len(), units.len()));
        }
        let p = &reply.parser;
        let name = format!("spacy {} {} {}{}", p.spacy, p.model, p.model_version, if p.pinned { "" } else { " (not the pinned version)" });
        let parses = reply.units.into_iter().map(|u| UnitParse { head: u.head, dep: u.dep, pos: u.pos }).collect();
        Ok((parses, name))
    }
}

/// Stop the parser without blocking (kill it, then give it a moment to exit) and return the
/// error to report, saying so if it could not be stopped.
fn stop(child: &mut std::process::Child, why: String) -> String {
    let killed = child.kill();
    for _ in 0..50 {
        if let Ok(Some(_)) = child.try_wait() {
            return format!("{why}; it was stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = child.id();
    match killed {
        Err(e) => format!("{why}; it could not be stopped ({e}): end process {pid} yourself"),
        Ok(()) => format!("{why}; it had not exited a second after being stopped: check process {pid}"),
    }
}
