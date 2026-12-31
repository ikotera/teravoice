//! クラウドのリアルタイム認識（WebSocket）。Gemini `gemini-transcribe-live-1` と OpenAI `gpt-live-transcribe`。
//!
//! 録音ごとに接続する。接続を待つ間の音声はためておき、つながったら送る。話し始めと終わりは手動で知らせる。
//! 仕様の出典は docs/research/cloud-stt.md。
use crate::http::{Service, provider, refusal};
use crate::{pcm16, tidy};
use base64::Engine as _;
use serde_json::{Value, json};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};
use teravoice_core::audio::{RATE, Resampler, is_voiced};
use teravoice_core::stabilizer::separator;
use teravoice_core::{Engine, EngineEvent, EngineSession, EventSink, Stabilizer};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::{HeaderName, HeaderValue};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, Message as Frame, WebSocket};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(8);
/// 話し終わってから答えを待つ上限。普段は 0.5 秒前後、遅くても 4 秒で届いていた。過ぎたら手元で認識し直す。
const FINISH_TIMEOUT: Duration = Duration::from_secs(5);
/// 受信を待つ時間。この間隔で音声も送る。
const POLL: Duration = Duration::from_millis(30);
/// まとめて送る音声の長さ（0.1 秒）。
const CHUNK: usize = RATE / 10;
/// 最後の結果の後、続きが無いとみなすまで。
const SETTLE: Duration = Duration::from_millis(700);

pub struct Cloud {
    pub service: Service,
    pub key: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// 話す言語（例: `ja-JP`）。
    pub language: String,
    pub min_level_db: f32,
    /// 試験用の接続先。
    pub endpoint: Option<String>,
}

enum Message {
    Audio(Vec<f32>),
    Finish,
    Cancel,
}

struct Session(Sender<Message>);

impl EngineSession for Session {
    fn push(&mut self, samples: &[f32]) {
        let _ = self.0.send(Message::Audio(samples.to_vec()));
    }
    fn finish(self: Box<Self>) {
        let _ = self.0.send(Message::Finish);
    }
    fn cancel(self: Box<Self>) {
        let _ = self.0.send(Message::Cancel);
    }
}

impl Engine for Cloud {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        let (sender, receiver) = channel();
        let (service, key, min_level_db) = (self.service, Arc::clone(&self.key), self.min_level_db);
        let mut protocol: Box<dyn Protocol> = match service {
            Service::OpenAi => Box::new(OpenAi { language: self.language.clone(), resampler: upsampler() }),
            _ => Box::new(Gemini { language: self.language.clone() }),
        };
        let url = self.endpoint.clone().unwrap_or_else(|| protocol.url().into());
        std::thread::spawn(move || {
            let result = key()
                .ok_or_else(|| format!("No API key for {}", service.name()))
                .and_then(|key| connect(service, &url, &key))
                .and_then(|socket| follow(service, protocol.as_mut(), socket, &receiver, &sink, min_level_db));
            match result {
                Ok(true) => sink(EngineEvent::Done),
                Ok(false) => {}
                Err(reason) => sink(EngineEvent::Failed(reason)),
            }
        });
        Box::new(Session(sender))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    /// 音声を送ってよい。
    Ready,
    /// いまの区間の、まだ変わりうる全文。
    Partial(String),
    /// いまの区間の、増えた分。
    Delta(String),
    /// いまの区間の確定した全文。
    Final(String),
    /// これ以上の結果は無い。
    End,
    Error(String),
}

trait Protocol: Send {
    fn url(&self) -> &'static str;
    fn open(&self) -> Vec<Value>;
    /// 音声を送る前に `Ready` を待つか。
    fn waits_for_ready(&self) -> bool;
    fn begin(&self) -> Option<Value>;
    fn audio(&mut self, samples: &[f32]) -> Value;
    fn end(&self) -> Value;
    fn parse(&self, message: &Value) -> Vec<Reply>;
}

fn encode(samples: &[f32]) -> String {
    base64::engine::general_purpose::STANDARD.encode(pcm16(samples))
}

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

struct Gemini {
    language: String,
}

impl Protocol for Gemini {
    fn url(&self) -> &'static str {
        "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
    }
    fn open(&self) -> Vec<Value> {
        vec![json!({"setup": {
            "model": "models/gemini-transcribe-live-1",
            "generationConfig": {"responseModalities": ["TEXT"]},
            "realtimeInputConfig": {"automaticActivityDetection": {"disabled": true}},
            "inputAudioTranscription": {"languageCodes": [self.language]},
        }})]
    }
    fn waits_for_ready(&self) -> bool {
        true
    }
    fn begin(&self) -> Option<Value> {
        Some(json!({"realtimeInput": {"activityStart": {}}}))
    }
    fn audio(&mut self, samples: &[f32]) -> Value {
        json!({"realtimeInput": {"audio": {"data": encode(samples), "mimeType": "audio/pcm;rate=16000"}}})
    }
    fn end(&self) -> Value {
        json!({"realtimeInput": {"activityEnd": {}}})
    }
    fn parse(&self, message: &Value) -> Vec<Reply> {
        let mut replies = Vec::new();
        if message.get("setupComplete").is_some() {
            replies.push(Reply::Ready);
        }
        if let Some(reason) = text_of(&message["error"]["message"]) {
            replies.push(Reply::Error(reason));
        }
        let content = &message["serverContent"];
        replies.extend(text_of(&content["interimInputTranscription"]["text"]).map(Reply::Partial));
        replies.extend(text_of(&content["inputTranscription"]["text"]).map(Reply::Final));
        if content["turnComplete"] == true || content["generationComplete"] == true {
            replies.push(Reply::End);
        }
        replies
    }
}

struct OpenAi {
    language: String,
    resampler: Resampler,
}

/// 16 kHz → 24 kHz。
fn upsampler() -> Resampler {
    Resampler::between(RATE as u32, 24_000)
}

impl Protocol for OpenAi {
    fn url(&self) -> &'static str {
        "wss://api.openai.com/v1/realtime?intent=transcription"
    }
    fn open(&self) -> Vec<Value> {
        // 言語は ISO 639-1（`ja-JP` → `ja`）
        let language = self.language.split('-').next().unwrap_or_default();
        vec![json!({"type": "session.update", "session": {"type": "transcription", "audio": {"input": {
            "format": {"type": "audio/pcm", "rate": 24000},
            "transcription": {"model": "gpt-live-transcribe", "languages": [language], "delay": "low"},
            "turn_detection": null,
        }}}})]
    }
    fn waits_for_ready(&self) -> bool {
        false
    }
    fn begin(&self) -> Option<Value> {
        None
    }
    fn audio(&mut self, samples: &[f32]) -> Value {
        let mut out = Vec::new();
        self.resampler.push(samples, &mut out);
        json!({"type": "input_audio_buffer.append", "audio": encode(&out)})
    }
    fn end(&self) -> Value {
        json!({"type": "input_audio_buffer.commit"})
    }
    fn parse(&self, message: &Value) -> Vec<Reply> {
        let error = || Reply::Error(text_of(&message["error"]["message"]).unwrap_or_else(|| "unknown error".into()));
        match message["type"].as_str().unwrap_or_default() {
            "conversation.item.input_audio_transcription.delta" => {
                text_of(&message["delta"]).map(Reply::Delta).into_iter().collect()
            }
            "conversation.item.input_audio_transcription.completed" => {
                vec![Reply::Final(text_of(&message["transcript"]).unwrap_or_default()), Reply::End]
            }
            "conversation.item.input_audio_transcription.failed" | "error" => vec![error()],
            _ => Vec::new(),
        }
    }
}

struct Socket {
    web: WebSocket<MaybeTlsStream<TcpStream>>,
}

fn connect(service: Service, url: &str, key: &str) -> Result<Socket, String> {
    let name = service.name();
    let unreachable = || format!("{name} could not be reached");
    provider();
    let mut request = url.into_client_request().map_err(|e| e.to_string())?;
    for (header, value) in service.headers(key) {
        let value = HeaderValue::from_str(&value).map_err(|_| format!("{name} refused the API key"))?;
        request.headers_mut().insert(HeaderName::from_static(header), value);
    }
    let host = request.uri().host().unwrap_or_default().to_string();
    let port = request.uri().port_u16().unwrap_or(443);
    let tcp = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|_| unreachable())?
        .find_map(|address| TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).ok())
        .ok_or_else(unreachable)?;
    let control = tcp.try_clone().map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    let _ = control.set_read_timeout(Some(CONNECT_TIMEOUT));
    let _ = control.set_write_timeout(Some(ANSWER_TIMEOUT));
    let (web, _) = tungstenite::client_tls(request, tcp).map_err(|e| match e {
        HandshakeError::Failure(tungstenite::Error::Http(response)) => {
            let body = response.body().as_deref().and_then(|b| serde_json::from_slice(b).ok()).unwrap_or_default();
            refusal(service, response.status().as_u16(), &body)
        }
        _ => unreachable(),
    })?;
    let _ = control.set_read_timeout(Some(POLL));
    Ok(Socket { web })
}

impl Socket {
    fn send(&mut self, service: Service, message: &Value) -> Result<(), String> {
        self.web.send(Frame::text(message.to_string())).map_err(|_| lost(service))
    }

    /// 届いていれば 1 つ受け取る。
    fn receive(&mut self, service: Service) -> Result<Option<Value>, String> {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        match self.web.read() {
            Ok(Frame::Close(frame)) => Err(match frame {
                Some(frame) if !frame.reason.is_empty() => {
                    refusal(service, 400, &json!({"error": {"message": frame.reason.as_str()}}))
                }
                _ => lost(service),
            }),
            Ok(frame @ (Frame::Text(_) | Frame::Binary(_))) => Ok(serde_json::from_slice(&frame.into_data()).ok()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), TimedOut | WouldBlock) => Ok(None),
            Err(_) => Err(lost(service)),
        }
    }
}

fn lost(service: Service) -> String {
    format!("The connection to {} was lost", service.name())
}

/// 1 回の録音の間、音声を送って結果を受け取る。取り消されたら false。
fn follow(
    service: Service,
    protocol: &mut dyn Protocol,
    mut socket: Socket,
    messages: &Receiver<Message>,
    sink: &EventSink,
    min_level_db: f32,
) -> Result<bool, String> {
    let late = || format!("{} did not answer in time", service.name());
    for message in protocol.open() {
        socket.send(service, &message)?;
    }
    let mut ready_by = protocol.waits_for_ready().then(|| Instant::now() + ANSWER_TIMEOUT);
    let mut audio: Vec<f32> = Vec::new();
    let mut sent = 0;
    let mut begun = false;
    let mut finishing = false;
    let mut finished: Option<Instant> = None;
    let mut settle: Option<Instant> = None;
    let mut transcript = Transcript::default();
    loop {
        loop {
            match messages.try_recv() {
                Ok(Message::Audio(samples)) => audio.extend(samples),
                Ok(Message::Finish) => finishing = true,
                Ok(Message::Cancel) | Err(TryRecvError::Disconnected) if !finishing => {
                    let _ = socket.web.close(None);
                    return Ok(false);
                }
                Ok(Message::Cancel) => return Ok(false),
                Err(_) => break,
            }
        }
        if ready_by.is_none() && finished.is_none() {
            if finishing && !is_voiced(&audio, min_level_db) {
                let _ = socket.web.close(None);
                return Ok(true); // 話し声が無い
            }
            while audio.len() - sent >= CHUNK || (finishing && sent < audio.len()) {
                if !std::mem::replace(&mut begun, true)
                    && let Some(message) = protocol.begin()
                {
                    socket.send(service, &message)?;
                }
                let end = (sent + CHUNK).min(audio.len());
                socket.send(service, &protocol.audio(&audio[sent..end]))?;
                sent = end;
            }
            if finishing {
                socket.send(service, &protocol.end())?;
                finished = Some(Instant::now());
            }
        }
        let replies = socket.receive(service)?.map(|m| protocol.parse(&m)).unwrap_or_default();
        for reply in replies {
            match reply {
                Reply::Ready => ready_by = None,
                Reply::Error(reason) => return Err(refusal(service, 400, &json!({"error": {"message": reason}}))),
                Reply::End if finished.is_some() => {
                    settle = Some(if transcript.ended { Instant::now() } else { Instant::now() + SETTLE });
                }
                Reply::End => {}
                Reply::Partial(text) => transcript.partial(&text, sink),
                Reply::Delta(text) => transcript.delta(text, sink),
                Reply::Final(text) => {
                    transcript.confirmed(&text, sink);
                    if finished.is_some() {
                        transcript.ended = true;
                        settle = Some(Instant::now() + SETTLE);
                    }
                }
            }
        }
        let now = Instant::now();
        if settle.is_some_and(|at| now >= at) {
            transcript.close(sink);
            let _ = socket.web.close(None);
            return Ok(true);
        }
        if ready_by.is_some_and(|at| now >= at) || finished.is_some_and(|at| now >= at + FINISH_TIMEOUT) {
            return Err(late());
        }
    }
}

/// 届いた結果を、後から変わらない続きに直す。
#[derive(Default)]
struct Transcript {
    stabilizer: Stabilizer,
    last: String,
    /// まだ確定していない、いまの区間の全文。
    pending: String,
    /// 話し終わった後の確定が届いた。
    ended: bool,
}

impl Transcript {
    fn send(&mut self, text: String, sink: &EventSink) {
        if !text.is_empty() {
            let text = format!("{}{text}", separator(&self.last, &text));
            self.last.clone_from(&text);
            sink(EngineEvent::Append(text));
        }
    }
    fn partial(&mut self, text: &str, sink: &EventSink) {
        self.pending = tidy(text);
        let added = self.stabilizer.update(&self.pending);
        self.send(added, sink);
    }
    fn delta(&mut self, text: String, sink: &EventSink) {
        self.stabilizer.accept(&text);
        if !text.is_empty() {
            self.last.clone_from(&text);
            sink(EngineEvent::Append(text)); // 空白も含めて届くので、足さない
        }
    }
    fn confirmed(&mut self, text: &str, sink: &EventSink) {
        self.pending.clear();
        let added = self.stabilizer.split(&tidy(text));
        self.send(added, sink);
    }
    /// 確定が届かないまま終わったら、最後の暫定の残りを足す。
    fn close(&mut self, sink: &EventSink) {
        if !self.pending.is_empty() {
            let pending = std::mem::take(&mut self.pending);
            let added = self.stabilizer.finish(&pending);
            self.send(added, sink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// 公式資料の形で答える、手元の偽のサーバー。受け取ったメッセージを返す。
    fn serve(script: fn(&Value, usize) -> Vec<Value>, binary: bool) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("空きポート");
        let url = format!("ws://{}/", listener.local_addr().expect("アドレス"));
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("接続");
            let mut web = tungstenite::accept(stream).expect("握手");
            let mut seen: Vec<Value> = Vec::new();
            while let Ok(frame) = web.read() {
                if !frame.is_text() {
                    continue;
                }
                let message: Value = serde_json::from_slice(&frame.into_data()).expect("JSON");
                for answer in script(&message, seen.len()) {
                    let answer = answer.to_string();
                    let frame = if binary { Frame::binary(answer.into_bytes()) } else { Frame::text(answer) };
                    let _ = web.send(frame);
                }
                seen.push(message);
            }
            seen
        });
        (url, server)
    }

    fn speak(service: Service, endpoint: String, silent: bool) -> Vec<EngineEvent> {
        let (out, events) = channel();
        let key = Arc::new(|| Some("test-key".to_string()));
        let engine =
            Cloud { service, key, language: "ja-JP".into(), min_level_db: -50.0, endpoint: Some(endpoint) };
        let mut session = engine.begin(Box::new(move |e| {
            let _ = out.send(e);
        }));
        let gain = if silent { 0.0 } else { 0.1 };
        let mut audio = vec![0.0; RATE / 10];
        audio.extend((0..RATE).map(|i| gain * (i as f32 * 0.08).sin()));
        session.push(&audio);
        std::thread::sleep(Duration::from_millis(300));
        session.finish();
        events.iter().collect()
    }

    fn text(events: &[EngineEvent]) -> String {
        events.iter().filter_map(|e| if let EngineEvent::Append(t) = e { Some(t.as_str()) } else { None }).collect()
    }

    #[test]
    fn gemini_streams_and_confirms() {
        let (url, server) = serve(
            |message, _| {
                let interim = |t: &str| json!({"serverContent": {"interimInputTranscription": {"text": t}}});
                if message.get("setup").is_some() {
                    return vec![json!({"setupComplete": {}})];
                }
                let input = &message["realtimeInput"];
                if input.get("activityStart").is_some() {
                    vec![interim("今日は晴れ"), interim("今日は晴れですが")]
                } else if input.get("activityEnd").is_some() {
                    vec![
                        json!({"serverContent": {"inputTranscription": {"text": "今日は晴れですが、寒いです。"}}}),
                        json!({"serverContent": {"turnComplete": true}}),
                    ]
                } else {
                    vec![]
                }
            },
            true,
        );
        let events = speak(Service::Gemini, url, false);
        assert_eq!(events.first(), Some(&EngineEvent::Append("今日は晴れ".into())));
        assert_eq!(text(&events), "今日は晴れですが、寒いです。");
        assert_eq!(events.last(), Some(&EngineEvent::Done));
        let seen = server.join().expect("サーバー");
        assert_eq!(seen[0]["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"], true);
        assert!(seen[1]["realtimeInput"].get("activityStart").is_some());
        let audio: usize = seen
            .iter()
            .filter_map(|m| m["realtimeInput"]["audio"]["data"].as_str())
            .map(|d| base64::engine::general_purpose::STANDARD.decode(d).expect("base64").len() / 2)
            .sum();
        assert_eq!(audio, RATE + RATE / 10);
        assert!(seen.last().is_some_and(|m| m["realtimeInput"].get("activityEnd").is_some()));
    }

    #[test]
    fn openai_streams_and_confirms() {
        let (url, server) = serve(
            |message, count| match message["type"].as_str() {
                Some("input_audio_buffer.append") if count == 1 => vec![
                    json!({"type": "conversation.item.input_audio_transcription.delta", "item_id": "a", "delta": "今日は"}),
                    json!({"type": "conversation.item.input_audio_transcription.delta", "item_id": "a", "delta": "晴れ"}),
                ],
                Some("input_audio_buffer.commit") => vec![
                    json!({"type": "input_audio_buffer.committed", "item_id": "a"}),
                    json!({"type": "conversation.item.input_audio_transcription.completed", "item_id": "a", "transcript": "今日は晴れです。"}),
                ],
                _ => vec![],
            },
            false,
        );
        let events = speak(Service::OpenAi, url, false);
        let expected = ["今日は", "晴れ", "です。"].map(|t| EngineEvent::Append(t.into()));
        assert_eq!(events, [expected.to_vec(), vec![EngineEvent::Done]].concat());
        let seen = server.join().expect("サーバー");
        let input = &seen[0]["session"]["audio"]["input"];
        assert_eq!((&input["format"]["rate"], &input["turn_detection"]), (&json!(24000), &Value::Null));
        assert_eq!(input["transcription"]["languages"], json!(["ja"]));
    }

    #[test]
    fn silence_is_not_sent_for_recognition() {
        let (url, server) = serve(|_, _| vec![], false);
        assert_eq!(speak(Service::OpenAi, url, true), [EngineEvent::Done]);
        assert!(server.join().expect("サーバー").iter().all(|m| m["type"] != "input_audio_buffer.commit"));
    }

    #[test]
    fn failures_are_reported() {
        let failed = |t: &str| vec![EngineEvent::Failed(t.into())];
        let (url, _server) = serve(|_, _| vec![json!({"type": "error", "error": {"message": "Bad session"}})], false);
        assert_eq!(speak(Service::OpenAi, url, false), failed("OpenAI: Bad session"));
        assert_eq!(speak(Service::Gemini, "ws://127.0.0.1:1/".into(), false), failed("Gemini could not be reached"));
    }
}
