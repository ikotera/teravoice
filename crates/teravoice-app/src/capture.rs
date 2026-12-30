//! 1 回の録音。マイクを開き、16 kHz に変換してエンジンに渡す。録音ごとに 1 スレッド。
use crate::controller::Message;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use teravoice_core::audio::{RATE, Resampler, peak_db};
use teravoice_core::session::SessionId;
use teravoice_core::{EngineEvent, EngineSession};
use teravoice_mac::mic;

/// 離した後も少しだけ録り、語尾が切れるのを防ぐ。
const TAIL: Duration = Duration::from_millis(200);

enum Signal {
    Audio(Vec<f32>),
    Finish,
    Cancel,
}

pub struct Capture(Sender<Signal>);

impl Capture {
    pub fn finish(&self) {
        let _ = self.0.send(Signal::Finish);
    }
    pub fn cancel(&self) {
        let _ = self.0.send(Signal::Cancel);
    }
}

/// 記録用の数値。
#[derive(Debug)]
pub struct Stats {
    /// 押してから最初の音声が届くまで。
    pub first_audio: Option<Duration>,
    pub seconds: f32,
    pub peak_db: f32,
}

pub fn start(
    id: SessionId,
    pressed: Instant,
    play: Option<PathBuf>,
    microphone: String,
    session: Box<dyn EngineSession>,
    controller: Sender<Message>,
) -> Capture {
    let (sender, receiver) = channel();
    let audio = sender.clone();
    std::thread::spawn(move || {
        let on_audio = move |samples| {
            let _ = audio.send(Signal::Audio(samples));
        };
        let opened = match play {
            Some(path) => play_file(path, on_audio).map(|()| (None, RATE as u32)),
            None => mic::open(&microphone, on_audio).map(|m| {
                let rate = m.rate;
                (Some(m), rate)
            }),
        };
        match opened {
            Ok((microphone, rate)) => {
                let stats = run(&receiver, session, rate, pressed);
                drop(microphone);
                let _ = controller.send(Message::Captured(id, stats));
            }
            Err(reason) => {
                session.cancel();
                let _ = controller.send(Message::Engine(id, EngineEvent::Failed(format!("Microphone: {reason}"))));
            }
        }
    });
    Capture(sender)
}

fn run(signals: &Receiver<Signal>, mut session: Box<dyn EngineSession>, rate: u32, pressed: Instant) -> Stats {
    let mut resampler = Resampler::new(rate);
    let mut stats = Stats { first_audio: None, seconds: 0.0, peak_db: -120.0 };
    let mut samples = Vec::new();
    let mut deadline: Option<Instant> = None;
    loop {
        let signal = match deadline {
            None => signals.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => signals.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        match signal {
            Ok(Signal::Audio(audio)) => {
                stats.first_audio.get_or_insert_with(|| pressed.elapsed());
                samples.clear();
                resampler.push(&audio, &mut samples);
                stats.seconds += samples.len() as f32 / RATE as f32;
                stats.peak_db = stats.peak_db.max(peak_db(&samples));
                session.push(&samples);
                if deadline.is_some_and(|at| Instant::now() >= at) {
                    session.finish();
                    return stats;
                }
            }
            Ok(Signal::Finish) => deadline = deadline.or(Some(Instant::now() + TAIL)),
            Err(RecvTimeoutError::Timeout) => {
                session.finish();
                return stats;
            }
            Ok(Signal::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                session.cancel();
                return stats;
            }
        }
    }
}

fn play_file(path: PathBuf, on_audio: impl Fn(Vec<f32>) + Send + 'static) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let samples: Vec<f32> =
        bytes.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
    std::thread::spawn(move || {
        // 負荷が高いと短い待ちが数倍に延びるので、待った回数ではなく経過時間に合わせる
        let started = Instant::now();
        for (i, part) in samples.chunks(RATE / 50).enumerate() {
            std::thread::sleep((Duration::from_millis(20) * (i as u32 + 1)).saturating_sub(started.elapsed()));
            on_audio(part.to_vec());
        }
    });
    Ok(())
}
