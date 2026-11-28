/// 纯 CPU 时域降噪：二阶高通 + 自适应噪声底 + 平滑噪声门。
/// 与现有客户端保持一致的强度档位（1~3）。
pub struct Denoiser {
    enabled: bool,
    level: u8,
    hp_x1: f32,
    hp_x2: f32,
    hp_y1: f32,
    hp_y2: f32,
    env: f32,
    noise: f32,
    gain: f32,
    block_sum: f32,
    block_count: u32,
    out_rms: f32,
}

impl Default for Denoiser {
    fn default() -> Self {
        Self {
            enabled: true,
            level: 1,
            hp_x1: 0.0,
            hp_x2: 0.0,
            hp_y1: 0.0,
            hp_y2: 0.0,
            env: 0.0,
            noise: 1e-6,
            gain: 1.0,
            block_sum: 0.0,
            block_count: 0,
            out_rms: 0.0,
        }
    }
}

impl Denoiser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configure(&mut self, enabled: bool, level: u8) {
        self.enabled = enabled;
        self.level = level.clamp(1, 3);
    }

    pub fn process(&mut self, samples: &mut [i16]) -> f32 {
        if !self.enabled {
            let mut sum = 0.0f64;
            for sample in samples.iter() {
                let value = *sample as f64 / 32768.0;
                sum += value * value;
            }
            self.out_rms = (sum / samples.len().max(1) as f64).sqrt() as f32;
            return self.out_rms;
        }

        // 85Hz 二阶高通（Butterworth Q=0.7071，48kHz）
        let (b0, b1, b2, a1, a2) = (0.993_09, -1.986_18, 0.993_09, -1.986_14, 0.986_22);
        let factor = match self.level {
            1 => 1.6,
            2 => 2.2,
            _ => 3.0,
        };
        let attack = 0.45f32;
        let release = 0.025f32;
        let mut sum = 0.0f64;

        for sample in samples.iter_mut() {
            let input = *sample as f32 / 32768.0;
            let filtered = b0 * input + b1 * self.hp_x1 + b2 * self.hp_x2
                - a1 * self.hp_y1
                - a2 * self.hp_y2;
            self.hp_x2 = self.hp_x1;
            self.hp_x1 = input;
            self.hp_y2 = self.hp_y1;
            self.hp_y1 = filtered;

            self.env = self.env * 0.995 + filtered * filtered * 0.005;
            self.block_sum += filtered * filtered;
            self.block_count += 1;

            if self.block_count >= 480 {
                let block_rms = (self.block_sum / self.block_count as f32).sqrt();
                if block_rms < self.noise {
                    self.noise = self.noise * 0.85 + block_rms * 0.15;
                } else {
                    self.noise = self.noise * 0.9995 + block_rms * 0.0005;
                }
                self.noise = self.noise.max(1e-6);
                let threshold = self.noise * factor * factor;
                let target = if self.env <= threshold {
                    (self.env / threshold).clamp(0.0, 1.0) * 0.18
                } else {
                    let ratio = ((self.env - threshold) / (threshold * 3.0)).clamp(0.0, 1.0);
                    0.18 + ratio * 0.82
                };
                if target > self.gain {
                    self.gain += (target - self.gain) * attack;
                } else {
                    self.gain += (target - self.gain) * release;
                }
                self.block_sum = 0.0;
                self.block_count = 0;
            }

            let output = filtered * self.gain;
            let clipped = output.clamp(-1.0, 1.0);
            *sample = (clipped * 32767.0) as i16;
            sum += (clipped as f64) * (clipped as f64);
        }
        self.out_rms = (sum / samples.len().max(1) as f64).sqrt() as f32;
        self.out_rms
    }
}
