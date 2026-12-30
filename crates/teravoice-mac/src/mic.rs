//! マイク。録音する間だけ開き、`Microphone` を破棄すると閉じる。
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

pub struct Microphone {
    _stream: Stream,
    pub rate: u32,
}

/// 使える入力機器の名前。
pub fn names() -> Vec<String> {
    let devices = cpal::default_host().input_devices();
    devices.into_iter().flatten().filter_map(|d| name_of(&d)).collect()
}

fn name_of(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// 入力機器を開く。`name` が空か、その名前の機器が無ければ、macOS の既定の入力を使う。`on_audio` は音声のスレッドで、モノラルにした音声を受け取る（待たせないこと）。
pub fn open(name: &str, mut on_audio: impl FnMut(Vec<f32>) + Send + 'static) -> Result<Microphone, String> {
    let host = cpal::default_host();
    let named = || host.input_devices().ok()?.find(|d| name_of(d).as_deref() == Some(name));
    let chosen = if name.is_empty() { None } else { named() };
    let device = chosen.or_else(|| host.default_input_device()).ok_or("no microphone was found")?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let (rate, channels) = (config.sample_rate, usize::from(config.channels.max(1)));
    // 途中で機器が外れた場合など。音声が止まるだけなので、その時点までの分を認識する
    let on_error = |_| {};
    let stream = match supported.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _: &_| on_audio(mono(data, channels, |x| x)),
            on_error,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _: &_| on_audio(mono(data, channels, |x| f32::from(x) / 32768.0)),
            on_error,
            None,
        ),
        other => return Err(format!("the microphone uses an unsupported format ({other})")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Microphone { _stream: stream, rate })
}

fn mono<T: Copy>(data: &[T], channels: usize, convert: impl Fn(T) -> f32) -> Vec<f32> {
    data.chunks(channels).map(|frame| frame.iter().map(|x| convert(*x)).sum::<f32>() / channels as f32).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn channels_are_averaged() {
        assert_eq!(super::mono(&[0.5_f32, -0.5, 1.0, 0.0], 2, |x| x), [0.0, 0.5]);
    }
}
