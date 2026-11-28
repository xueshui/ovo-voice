pub mod denoise;
pub mod io;
pub mod jitter;
pub mod opus;
pub mod wav;

pub const SAMPLE_RATE: usize = 48_000;
pub const FRAME_MS: usize = 20;
pub const FRAME_SAMPLES: usize = SAMPLE_RATE * FRAME_MS / 1000;
