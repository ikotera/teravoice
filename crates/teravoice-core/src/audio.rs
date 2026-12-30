//! 音声の前処理: 16 kHz への変換、無音の判定、長い録音の区切り。

/// 認識に使う標本化周波数。
pub const RATE: usize = 16_000;
const FRAME: usize = RATE * 30 / 1000;

/// 標本化周波数を、少しずつ変換する（窓付き sinc）。
pub struct Resampler {
    from: usize,
    step: usize,
    phases: Vec<Option<Vec<f32>>>,
    half: usize,
    cutoff: f64,
    input: Vec<f32>,
    /// `input[0]` の、録音の先頭からの位置。
    origin: usize,
    produced: usize,
}

impl Resampler {
    pub fn new(from: u32) -> Self {
        Self::between(from, RATE as u32)
    }

    pub fn between(from: u32, to: u32) -> Self {
        let (from, to) = (from.max(1) as usize, to.max(1) as usize);
        let divisor = gcd(from, to);
        let cutoff = (to as f64 / from as f64).min(1.0) * 0.94;
        let half = (12.0 / cutoff).ceil() as usize;
        Self {
            from: from / divisor,
            step: to / divisor,
            phases: vec![None; to / divisor],
            half,
            cutoff,
            input: vec![0.0; half], // 先頭より前は無音とみなす
            origin: 0,
            produced: 0,
        }
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if self.from == self.step {
            out.extend_from_slice(samples);
            return;
        }
        self.input.extend_from_slice(samples);
        loop {
            // 出力 n の入力での位置は n * from / step。input は half だけ前から始まる
            let position = self.produced * self.from;
            let (whole, phase) = (position / self.step, position % self.step);
            let start = whole - self.origin; // = (whole - half) + half - origin
            let taps = 2 * self.half + 1;
            if start + taps > self.input.len() {
                break;
            }
            let (half, cutoff, step) = (self.half, self.cutoff, self.step);
            let kernel = self.phases[phase].get_or_insert_with(|| kernel(half, cutoff, phase as f64 / step as f64));
            out.push(self.input[start..start + taps].iter().zip(kernel).map(|(x, k)| x * *k).sum());
            self.produced += 1;
        }
        let used = (self.produced * self.from / self.step - self.origin).min(self.input.len());
        self.input.drain(..used);
        self.origin += used;
    }
}

fn kernel(half: usize, cutoff: f64, fraction: f64) -> Vec<f32> {
    use std::f64::consts::PI;
    let mut taps: Vec<f64> = (0..=2 * half)
        .map(|i| {
            let x = i as f64 - half as f64 - fraction;
            let sinc = if x.abs() < 1e-9 { cutoff } else { (PI * cutoff * x).sin() / (PI * x) };
            let window = 0.5 + 0.5 * (PI * x / (half as f64 + 1.0)).cos();
            sinc * window
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps.into_iter().map(|t| t as f32).collect()
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn levels(samples: &[f32]) -> Vec<f32> {
    samples.chunks(FRAME).map(|f| (f.iter().map(|x| x * x).sum::<f32>() / f.len() as f32).sqrt()).collect()
}

/// 30 ms ごとの大きさの最大値（dBFS）。
pub fn peak_db(samples: &[f32]) -> f32 {
    20.0 * levels(samples).into_iter().fold(1e-6, f32::max).log10()
}

/// 話し声が入っているか。弱い雑音だけの音声を認識すると、無い言葉が出ることがある（実測）ので、その前に調べる。
/// 一定の大きさの雑音を除くため、いちばん大きい所がいちばん静かな所の 2 倍以上あることも条件にする。
pub fn is_voiced(samples: &[f32], min_db: f32) -> bool {
    let levels = levels(samples);
    let peak = levels.iter().copied().fold(0.0, f32::max);
    let floor = levels.iter().copied().fold(f32::MAX, f32::min);
    20.0 * peak.max(1e-6).log10() >= min_db && peak >= floor * 2.0
}

/// これより長くなったら、話の切れ目で区切る。
const CUT_AT_PAUSE: usize = RATE * 12;
/// 切れ目が無くても、これより長くなったら最も静かな所で区切る（Kanaria が一度に認識するのは 30 秒まで）。
const CUT_ANYWAY: usize = RATE * 25;
const PAUSE_FRAMES: usize = 17; // 約 0.5 秒

/// 長い録音を区切る位置。まだ区切らなくてよければ None。
pub fn cut_point(samples: &[f32]) -> Option<usize> {
    if samples.len() < CUT_AT_PAUSE {
        return None;
    }
    let levels = levels(samples);
    let quiet = levels.iter().copied().fold(0.0, f32::max) * 0.06;
    let first = RATE * 4 / FRAME;
    // いちばん後ろの、0.5 秒以上の切れ目の真ん中
    let mut end = levels.len();
    while end > first {
        if levels[end - 1] > quiet {
            end -= 1;
            continue;
        }
        let mut start = end;
        while start > first && levels[start - 1] <= quiet {
            start -= 1;
        }
        if end - start >= PAUSE_FRAMES {
            return Some((start + end) / 2 * FRAME);
        }
        end = start;
    }
    if samples.len() < CUT_ANYWAY {
        return None;
    }
    let (from, to) = (levels.len() - RATE * 10 / FRAME, levels.len() - RATE / 2 / FRAME);
    (from..to)
        .min_by(|a, b| {
            let around = |i: usize| levels[i - 3..=i + 3].iter().sum::<f32>();
            around(*a).total_cmp(&around(*b))
        })
        .map(|i| i * FRAME + FRAME / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: usize, hz: f32, seconds: f32, gain: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| gain * (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin())
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn resampling_keeps_speech_and_removes_what_would_alias() {
        for rate in [44_100, 48_000, 24_000, 96_000, 8_000] {
            let mut out = Vec::new();
            let mut r = Resampler::new(rate);
            for part in tone(rate as usize, 1_000.0, 1.0, 0.5).chunks(441) {
                r.push(part, &mut out);
            }
            assert!((15_900..=16_000).contains(&out.len()), "{rate}: {}", out.len());
            let expected = tone(RATE, 1_000.0, 1.0, 0.5);
            let worst = out.iter().zip(&expected).skip(200).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 0.01, "{rate}: {worst}");
        }
        let mut out = Vec::new();
        Resampler::new(48_000).push(&tone(48_000, 11_000.0, 1.0, 0.5), &mut out);
        assert!(rms(&out[200..]) < 0.002, "{}", rms(&out[200..]));
    }

    #[test]
    fn resampling_does_not_depend_on_the_chunk_size() {
        let input = tone(44_100, 700.0, 0.5, 0.3);
        let (mut whole, mut parts) = (Vec::new(), Vec::new());
        Resampler::new(44_100).push(&input, &mut whole);
        let mut r = Resampler::new(44_100);
        input.chunks(7).for_each(|c| r.push(c, &mut parts));
        assert_eq!(whole, parts);
    }

    #[test]
    fn silence_and_steady_noise_are_not_speech() {
        assert!(!is_voiced(&[], -50.0));
        assert!(!is_voiced(&vec![0.0; RATE], -50.0));
        assert!(!is_voiced(&tone(RATE, 200.0, 1.0, 0.002), -50.0)); // 弱い
        assert!(!is_voiced(&tone(RATE, 200.0, 1.0, 0.05), -50.0)); // 一定
        let mut speech = vec![0.0005; RATE / 2];
        speech.extend(tone(RATE, 200.0, 0.4, 0.05));
        assert!(is_voiced(&speech, -50.0));
    }

    #[test]
    fn long_audio_is_cut_at_the_last_pause() {
        let mut audio = tone(RATE, 200.0, 6.0, 0.1);
        audio.extend(vec![0.0; RATE]);
        assert_eq!(cut_point(&audio), None); // まだ短い
        audio.extend(tone(RATE, 200.0, 6.0, 0.1));
        let cut = cut_point(&audio).expect("切れ目がある");
        assert!((RATE * 6..RATE * 7).contains(&cut), "{cut}");
    }

    #[test]
    fn audio_without_a_pause_is_cut_at_its_quietest_place() {
        assert_eq!(cut_point(&tone(RATE, 200.0, 20.0, 0.1)), None);
        let mut audio = tone(RATE, 200.0, 19.0, 0.1);
        audio.extend(tone(RATE, 200.0, 0.3, 0.02));
        audio.extend(tone(RATE, 200.0, 6.0, 0.1));
        let cut = cut_point(&audio).expect("区切る");
        assert!((RATE * 19..=RATE * 193 / 10).contains(&cut), "{cut}");
    }
}
