//! The line between the game's window and the developer window.
//!
//! They are two processes. The game's window is the game as it is exported, plus this line; the
//! developer window is started by it (the same program with `--devtool`) and talks with it in
//! JSON lines, one message a line, over the developer window's own stdin and stdout. Nothing of
//! the game is in the developer window's memory but what came over the line: a copy of the
//! moment shown (`Session::seen`), and what it asks is done by the game's window.
//!
//! Most messages are told and not answered. A `call` is answered by a `ret` with the same
//! number: the few things the tools need an answer to at once (a command's refusal, a tool
//! screen's picture). The answer is waited for; what else arrives meanwhile is kept for later.

use crate::backend::Backend;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long an answer is waited for (the game's window answers once a frame).
const ANSWER: Duration = Duration::from_millis(if cfg!(test) { 4000 } else { 1500 }); // (a test's other thread may have to wait for its turn)
/// ... and after one that did not come: the developer window stays usable while the game's
/// window does not draw (minimized), instead of stopping for each question.
const ANSWER_DEAF: Duration = Duration::from_millis(40);

pub struct Wire {
    out: Mutex<Box<dyn Write + Send>>,
    rx: Mutex<Receiver<Value>>,
    later: Mutex<VecDeque<Value>>,
    calls: AtomicU64,
    gone: Arc<AtomicBool>,
    deaf: AtomicBool,
    wake: Waker,
}

/// What is run when a line arrives (a window that draws only when there is something new).
type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

impl Wire {
    /// `out`: lines to the other side; `input`: its lines, read on a thread of their own.
    /// `at_end` runs when the other side is gone (its end of the line closed).
    pub fn new(out: Box<dyn Write + Send>, input: impl std::io::Read + Send + 'static, at_end: impl FnOnce() + Send + 'static) -> Arc<Wire> {
        let (tx, rx) = std::sync::mpsc::channel();
        let gone = Arc::new(AtomicBool::new(false));
        let wake: Waker = Default::default();
        let (g, w) = (gone.clone(), wake.clone());
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(input).lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str::<Value>(&line) {
                    Ok(v) => {
                        if tx.send(v).is_err() {
                            break;
                        }
                        if let Ok(Some(f)) = w.lock().as_deref() {
                            f();
                        }
                    }
                    // (something printed where the lines go: shown, not lost)
                    Err(_) => eprintln!("{line}"),
                }
            }
            g.store(true, Ordering::SeqCst);
            at_end();
        });
        Arc::new(Wire { out: Mutex::new(out), rx: Mutex::new(rx), later: Mutex::new(VecDeque::new()), calls: AtomicU64::new(0), gone, deaf: AtomicBool::new(false), wake })
    }

    /// Run `f` (on the reading thread) each time a line has arrived.
    pub fn on_line(&self, f: impl Fn() + Send + 'static) {
        if let Ok(mut w) = self.wake.lock() {
            *w = Some(Box::new(f));
        }
    }

    /// False: the other side is gone.
    pub fn send(&self, m: &Value) -> bool {
        let Ok(mut out) = self.out.lock() else { return false };
        writeln!(out, "{m}").and_then(|_| out.flush()).is_ok()
    }

    /// What the other side said since the last time, in order.
    pub fn take(&self) -> Vec<Value> {
        let mut v: Vec<Value> = self.later.lock().map(|mut l| l.drain(..).collect()).unwrap_or_default();
        if let Ok(rx) = self.rx.lock() {
            v.extend(rx.try_iter());
        }
        if !v.is_empty() {
            self.deaf.store(false, Ordering::SeqCst);
        }
        v
    }

    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Ask and wait for the answer. Err: the other side's refusal, or no answer.
    pub fn call(&self, op: &str, mut body: Value) -> Result<Value, String> {
        let lost = || crate::lang::t("게임 창과 연결이 끊겼습니다", "The connection to the game window was lost").to_string();
        if self.gone() {
            return Err(lost());
        }
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        body["t"] = json!("call");
        body["op"] = json!(op);
        body["n"] = json!(n);
        let wait = if self.deaf.load(Ordering::SeqCst) { ANSWER_DEAF } else { ANSWER };
        // (a little before this side gives up: the answer is still on its way then)
        body["until"] = json!(clock() + wait.as_millis() as u64 * 4 / 5);
        if !self.send(&body) {
            return Err(lost());
        }
        let until = Instant::now() + wait;
        let Ok(rx) = self.rx.lock() else { return Err(lost()) };
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(m) if m["t"] == "ret" && m["n"].as_u64() == Some(n) => {
                    self.deaf.store(false, Ordering::SeqCst);
                    return match m["err"].as_str() {
                        Some(e) => Err(e.to_string()),
                        None => Ok(m),
                    };
                }
                Ok(m) if m["t"] == "ret" => {} // (an answer that came after its asker stopped waiting)
                Ok(m) => {
                    if let Ok(mut l) = self.later.lock() {
                        l.push_back(m);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.deaf.store(true, Ordering::SeqCst);
                    return Err(crate::lang::t("게임 창이 답하지 않습니다 (최소화했다면 다시 띄워 주세요)", "The game window does not answer (if it is minimised, bring it back)").into());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(lost()),
            }
        }
    }
}

/// The time of day in milliseconds: both windows have the same.
fn clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Is this call answered too late? (Whoever asked has said by now that nothing came of it: it is not
/// to be done after all.)
pub fn late(call: &Value) -> bool {
    call["until"].as_u64().is_some_and(|t| t < clock())
}

/// What the developer window's session is made from: the game's window said what the game is
/// and how the level begins. It runs no rules (those are in the game's window).
pub struct Shown {
    pub describe: Value,
    pub scene: Value,
    pub snapshot: Value,
}

impl Backend for Shown {
    fn request(&mut self, req: &Value) -> Result<Value, String> {
        match req["op"].as_str() {
            Some("describe") => Ok(self.describe.clone()),
            Some("scene") => Ok(self.scene.clone()),
            Some("create") => Ok(json!({"ok": true, "snapshot": self.snapshot})),
            op => Err(format!("the developer window does not run the rules ({})", op.unwrap_or("?"))),
        }
    }

    fn label(&self) -> String {
        "the game's window".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two ends joined in memory: what one writes, the other reads.
    fn pair() -> (Arc<Wire>, Arc<Wire>) {
        let (b_in, a_out) = std::io::pipe().unwrap();
        let (a_in, b_out) = std::io::pipe().unwrap();
        (Wire::new(Box::new(a_out), a_in, || {}), Wire::new(Box::new(b_out), b_in, || {}))
    }

    #[test]
    fn a_call_gets_its_own_answer_and_what_came_meanwhile_is_kept() {
        let (tools, game) = pair();
        let g = game.clone();
        let t = std::thread::spawn(move || {
            // the game's side: says something first, then answers the call
            loop {
                let got = g.take();
                if let Some(c) = got.iter().find(|m| m["t"] == "call") {
                    assert_eq!(c["op"], "dispatch");
                    assert_eq!(c["cmd"]["type"], "jump");
                    g.send(&json!({"t": "seen", "tick": 7}));
                    g.send(&json!({"t": "ret", "n": c["n"], "ops": [1, 2]}));
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let r = tools.call("dispatch", json!({"cmd": {"type": "jump"}})).unwrap();
        assert_eq!(r["ops"], json!([1, 2]));
        t.join().unwrap();
        let later = tools.take();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0]["tick"], 7);
    }

    #[test]
    fn a_refusal_is_the_callers_error_and_no_answer_is_not_waited_for_twice() {
        let (tools, game) = pair();
        let g = game.clone();
        let t = std::thread::spawn(move || loop {
            if let Some(c) = g.take().iter().find(|m| m["t"] == "call") {
                g.send(&json!({"t": "ret", "n": c["n"], "err": "no such command"}));
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        });
        assert_eq!(tools.call("dispatch", json!({})).unwrap_err(), "no such command");
        t.join().unwrap();
        // nobody answers now: the first wait is the long one, the next is short
        let a = Instant::now();
        assert!(tools.call("tool_ops", json!({})).is_err());
        let first = a.elapsed();
        let b = Instant::now();
        assert!(tools.call("tool_ops", json!({})).is_err());
        assert!(first >= ANSWER && b.elapsed() < ANSWER / 2);
        drop(game);
    }
}
