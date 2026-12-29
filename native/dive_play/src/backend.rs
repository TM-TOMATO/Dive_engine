//! Where the rules run, behind the serve protocol (dive_core::serve): in this process (a game's
//! own `<game>-play` binary, what a player gets) or in a `<game> serve` process (the development
//! window, which swaps in rebuilt rules without closing). The window only speaks JSON requests,
//! so it never depends on one game's types.

use dive_core::serve::Server;
use dive_core::Game;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub trait Backend {
    /// One serve request; Err(message) when the answer is not ok.
    fn request(&mut self, req: &Value) -> Result<Value, String>;
    /// What runs the rules, for messages ("in-process", the serve binary).
    fn label(&self) -> String;
    /// The tick in which the rules failed during the last request, if they did and it is known.
    fn failed_in(&self) -> Option<i64> {
        None
    }
    /// The request the rules' process ended in, if it did, and what came of it: the answer to all after it.
    fn ended_in(&self) -> Option<&(Value, String)> {
        None
    }
}

/// `at`: takes the tick that an error names.
fn ok(resp: Value, at: &mut Option<i64>) -> Result<Value, String> {
    if resp["ok"] == Value::Bool(true) {
        Ok(resp)
    } else {
        *at = resp["tick"].as_i64();
        Err(resp["error"].as_str().unwrap_or("request failed").to_string())
    }
}

pub struct InProc<GM: Game> {
    server: Server<GM>,
    failed_in: Option<i64>,
}

impl<GM: Game> InProc<GM> {
    pub fn new() -> Self {
        InProc { server: Server::new(), failed_in: None }
    }
}

impl<GM: Game> Default for InProc<GM> {
    fn default() -> Self {
        Self::new()
    }
}

impl<GM: Game> Backend for InProc<GM> {
    fn request(&mut self, req: &Value) -> Result<Value, String> {
        self.failed_in = None;
        ok(self.server.request(req), &mut self.failed_in)
    }

    fn label(&self) -> String {
        "in-process".into()
    }

    fn failed_in(&self) -> Option<i64> {
        self.failed_in
    }
}

/// How long one request may take: rules with a loop that does not end would otherwise hold the
/// window (and every later request) for good. $DIVE_RULES_TIMEOUT_S, default 10 seconds, plus what
/// a run of many ticks needs at the slowest speed worth waiting for (200 ticks a second).
pub fn time_limit(req: &Value) -> Duration {
    // (a day at most: "inf" or a huge number must not be a time this cannot count to)
    const DAY: f64 = 86_400.0;
    let base = std::env::var("DIVE_RULES_TIMEOUT_S").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(10.0).min(DAY);
    Duration::from_secs_f64(base + (req["ticks"].as_f64().unwrap_or(0.0).max(0.0) / 200.0).min(DAY))
}

/// What the watchdog thread and the requests share.
struct Watch {
    child: Child,
    /// when the request under way is given up
    deadline: Option<Instant>,
    /// the process was stopped for not answering
    stopped: bool,
    /// the Remote is gone
    done: bool,
}

/// A `<exe> serve` child process; killed when dropped, and when a request is not answered in time.
pub struct Remote {
    exe: PathBuf,
    watch: Arc<Mutex<Watch>>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    failed_in: Option<i64>,
    ended: Option<(Value, String)>,
}

impl Remote {
    pub fn spawn(exe: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(exe);
        cmd.arg("serve");
        Self::from_command(cmd, exe)
    }

    /// (tests: any command in place of a game's `serve`)
    pub fn from_command(mut cmd: Command, exe: &Path) -> Result<Self, String> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let watch = Arc::new(Mutex::new(Watch { child, deadline: None, stopped: false, done: false }));
        let w = watch.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
            if w.done {
                return;
            }
            if w.deadline.is_some_and(|d| Instant::now() > d) {
                w.deadline = None;
                w.stopped = true;
                let _ = w.child.kill(); // the read under way then ends
            }
        });
        Ok(Remote { exe: exe.to_path_buf(), watch, stdin, stdout, failed_in: None, ended: None })
    }

    fn watch(&self) -> std::sync::MutexGuard<'_, Watch> {
        self.watch.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The line the process answers with. An error: it ended.
    fn ask(&mut self, req: &Value) -> Result<String, String> {
        const STOPPED: &str = "the rules did not answer in time (a loop that does not end?) and were stopped; they start again when the code changes";
        let mut line = req.to_string();
        line.push('\n');
        self.watch().deadline = Some(Instant::now() + time_limit(req));
        let sent = self.stdin.write_all(line.as_bytes()).and_then(|_| self.stdin.flush());
        let mut out = String::new();
        let read = sent.and_then(|_| self.stdout.read_line(&mut out));
        let stopped = {
            let mut w = self.watch();
            w.deadline = None;
            w.stopped
        };
        if stopped {
            return Err(STOPPED.into());
        }
        if read.map_err(|e| format!("rules process: {e}"))? == 0 {
            return Err("the rules process exited".into());
        }
        Ok(out)
    }
}

impl Backend for Remote {
    fn request(&mut self, req: &Value) -> Result<Value, String> {
        self.failed_in = None;
        if let Some((_, why)) = &self.ended {
            return Err(why.clone());
        }
        let out = self.ask(req).inspect_err(|why| self.ended = Some((req.clone(), why.clone())))?;
        ok(serde_json::from_str(&out).map_err(|e| format!("rules process: bad answer: {e}"))?, &mut self.failed_in)
    }

    fn label(&self) -> String {
        self.exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn failed_in(&self) -> Option<i64> {
        self.failed_in
    }

    fn ended_in(&self) -> Option<&(Value, String)> {
        self.ended.as_ref()
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let mut w = self.watch();
        w.done = true;
        let _ = w.child.kill();
        let _ = w.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rules_that_do_not_answer_are_stopped_and_said_so() {
        // a process that reads nothing and says nothing, like rules in a loop that does not end
        let mut cmd = if cfg!(windows) { Command::new("powershell") } else { Command::new("sleep") };
        if cfg!(windows) { cmd.args(["-NoProfile", "-Command", "Start-Sleep 60"]) } else { cmd.arg("60") };
        std::env::set_var("DIVE_RULES_TIMEOUT_S", "2");
        assert!(time_limit(&json!({"op": "run", "ticks": 2000})) > time_limit(&json!({"op": "draw"})) + Duration::from_secs(9), "many ticks get more time");
        let mut r = Remote::from_command(cmd, Path::new("quiet")).unwrap();
        let t = Instant::now();
        let e = r.request(&json!({"op": "describe"})).unwrap_err();
        std::env::remove_var("DIVE_RULES_TIMEOUT_S");
        assert!(e.contains("did not answer in time"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(50), "given up after the limit, not when the process ends: {:?}", t.elapsed());
        let e = r.request(&json!({"op": "describe"})).unwrap_err();
        assert!(e.contains("did not answer in time"), "and every request after it: {e}");
    }

    #[test]
    fn what_the_process_ended_in_is_the_answer_to_all_that_comes_after() {
        // a process whose rules fail in tick 7, and that is gone with the next request
        let mut cmd = if cfg!(windows) { Command::new("powershell") } else { Command::new("sh") };
        const SAYS: &str = r#"'{"ok": false, "error": "boom", "tick": 7}'"#;
        if cfg!(windows) { cmd.args(["-NoProfile", "-Command", &format!("$null = [Console]::In.ReadLine(); {SAYS}; $null = [Console]::In.ReadLine()")]) }
        else { cmd.args(["-c", &format!("read x; echo {SAYS}; read x")]) };
        let mut r = Remote::from_command(cmd, Path::new("brief")).unwrap();
        assert_eq!((r.request(&json!({"op": "run", "wid": "play"})), r.failed_in()), (Err("boom".into()), Some(7)));
        assert!(r.ended_in().is_none());
        let first = json!({"op": "draw", "wid": "play"});
        let e = r.request(&first).unwrap_err();
        assert_eq!(r.failed_in(), None);
        for op in ["run", "draw"] {
            assert_eq!(r.request(&json!({"op": op})).unwrap_err(), e);
        }
        assert_eq!(r.ended_in(), Some(&(first, e)));
    }
}

