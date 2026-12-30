//! `speech worker`（speech.cpp、JSON Lines）の子プロセス 1 つ。終わらせればモデルのメモリは OS が全部回収する。
use base64::Engine as _;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub const MODEL: &str = "kanaria-v1.0";
const PROTOCOL: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Gpu,
    Cpu,
}

pub struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    requests: u64,
    pub device: Device,
}

pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env("SPEECH_NO_UPDATE_CHECK", "1").stdin(Stdio::null()).stderr(Stdio::null());
    command
}

impl Worker {
    /// 起動し、モデルを読み込んで使えるようになるまで待つ。
    pub fn start(program: &Path, device: Device, timeout: Duration) -> Result<Self, String> {
        let mut command = command(program);
        command.args(["worker", MODEL, "--device", if device == Device::Gpu { "auto" } else { "cpu" }]);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start the Kanaria engine: {e}"))?;
        let (sender, lines) = channel();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        let stdin = child.stdin.take();
        let mut worker = Self { child, stdin, lines, requests: 0, device };
        let ready = worker.next(Instant::now() + timeout)?;
        match (ready["type"].as_str(), ready["protocol"].as_u64()) {
            (Some("ready"), Some(PROTOCOL)) => Ok(worker),
            (Some("ready"), other) => Err(format!("unsupported engine protocol {other:?}")),
            _ => Err(reason(&ready)),
        }
    }

    /// 音声（16 kHz モノラル）を認識する。Err ならこのワーカーは使い続けられない。
    pub fn recognize(&mut self, samples: &[f32]) -> Result<String, String> {
        self.requests += 1;
        let id = self.requests.to_string();
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            pcm.extend_from_slice(&((sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
        }
        let pcm = base64::engine::general_purpose::STANDARD.encode(pcm);
        let request = format!(
            "{}\n{}\n",
            json!({"type": "chunk", "id": id, "seq": 0, "pcm": pcm}),
            json!({"type": "transcribe", "id": id, "sample_rate": teravoice_core::audio::RATE}),
        );
        let stdin = self.stdin.as_mut().ok_or("the Kanaria engine has stopped")?;
        stdin
            .write_all(request.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|_| "the Kanaria engine stopped unexpectedly".to_string())?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let answer = self.next(deadline)?;
            match answer["type"].as_str() {
                Some("progress") => {}
                Some("end") if answer["id"] == id.as_str() => {
                    return answer["text"].as_str().map(str::to_owned).ok_or_else(|| "the engine sent no text".into());
                }
                _ => return Err(reason(&answer)),
            }
        }
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn next(&mut self, deadline: Instant) -> Result<Value, String> {
        match self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => serde_json::from_str(&line).map_err(|_| "the engine sent an unreadable answer".into()),
            Err(RecvTimeoutError::Timeout) => Err("the Kanaria engine did not answer in time".into()),
            Err(RecvTimeoutError::Disconnected) => Err("the Kanaria engine stopped unexpectedly".into()),
        }
    }
}

fn reason(answer: &Value) -> String {
    answer["error"]["message"].as_str().unwrap_or("the engine sent an unexpected answer").into()
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stdin = None; // 入力を閉じると、自分で終わる
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
