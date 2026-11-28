use audiopus_sys as ffi;

pub struct Encoder {
    ptr: *mut ffi::OpusEncoder,
}

unsafe impl Send for Encoder {}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffi::opus_encoder_destroy(self.ptr) };
        }
    }
}

impl Encoder {
    pub fn new(bitrate: i32, complexity: i32, fec: bool) -> Option<Self> {
        let mut error = 0i32;
        let ptr = unsafe {
            ffi::opus_encoder_create(
                48_000,
                1,
                ffi::OPUS_APPLICATION_VOIP as i32,
                &mut error,
            )
        };
        if ptr.is_null() || error != 0 {
            return None;
        }
        let encoder = Self { ptr };
        unsafe {
            ffi::opus_encoder_ctl(encoder.ptr, ffi::OPUS_SET_BITRATE_REQUEST, bitrate);
            ffi::opus_encoder_ctl(encoder.ptr, ffi::OPUS_SET_COMPLEXITY_REQUEST, complexity);
            ffi::opus_encoder_ctl(
                encoder.ptr,
                ffi::OPUS_SET_SIGNAL_REQUEST,
                ffi::OPUS_SIGNAL_VOICE as i32,
            );
            ffi::opus_encoder_ctl(encoder.ptr, ffi::OPUS_SET_VBR_REQUEST, 1);
            ffi::opus_encoder_ctl(
                encoder.ptr,
                ffi::OPUS_SET_INBAND_FEC_REQUEST,
                if fec { 1 } else { 0 },
            );
            ffi::opus_encoder_ctl(encoder.ptr, ffi::OPUS_SET_PACKET_LOSS_PERC_REQUEST, 8);
            ffi::opus_encoder_ctl(encoder.ptr, ffi::OPUS_SET_DTX_REQUEST, 0);
        }
        Some(encoder)
    }

    pub fn set_bitrate(&mut self, bitrate: i32) {
        unsafe {
            ffi::opus_encoder_ctl(self.ptr, ffi::OPUS_SET_BITRATE_REQUEST, bitrate);
        }
    }

    pub fn encode(&mut self, pcm: &[i16], out: &mut [u8]) -> Option<usize> {
        if pcm.len() < 960 || out.is_empty() {
            return None;
        }
        let written = unsafe {
            ffi::opus_encode(
                self.ptr,
                pcm.as_ptr(),
                960,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        if written > 0 {
            Some(written as usize)
        } else {
            None
        }
    }
}

pub struct Decoder {
    ptr: *mut ffi::OpusDecoder,
}

unsafe impl Send for Decoder {}

impl Drop for Decoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ffi::opus_decoder_destroy(self.ptr) };
        }
    }
}

impl Decoder {
    pub fn new() -> Option<Self> {
        let mut error = 0i32;
        let ptr = unsafe { ffi::opus_decoder_create(48_000, 1, &mut error) };
        if ptr.is_null() || error != 0 {
            return None;
        }
        Some(Self { ptr })
    }

    /// 清空解码器内部状态（长时间静默 / 流重启后避免 PLC 历史污染）
    pub fn reset_state(&mut self) {
        // OPUS_RESET_STATE = 4028
        const OPUS_RESET_STATE: i32 = 4028;
        unsafe {
            ffi::opus_decoder_ctl(self.ptr, OPUS_RESET_STATE);
        }
    }

    pub fn decode(&mut self, payload: &[u8], out: &mut [i16]) -> Option<usize> {
        if out.len() < 960 {
            return None;
        }
        let samples = unsafe {
            ffi::opus_decode(
                self.ptr,
                payload.as_ptr(),
                payload.len() as i32,
                out.as_mut_ptr(),
                960,
                0,
            )
        };
        if samples > 0 {
            Some(samples as usize)
        } else {
            None
        }
    }

    pub fn decode_fec(&mut self, payload: &[u8], out: &mut [i16]) -> Option<usize> {
        if out.len() < 960 {
            return None;
        }
        let samples = unsafe {
            ffi::opus_decode(
                self.ptr,
                payload.as_ptr(),
                payload.len() as i32,
                out.as_mut_ptr(),
                960,
                1,
            )
        };
        if samples > 0 {
            Some(samples as usize)
        } else {
            None
        }
    }

    /// 丢包隐藏（PLC）：用解码器内部状态生成替代音频。
    pub fn conceal(&mut self, out: &mut [i16]) -> usize {
        if out.len() < 960 {
            return 0;
        }
        let samples = unsafe {
            ffi::opus_decode(
                self.ptr,
                std::ptr::null(),
                0,
                out.as_mut_ptr(),
                960,
                0,
            )
        };
        if samples > 0 {
            samples as usize
        } else {
            out[..960].iter_mut().for_each(|v| *v = 0);
            960
        }
    }
}
