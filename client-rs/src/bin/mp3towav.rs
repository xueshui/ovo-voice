//! 开发用工具：把 D:\Documents\录音 下的 MP3 转成 48 kHz 单声道 WAV，供语音链路自测使用。
//! 用法：cargo run --release --bin mp3towav -- <input.mp3> <output.wav>

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("用法：mp3towav <input.mp3> <output.wav>");
        std::process::exit(2);
    }
    if let Err(err) = convert(&args[1], &args[2]) {
        eprintln!("转换失败：{err}");
        std::process::exit(1);
    }
}

fn convert(input: &str, output: &str) -> Result<(), String> {
    let file = File::open(input).map_err(|err| format!("打开输入失败：{err}"))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = Path::new(input).extension().and_then(|value| value.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| format!("解析音频失败：{err}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "没有可解码的音轨".to_string())?
        .clone();
    let sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|err| format!("创建解码器失败：{err}"))?;

    let mut mono: Vec<i16> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(_) => break,
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(_) => continue,
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        for frame in buffer.samples().chunks(channels) {
            let sum: f32 = frame.iter().sum();
            let value = (sum / channels as f32).clamp(-1.0, 1.0);
            mono.push((value * 32767.0) as i16);
        }
    }
    if mono.is_empty() {
        return Err("解码结果为空".to_string());
    }
    let samples = if sample_rate == 48_000 {
        mono
    } else {
        resample(&mono, sample_rate, 48_000)
    };
    ovo_client::audio::wav::write_wav(Path::new(output), &samples)
}

fn resample(input: &[i16], from: u32, to: u32) -> Vec<i16> {
    let ratio = to as f64 / from as f64;
    let out_len = (input.len() as f64 * ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 / ratio;
        let base = position.floor() as usize;
        let frac = position - base as f64;
        let a = *input.get(base).unwrap_or(&0) as f64;
        let b = *input.get(base + 1).unwrap_or(&(a as i16)) as f64;
        out.push((a + (b - a) * frac) as i16);
    }
    out
}
