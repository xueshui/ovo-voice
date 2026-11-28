use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use super::opus::Decoder;

struct Packet {
    ts: u32,
    data: Vec<u8>,
    arrived: Instant,
}

pub struct PullResult {
    pub samples: usize,
    pub concealed: bool,
    pub fec: bool,
}

pub struct JitterBuffer {
    packets: BTreeMap<u32, Packet>,
    expected: u32,
    initialized: bool,
    highest: Option<u32>,
    requested: HashSet<u32>,
    pub concealed_total: u64,
    pub received_total: u64,
    pub last_arrival: Option<Instant>,
    last_ts: Option<u32>,
    pub jitter_ms: f64,
    pub target_packets: usize,
    /// 流中断重新同步后需要重置解码器状态
    reset_decoder: bool,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self {
            packets: BTreeMap::new(),
            expected: 0,
            initialized: false,
            highest: None,
            requested: HashSet::new(),
            concealed_total: 0,
            received_total: 0,
            last_arrival: None,
            last_ts: None,
            jitter_ms: 0.0,
            target_packets: 3,
            reset_decoder: false,
        }
    }
}

fn seq_newer(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

impl JitterBuffer {
    pub fn reset(&mut self) {
        self.packets.clear();
        self.expected = 0;
        self.initialized = false;
        self.highest = None;
        self.requested.clear();
        self.last_ts = None;
        self.reset_decoder = true;
    }

    pub fn insert(&mut self, seq: u32, ts: u32, data: Vec<u8>) -> Vec<u32> {
        let now = Instant::now();
        // 长时间没有收到包（对端静音 / 暂停发送 / 网络中断）后重新同步：
        // 否则 expected 会随 pull 持续推进，恢复后的新包会被当成过期包全部丢弃，导致永久无声。
        if let Some(last) = self.last_arrival {
            if now.duration_since(last) > Duration::from_millis(800) {
                self.reset();
            }
        }
        self.received_total += 1;
        if let (Some(last), Some(last_ts)) = (self.last_arrival, self.last_ts) {
            let arrival_delta = now.duration_since(last).as_secs_f64() * 1000.0;
            let ts_delta = ts.wrapping_sub(last_ts) as f64 / 48.0;
            let delta = (arrival_delta - ts_delta).abs();
            self.jitter_ms = self.jitter_ms * 0.9 + delta * 0.1;
        } else {
            self.last_arrival = Some(now);
        }
        self.last_arrival = Some(now);
        self.last_ts = Some(ts);

        // 兜底：若新包明显落后于 expected（长时间空闲后恢复），直接重新对齐
        if self.initialized && (seq.wrapping_sub(self.expected) as i32) < -100 {
            self.packets.clear();
            self.requested.clear();
            self.expected = seq;
            self.reset_decoder = true;
        }

        let mut nacks = Vec::new();
        match self.highest {
            Some(highest) => {
                if seq_newer(seq, highest) {
                    let gap = seq.wrapping_sub(highest);
                    if gap > 1 && gap < 50 {
                        let mut missing = Vec::new();
                        for offset in 1..gap {
                            let missing_seq = highest.wrapping_add(offset);
                            if !self.packets.contains_key(&missing_seq) && self.requested.insert(missing_seq)
                            {
                                missing.push(missing_seq);
                                if missing.len() >= 6 {
                                    break;
                                }
                            }
                        }
                        nacks = missing;
                    }
                    self.highest = Some(seq);
                }
            }
            None => {
                self.highest = Some(seq);
                if !self.initialized {
                    self.expected = seq;
                    self.initialized = true;
                }
            }
        }

        if self.initialized && seq_newer(seq, self.expected.wrapping_sub(60)) {
            self.packets.insert(seq, Packet { ts, data, arrived: now });
        }
        while self.packets.len() > 200 {
            if let Some(oldest) = self.packets.keys().next().copied() {
                self.packets.remove(&oldest);
            } else {
                break;
            }
        }
        nacks
    }

    /// 拉取一个 20ms 帧；队列为空或缺失时使用 PLC / 内联 FEC 生成替代音频。
    pub fn pull(&mut self, decoder: &mut Decoder, out: &mut [i16]) -> PullResult {
        if self.reset_decoder {
            // 流中断恢复：清掉解码器里残留的 PLC 历史，避免恢复后声音发闷/异常
            decoder.reset_state();
            self.reset_decoder = false;
        }
        if !self.initialized {
            // 长时间空闲：直接输出静音，不再持续做 PLC
            out[..960].iter_mut().for_each(|sample| *sample = 0);
            return PullResult { samples: 960, concealed: true, fec: false };
        }
        // 丢弃过期包
        while let Some((&seq, _)) = self.packets.iter().next() {
            if seq_newer(self.expected, seq) && self.expected.wrapping_sub(seq) < 200 {
                self.packets.remove(&seq);
            } else {
                break;
            }
        }

        if let Some(packet) = self.packets.remove(&self.expected) {
            self.requested.remove(&self.expected);
            let samples = decoder.decode(&packet.data, out).unwrap_or(0);
            self.expected = self.expected.wrapping_add(1);
            if samples == 0 {
                decoder.conceal(out);
                self.concealed_total += 1;
                return PullResult { samples: 960, concealed: true, fec: false };
            }
            return PullResult { samples, concealed: false, fec: false };
        }

        // 缺失当前帧：若下一包已达，尝试用内联 FEC 恢复
        let next_seq = self.expected.wrapping_add(1);
        if let Some(next) = self.packets.get(&next_seq) {
            if let Some(samples) = decoder.decode_fec(&next.data, out) {
                self.expected = next_seq;
                self.concealed_total += 1;
                return PullResult { samples, concealed: false, fec: true };
            }
        }

        decoder.conceal(out);
        self.expected = self.expected.wrapping_add(1);
        self.concealed_total += 1;
        PullResult { samples: 960, concealed: true, fec: false }
    }
}
