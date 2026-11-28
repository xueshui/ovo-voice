use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub struct Capture {
    pub stop: Arc<AtomicBool>,
    pub queue: Arc<Mutex<VecDeque<i16>>>,
    pub device_name: String,
    pub sample_rate: u32,
}

pub struct Playback {
    pub stop: Arc<AtomicBool>,
    pub queue: Arc<Mutex<VecDeque<i16>>>,
    pub device_name: String,
    pub sample_rate: u32,
    pub underruns: Arc<AtomicU64>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn list_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            if let Ok(name) = device.name() {
                inputs.push(name);
            }
        }
    }
    if let Ok(devices) = host.output_devices() {
        for device in devices {
            if let Ok(name) = device.name() {
                outputs.push(name);
            }
        }
    }
    (inputs, outputs)
}

fn find_input(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Ok(devices) = host.input_devices() {
            for device in devices {
                if device.name().map(|n| n == name).unwrap_or(false) {
                    return Some(device);
                }
            }
        }
    }
    host.default_input_device()
}

fn find_output(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Ok(devices) = host.output_devices() {
            for device in devices {
                if device.name().map(|n| n == name).unwrap_or(false) {
                    return Some(device);
                }
            }
        }
    }
    host.default_output_device()
}

struct UpResampler {
    inv_step: f32,
    acc: f32,
    last: f32,
    initialized: bool,
}

impl UpResampler {
    fn new(in_rate: u32) -> Self {
        Self {
            inv_step: 48_000.0 / in_rate.max(1) as f32,
            acc: 0.0,
            last: 0.0,
            initialized: false,
        }
    }

    fn push(&mut self, sample: f32, queue: &mut VecDeque<i16>) {
        if !self.initialized {
            self.last = sample;
            self.initialized = true;
            return;
        }
        while self.acc < 1.0 {
            let value = self.last + (sample - self.last) * self.acc;
            if queue.len() < 48_000 {
                queue.push_back((value.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            self.acc += self.inv_step;
        }
        self.acc -= 1.0;
        self.last = sample;
    }
}

pub fn start_capture(
    device_name: &str,
    on_error: Option<Box<dyn Fn(String) + Send>>,
) -> Result<Capture, String> {
    let device = find_input(device_name).ok_or_else(|| "未找到麦克风设备".to_string())?;
    let name = device.name().unwrap_or_else(|_| "麦克风".to_string());
    let supported = device
        .default_input_config()
        .map_err(|err| format!("读取麦克风配置失败：{err}"))?;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.config();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0;
    let queue = Arc::new(Mutex::new(VecDeque::<i16>::with_capacity(48_000)));
    let stop = Arc::new(AtomicBool::new(false));
    let queue_cb = queue.clone();
    let stop_cb = stop.clone();

    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let queue_thread = queue_cb.clone();
    let stop_thread = stop_cb.clone();
    std::thread::Builder::new()
        .name("ovo-capture".into())
        .spawn(move || {
            let mut resampler = UpResampler::new(sample_rate);
            let stream_result = match sample_format {
                cpal::SampleFormat::F32 => {
                    let q = queue_thread.clone();
                    device.build_input_stream(
                        &config,
                        move |data: &[f32], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks(channels.max(1)) {
                                let sum: f32 = frame.iter().sum();
                                resampler.push(sum / channels.max(1) as f32, &mut queue);
                            }
                        },
                        move |err| eprintln!("麦克风采集异常：{err}"),
                        None,
                    )
                }
                cpal::SampleFormat::I16 => {
                    let q = queue_thread.clone();
                    device.build_input_stream(
                        &config,
                        move |data: &[i16], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks(channels.max(1)) {
                                let sum: i32 = frame.iter().map(|v| *v as i32).sum();
                                let sample = sum as f32 / channels.max(1) as f32 / 32768.0;
                                resampler.push(sample, &mut queue);
                            }
                        },
                        move |err| eprintln!("麦克风采集异常：{err}"),
                        None,
                    )
                }
                cpal::SampleFormat::U16 => {
                    let q = queue_thread.clone();
                    device.build_input_stream(
                        &config,
                        move |data: &[u16], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks(channels.max(1)) {
                                let sum: i32 = frame.iter().map(|v| *v as i32 - 32768).sum();
                                let sample = sum as f32 / channels.max(1) as f32 / 32768.0;
                                resampler.push(sample, &mut queue);
                            }
                        },
                        move |err| eprintln!("麦克风采集异常：{err}"),
                        None,
                    )
                }
                _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
            };
            match stream_result {
                Ok(stream) => {
                    if stream.play().is_err() {
                        let _ = tx.send(Err("启动麦克风采集失败".to_string()));
                        return;
                    }
                    let _ = tx.send(Ok(()));
                    while !stop_thread.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    drop(stream);
                }
                Err(err) => {
                    let _ = tx.send(Err(format!("创建麦克风采集流失败：{err}")));
                }
            }
        })
        .map_err(|err| format!("启动采集线程失败：{err}"))?;

    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(())) => Ok(Capture {
            stop,
            queue,
            device_name: name,
            sample_rate,
        }),
        Ok(Err(err)) => Err(err),
        Err(_) => Err("麦克风启动超时".to_string()),
    }
}

pub fn start_playback(device_name: &str, buffer_ms: u32) -> Result<Playback, String> {
    let device = find_output(device_name).ok_or_else(|| "未找到扬声器设备".to_string())?;
    let name = device.name().unwrap_or_else(|_| "扬声器".to_string());
    let supported = device
        .default_output_config()
        .map_err(|err| format!("读取扬声器配置失败：{err}"))?;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.config();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0;
    let queue = Arc::new(Mutex::new(VecDeque::<i16>::with_capacity(48_000)));
    {
        let mut q = queue.lock().unwrap();
        for _ in 0..(48 * buffer_ms as usize) {
            q.push_back(0);
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let underruns = Arc::new(AtomicU64::new(0));
    let queue_cb = queue.clone();
    let stop_cb = stop.clone();
    let underrun_cb = underruns.clone();

    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("ovo-playback".into())
        .spawn(move || {
            let mut resampler = OutResampler::new(sample_rate);
            let stream_result = match sample_format {
                cpal::SampleFormat::F32 => {
                    let q = queue_cb.clone();
                    let u = underrun_cb.clone();
                    device.build_output_stream(
                        &config,
                        move |data: &mut [f32], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks_mut(channels.max(1)) {
                                if queue.is_empty() {
                                    u.fetch_add(1, Ordering::Relaxed);
                                }
                                let sample = resampler.next(&mut queue);
                                for out in frame.iter_mut() {
                                    *out = sample;
                                }
                            }
                        },
                        move |err| eprintln!("扬声器播放异常：{err}"),
                        None,
                    )
                }
                cpal::SampleFormat::I16 => {
                    let q = queue_cb.clone();
                    let u = underrun_cb.clone();
                    device.build_output_stream(
                        &config,
                        move |data: &mut [i16], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks_mut(channels.max(1)) {
                                if queue.is_empty() {
                                    u.fetch_add(1, Ordering::Relaxed);
                                }
                                let sample = resampler.next(&mut queue);
                                let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
                                for out in frame.iter_mut() {
                                    *out = value;
                                }
                            }
                        },
                        move |err| eprintln!("扬声器播放异常：{err}"),
                        None,
                    )
                }
                cpal::SampleFormat::U16 => {
                    let q = queue_cb.clone();
                    let u = underrun_cb.clone();
                    device.build_output_stream(
                        &config,
                        move |data: &mut [u16], _| {
                            let mut queue = q.lock().unwrap();
                            for frame in data.chunks_mut(channels.max(1)) {
                                if queue.is_empty() {
                                    u.fetch_add(1, Ordering::Relaxed);
                                }
                                let sample = resampler.next(&mut queue);
                                let value = ((sample.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                                for out in frame.iter_mut() {
                                    *out = value;
                                }
                            }
                        },
                        move |err| eprintln!("扬声器播放异常：{err}"),
                        None,
                    )
                }
                _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
            };
            match stream_result {
                Ok(stream) => {
                    if stream.play().is_err() {
                        let _ = tx.send(Err("启动扬声器播放失败".to_string()));
                        return;
                    }
                    let _ = tx.send(Ok(()));
                    while !stop_cb.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    drop(stream);
                }
                Err(err) => {
                    let _ = tx.send(Err(format!("创建扬声器播放流失败：{err}")));
                }
            }
        })
        .map_err(|err| format!("启动播放线程失败：{err}"))?;

    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(())) => Ok(Playback {
            stop,
            queue,
            device_name: name,
            sample_rate,
            underruns,
        }),
        Ok(Err(err)) => Err(err),
        Err(_) => Err("扬声器启动超时".to_string()),
    }
}

struct OutResampler {
    step: f32,
    pos: f32,
    prev: f32,
    cur: f32,
}

impl OutResampler {
    fn new(out_rate: u32) -> Self {
        Self {
            step: 48_000.0 / out_rate.max(1) as f32,
            pos: 0.0,
            prev: 0.0,
            cur: 0.0,
        }
    }

    fn next(&mut self, queue: &mut VecDeque<i16>) -> f32 {
        self.pos += self.step;
        while self.pos >= 1.0 {
            self.pos -= 1.0;
            self.prev = self.cur;
            self.cur = queue.pop_front().map(|s| s as f32 / 32768.0).unwrap_or(0.0);
        }
        self.prev + (self.cur - self.prev) * self.pos
    }
}
