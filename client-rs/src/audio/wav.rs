//! 极简 WAV 读写：仅支持 16-bit PCM（读取时兼容单/双声道并重采样到 48 kHz）。

use std::fs;
use std::path::Path;

pub const SAMPLE_RATE: u32 = 48_000;

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    data.get(offset..offset + 2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    data.get(offset..offset + 4).map(|bytes| {
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    })
}

/// 读取 WAV 文件，混为单声道并重采样到 48 kHz。
pub fn read_wav_48k_mono(path: &Path) -> Result<Vec<i16>, String> {
    let data = fs::read(path).map_err(|err| format!("读取音频文件失败：{err}"))?;
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("不是有效的 WAV 文件".to_string());
    }
    let mut offset = 12usize;
    let mut channels = 1u16;
    let mut source_rate = SAMPLE_RATE;
    let mut bits = 16u16;
    let mut payload: Option<&[u8]> = None;
    while offset + 8 <= data.len() {
        let id = &data[offset..offset + 4];
        let size = u32_at(&data, offset + 4).unwrap_or(0) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(size).min(data.len());
        match id {
            b"fmt " => {
                channels = u16_at(&data, body_start + 2).unwrap_or(1).max(1);
                source_rate = u32_at(&data, body_start + 4).unwrap_or(SAMPLE_RATE).max(1);
                bits = u16_at(&data, body_start + 14).unwrap_or(16);
            }
            b"data" => payload = Some(&data[body_start..body_end]),
            _ => {}
        }
        offset = body_start + size + (size & 1);
    }
    let payload = payload.ok_or_else(|| "WAV 缺少音频数据".to_string())?;
    if bits != 16 {
        return Err(format!("仅支持 16-bit WAV，当前 {bits}-bit"));
    }
    let channels = channels as usize;
    let frame_count = payload.len() / (channels * 2);
    let mut mono = Vec::with_capacity(frame_count);
    for frame in 0..frame_count {
        let mut sum = 0i32;
        for channel in 0..channels {
            let index = (frame * channels + channel) * 2;
            let sample = i16::from_le_bytes([payload[index], payload[index + 1]]);
            sum += sample as i32;
        }
        mono.push((sum / channels as i32) as i16);
    }
    if source_rate == SAMPLE_RATE {
        return Ok(mono);
    }
    // 线性重采样到 48 kHz
    let ratio = SAMPLE_RATE as f64 / source_rate as f64;
    let out_len = (mono.len() as f64 * ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 / ratio;
        let base = position.floor() as usize;
        let frac = position - base as f64;
        let a = *mono.get(base).unwrap_or(&0) as f64;
        let b = *mono.get(base + 1).unwrap_or(&(a as i16)) as f64;
        out.push((a + (b - a) * frac) as i16);
    }
    Ok(out)
}

/// 写出 48 kHz 单声道 16-bit WAV。
pub fn write_wav(path: &Path, samples: &[i16]) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, out).map_err(|err| format!("写入音频文件失败：{err}"))
}
