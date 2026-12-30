//! マイク。録音する間だけ開き、`Microphone` を破棄すると閉じる。
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use objc2::rc::Retained;
use objc2_foundation::NSString;
use std::ptr::null;

use crate::ffi::{self, AudioPropertyAddress};

pub struct Microphone {
    _stream: Stream,
    pub rate: u32,
}

struct Input {
    name: String,
    uid: String,
}

/// 使える入力機器の名前。
pub fn names() -> Vec<String> {
    inputs().into_iter().map(|i| i.name).collect()
}

/// 入力機器の一覧。cpal の一覧は機器を実際に開くので（許可が要り、応答を待って止まることがある）、
/// CoreAudio の属性だけを読む。
fn inputs() -> Vec<Input> {
    const SYSTEM: u32 = 1; // kAudioObjectSystemObject
    let devices = read(SYSTEM, b"dev#", b"glob");
    let (devices, _) = devices.as_chunks::<4>();
    devices
        .iter()
        .map(|id| u32::from_ne_bytes(*id))
        .filter(|id| !read(*id, b"stm#", b"inpt").is_empty()) // 入力のある機器だけ
        .filter_map(|id| Some(Input { name: read_string(id, b"lnam")?, uid: read_string(id, b"uid ")? }))
        .collect()
}

fn read(object: u32, selector: &[u8; 4], scope: &[u8; 4]) -> Vec<u8> {
    let address =
        AudioPropertyAddress { selector: u32::from_be_bytes(*selector), scope: u32::from_be_bytes(*scope), element: 0 };
    let mut size = 0;
    // SAFETY: 公開 API。大きさを聞き、その分の領域に書かせる。
    unsafe {
        if ffi::AudioObjectGetPropertyDataSize(object, &address, 0, null(), &mut size) != 0 {
            return Vec::new();
        }
        let mut data = vec![0_u8; size as usize];
        if ffi::AudioObjectGetPropertyData(object, &address, 0, null(), &mut size, data.as_mut_ptr().cast()) != 0 {
            return Vec::new();
        }
        data.truncate(size as usize);
        data
    }
}

fn read_string(object: u32, selector: &[u8; 4]) -> Option<String> {
    let pointer = usize::from_ne_bytes(read(object, selector, b"glob").try_into().ok()?);
    // SAFETY: この属性は、呼び出し側が解放する CFString（NSString と互換）を 1 つ返す。
    unsafe { Retained::from_raw(pointer as *mut NSString) }.map(|s| s.to_string())
}

/// 入力機器を開く。`name` が空か、その名前の機器が無ければ、macOS の既定の入力を使う。`on_audio` は音声のスレッドで、モノラルにした音声を受け取る（待たせないこと）。
pub fn open(name: &str, mut on_audio: impl FnMut(Vec<f32>) + Send + 'static) -> Result<Microphone, String> {
    let host = cpal::default_host();
    let named = || {
        let uid = inputs().into_iter().find(|i| i.name == name)?.uid;
        host.devices().ok()?.find(|d| d.id().is_ok_and(|id| id.1 == uid))
    };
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
