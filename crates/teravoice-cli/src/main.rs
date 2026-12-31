//! 音声ファイル（WAV）を話しているのと同じ速さで流し、確定した文字と時刻を出す。
//!
//!   teravoice-cli kanaria <speech の実行ファイル> <WAV>...
//!   teravoice-cli apple <teravoice-apple の実行ファイル> <WAV>...
//!   TERAVOICE_API_KEY=… teravoice-cli gemini|openai - <WAV>...   （本物の API を呼ぶ。料金がかかる）
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use teravoice_core::audio::Resampler;
use teravoice_core::{Engine, EngineEvent};
use teravoice_engines::{Apple, Cloud, Kanaria, Options, Service};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (name, program, files) = (args.next(), args.next().unwrap_or_default(), args.collect::<Vec<_>>());
    let engine: Box<dyn Engine> = match name.as_deref() {
        Some("kanaria") => Box::new(Kanaria::new(Options { program: program.into(), min_level_db: -50.0 })),
        Some("apple") => Box::new(Apple { program: program.into(), language: "ja-JP".into() }),
        Some(cloud @ ("gemini" | "openai")) => Box::new(Cloud {
            service: if cloud == "gemini" { Service::Gemini } else { Service::OpenAi },
            key: Arc::new(|| std::env::var("TERAVOICE_API_KEY").ok()),
            language: "ja-JP".into(),
            min_level_db: -50.0,
            endpoint: None,
        }),
        _ => {
            eprintln!("usage: teravoice-cli kanaria|apple|gemini|openai <program> <file.wav>...");
            return ExitCode::from(2);
        }
    };
    let mut code = ExitCode::SUCCESS;
    for file in &files {
        println!("== {}", Path::new(file).file_name().unwrap_or_default().to_string_lossy());
        if let Err(error) = play(engine.as_ref(), file) {
            eprintln!("{error}");
            code = ExitCode::FAILURE;
        }
    }
    engine.shutdown();
    code
}

fn read(file: &str) -> Result<Vec<f32>, String> {
    let mut wav = hound::WavReader::open(file).map_err(|e| e.to_string())?;
    let spec = wav.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1_i64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().map(|s| s.map(|s| s as f32 * scale)).collect::<Result<_, _>>()
        }
    }
    .map_err(|e| e.to_string())?;
    let channels = usize::from(spec.channels);
    let mono: Vec<f32> = samples.chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect();
    let mut out = Vec::new();
    Resampler::new(spec.sample_rate).push(&mono, &mut out);
    Ok(out)
}

fn play(engine: &dyn Engine, file: &str) -> Result<(), String> {
    let audio = read(file)?;
    let (sender, events) = channel();
    let started = Instant::now();
    let mut session = engine.begin(Box::new(move |event| {
        let _ = sender.send((started.elapsed(), event));
    }));
    let step = teravoice_core::audio::RATE / 50;
    for (i, part) in audio.chunks(step).enumerate() {
        std::thread::sleep((Duration::from_millis(20) * (i as u32 + 1)).saturating_sub(started.elapsed()));
        session.push(part);
    }
    let spoken = started.elapsed();
    session.finish();
    let mut text = String::new();
    for (at, event) in events {
        match event {
            EngineEvent::Append(part) => {
                println!("{:6.2}  {part}", at.as_secs_f32());
                text.push_str(&part);
            }
            EngineEvent::Notice(text) => println!("{:6.2}  [{text}]", at.as_secs_f32()),
            EngineEvent::Done => {
                println!("{:6.2}  done, {:.2} s after the end", at.as_secs_f32(), (at - spoken).as_secs_f32());
                println!("        {text}");
                return Ok(());
            }
            EngineEvent::Revise(revised) => text = revised,
            EngineEvent::Failed(reason) => return Err(reason),
        }
    }
    Err("the engine ended without a result".into())
}
