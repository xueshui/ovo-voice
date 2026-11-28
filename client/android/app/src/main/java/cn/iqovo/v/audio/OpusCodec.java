package cn.iqovo.v.audio;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * 基于系统 MediaCodec 的 Opus 编解码（48kHz 单声道 16bit）。
 * 不打包 native 库，避免 APK 体积与内存开销；系统 Opus 编解码器为低功耗实现。
 */
public final class OpusCodec {
    public static final int SAMPLE_RATE = 48000;
    public static final int FRAME_SAMPLES = 960; // 20ms
    public static final int BITRATE = 32000;

    private OpusCodec() {
    }

    public static boolean isAvailable() {
        MediaCodecListProbe probe = new MediaCodecListProbe();
        return probe.hasEncoder && probe.hasDecoder;
    }

    private static final class MediaCodecListProbe {
        final boolean hasEncoder;
        final boolean hasDecoder;

        MediaCodecListProbe() {
            boolean enc = false;
            boolean dec = false;
            android.media.MediaCodecList list = new android.media.MediaCodecList(android.media.MediaCodecList.REGULAR_CODECS);
            for (android.media.MediaCodecInfo info : list.getCodecInfos()) {
                for (String type : info.getSupportedTypes()) {
                    if (!"audio/opus".equalsIgnoreCase(type)) {
                        continue;
                    }
                    if (info.isEncoder()) {
                        enc = true;
                    } else {
                        dec = true;
                    }
                }
            }
            hasEncoder = enc;
            hasDecoder = dec;
        }
    }

    public static final class Encoder implements AutoCloseable {
        private final MediaCodec codec;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private final java.util.ArrayDeque<byte[]> pending = new java.util.ArrayDeque<>();

        public Encoder() throws IOException {
            MediaFormat format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, SAMPLE_RATE, 1);
            format.setInteger(MediaFormat.KEY_BIT_RATE, BITRATE);
            format.setInteger(MediaFormat.KEY_CHANNEL_COUNT, 1);
            format.setInteger(MediaFormat.KEY_SAMPLE_RATE, SAMPLE_RATE);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                format.setInteger(MediaFormat.KEY_BITRATE_MODE,
                        MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
            }
            codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS);
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            codec.start();
        }

        /** 输入固定 960 个采样，返回一帧 Opus 包；编解码器尚未输出时返回 null。 */
        public byte[] encode(short[] pcm) {
            try {
                int inputIndex = codec.dequeueInputBuffer(2000);
                if (inputIndex >= 0) {
                    ByteBuffer buffer = codec.getInputBuffer(inputIndex);
                    if (buffer != null) {
                        buffer.clear();
                        buffer.order(ByteOrder.LITTLE_ENDIAN);
                        int count = Math.min(pcm.length, FRAME_SAMPLES);
                        buffer.asShortBuffer().put(pcm, 0, count);
                        codec.queueInputBuffer(inputIndex, 0, count * 2,
                                0, 0);
                    }
                }

                byte[] result = pending.poll();
                while (true) {
                    int outputIndex = codec.dequeueOutputBuffer(info, 2000);
                    if (outputIndex >= 0) {
                        if (info.size > 0) {
                            ByteBuffer out = codec.getOutputBuffer(outputIndex);
                            if (out != null) {
                                byte[] packet = new byte[info.size];
                                out.position(info.offset);
                                out.limit(info.offset + info.size);
                                out.get(packet);
                                if (result == null) {
                                    result = packet;
                                } else {
                                    pending.add(packet);
                                }
                            }
                        }
                        codec.releaseOutputBuffer(outputIndex, false);
                    } else if (outputIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        continue;
                    } else {
                        break;
                    }
                }
                return result;
            } catch (Exception ex) {
                return null;
            }
        }

        @Override
        public void close() {
            try {
                codec.stop();
            } catch (Exception ignored) {
            }
            try {
                codec.release();
            } catch (Exception ignored) {
            }
        }
    }

    public static final class Decoder implements AutoCloseable {
        private final MediaCodec codec;
        private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        private final java.util.ArrayDeque<byte[]> pending = new java.util.ArrayDeque<>();

        public Decoder() throws IOException {
            MediaFormat format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, SAMPLE_RATE, 1);
            format.setInteger(MediaFormat.KEY_CHANNEL_COUNT, 1);
            format.setInteger(MediaFormat.KEY_SAMPLE_RATE, SAMPLE_RATE);
            codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS);
            codec.configure(format, null, null, 0);
            codec.start();
        }

        /** 输入一帧 Opus 包，返回 PCM16 字节；无输出时返回 null。 */
        public byte[] decode(byte[] packet) {
            try {
                int inputIndex = codec.dequeueInputBuffer(2000);
                if (inputIndex >= 0) {
                    ByteBuffer buffer = codec.getInputBuffer(inputIndex);
                    if (buffer != null) {
                        buffer.clear();
                        buffer.put(packet);
                        codec.queueInputBuffer(inputIndex, 0, packet.length, 0, 0);
                    }
                }

                byte[] result = pending.poll();
                while (true) {
                    int outputIndex = codec.dequeueOutputBuffer(info, 2000);
                    if (outputIndex >= 0) {
                        if (info.size > 0) {
                            ByteBuffer out = codec.getOutputBuffer(outputIndex);
                            if (out != null) {
                                byte[] pcm = new byte[info.size];
                                out.position(info.offset);
                                out.limit(info.offset + info.size);
                                out.get(pcm);
                                if (result == null) {
                                    result = pcm;
                                } else {
                                    pending.add(pcm);
                                }
                            }
                        }
                        codec.releaseOutputBuffer(outputIndex, false);
                    } else if (outputIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        continue;
                    } else {
                        break;
                    }
                }
                return result;
            } catch (Exception ex) {
                return null;
            }
        }

        @Override
        public void close() {
            try {
                codec.stop();
            } catch (Exception ignored) {
            }
            try {
                codec.release();
            } catch (Exception ignored) {
            }
        }
    }
}
