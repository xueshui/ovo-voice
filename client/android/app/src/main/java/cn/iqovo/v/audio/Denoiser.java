package cn.iqovo.v.audio;

/**
 * 轻量自适应降噪 + 自动增益 + VAD（48kHz / 20ms 帧，时域处理，低 CPU）。
 * 噪声底跟踪后做平滑门限，避免纯静音时忽大忽小；配合系统 NoiseSuppressor 使用。
 */
public final class Denoiser {
    private static final float MIN_FLOOR = 0.0004f;
    private float hpIn;
    private float hpOut;
    private float floor = 0.002f;
    private float gain = 1f;
    private float agc = 1f;
    private int hold;
    private final float[] hp = new float[OpusCodec.FRAME_SAMPLES];

    /** 原地处理 PCM，返回是否检测到人声。 */
    public boolean process(short[] pcm, int length) {
        int n = Math.min(length, hp.length);
        double sum = 0;
        for (int i = 0; i < n; i++) {
            float x = pcm[i] / 32768f;
            // 高通滤掉 80Hz 以下的直流与低频轰鸣
            float y = x - hpIn + 0.995f * hpOut;
            hpIn = x;
            hpOut = y;
            hp[i] = y;
            sum += y * y;
        }
        float rms = (float) Math.sqrt(sum / Math.max(1, n));

        if (rms < floor * 2.2f) {
            floor = Math.max(MIN_FLOOR, floor * 0.9f + rms * 0.1f);
        } else {
            floor = Math.max(MIN_FLOOR, floor * 0.999f + rms * 0.001f);
        }

        float voiceThreshold = Math.max(floor * 2.4f, 0.009f);
        if (rms > voiceThreshold) {
            hold = 8;
        } else if (hold > 0) {
            hold--;
        }
        boolean speaking = hold > 0;

        // 噪声门：非人声时压低底噪，人声保持原样；增益平滑避免呼吸感
        float targetGain = rms > floor * 1.5f ? 1f : 0.22f;
        float gainStep = targetGain > gain ? 0.08f : 0.02f;
        // 自动增益只作用于人声帧，限制在 0.75~1.8 倍
        float targetAgc = speaking && rms > 0.001f ? clamp(0.07f / rms, 0.75f, 1.8f) : 1f;
        float agcStep = targetAgc > agc ? 0.01f : 0.004f;

        for (int i = 0; i < n; i++) {
            gain += (targetGain - gain) * gainStep;
            agc += (targetAgc - agc) * agcStep;
            float v = hp[i] * gain * agc;
            if (v > 1f) {
                v = 1f;
            } else if (v < -1f) {
                v = -1f;
            }
            pcm[i] = (short) (v * 32767f);
        }
        return speaking;
    }

    public void reset() {
        hpIn = 0;
        hpOut = 0;
        floor = 0.002f;
        gain = 1f;
        agc = 1f;
        hold = 0;
    }

    private static float clamp(float v, float min, float max) {
        return v < min ? min : (v > max ? max : v);
    }
}
