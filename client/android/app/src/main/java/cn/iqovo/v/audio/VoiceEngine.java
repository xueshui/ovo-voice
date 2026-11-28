package cn.iqovo.v.audio;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.media.audiofx.AcousticEchoCanceler;
import android.media.audiofx.NoiseSuppressor;
import android.util.Log;

import org.json.JSONObject;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.NetworkInterface;
import java.nio.ByteBuffer;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicBoolean;

import cn.iqovo.v.net.Models;
import cn.iqovo.v.net.Signaling;

/**
 * 语音链路：AudioRecord 48kHz 单声道 → 降噪/VAD → Opus 编码 → UDP；
 * 接收 UDP → Opus 解码 → AudioTrack。UDP 地址通过信令交换候选（同一频道内）。
 */
public final class VoiceEngine {
    public interface Listener {
        void onSpeaking(boolean speaking);
        void onInfo(String message);
        void onError(String message);
    }

    private static final String TAG = "OVO-Voice";
    private static final int PACKET_HEADER = 4;

    private final Signaling signaling;
    private final Listener listener;
    private final Denoiser denoiser = new Denoiser();
    private final Map<String, InetSocketAddress> peers = new ConcurrentHashMap<>();
    private final Set<String> signaled = ConcurrentHashMap.newKeySet();
    private final Map<String, Integer> lastSeq = new ConcurrentHashMap<>();
    private final AtomicBoolean running = new AtomicBoolean(false);

    private AudioRecord record;
    private AudioTrack track;
    private NoiseSuppressor platformNs;
    private AcousticEchoCanceler platformAec;
    private OpusCodec.Encoder encoder;
    private OpusCodec.Decoder decoder;
    private DatagramSocket udp;
    private Thread captureThread;
    private Thread receiveThread;
    private String myId = "";
    private String localIp = "127.0.0.1";
    private int seq;

    private volatile boolean muted;
    private volatile boolean lastSpeaking;

    public VoiceEngine(Signaling signaling, Listener listener) {
        this.signaling = signaling;
        this.listener = listener;
    }

    public synchronized boolean start(List<Models.Member> members, String selfId) {
        stop();
        myId = selfId == null ? "" : selfId;
        try {
            if (!OpusCodec.isAvailable()) {
                listener.onError("设备缺少 Opus 编解码器");
                return false;
            }

            udp = new DatagramSocket(0);
            udp.setSoTimeout(0);
            localIp = findLocalAddress();

            initAudio();

            encoder = new OpusCodec.Encoder();
            decoder = new OpusCodec.Decoder();
            denoiser.reset();
            peers.clear();
            signaled.clear();
            lastSeq.clear();
            seq = 0;
            muted = false;
            lastSpeaking = false;
            running.set(true);

            captureThread = new Thread(this::captureLoop, "ovo-capture");
            captureThread.setDaemon(true);
            captureThread.start();

            receiveThread = new Thread(this::receiveLoop, "ovo-receive");
            receiveThread.setDaemon(true);
            receiveThread.start();

            updatePeers(members);
            listener.onInfo("Opus 48kHz · 降噪已开启");
            return true;
        } catch (Exception ex) {
            Log.e(TAG, "启动音频失败", ex);
            listener.onError("音频启动失败: " + (ex.getMessage() == null ? ex.getClass().getSimpleName() : ex.getMessage()));
            stop();
            return false;
        }
    }

    private void initAudio() {
        int inSize = AudioRecord.getMinBufferSize(OpusCodec.SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        int outSize = AudioTrack.getMinBufferSize(OpusCodec.SAMPLE_RATE,
                AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
        if (inSize <= 0 || outSize <= 0) {
            throw new IllegalStateException("设备不支持 48kHz 单声道录音/播放");
        }

        AudioFormat inFormat = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(OpusCodec.SAMPLE_RATE)
                .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                .build();
        record = new AudioRecord.Builder()
                .setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
                .setAudioFormat(inFormat)
                .setBufferSizeInBytes(Math.max(inSize * 2, 7680))
                .build();
        if (record.getState() != AudioRecord.STATE_INITIALIZED) {
            throw new IllegalStateException("麦克风初始化失败");
        }

        int session = record.getAudioSessionId();
        if (NoiseSuppressor.isAvailable()) {
            platformNs = NoiseSuppressor.create(session);
            if (platformNs != null) {
                platformNs.setEnabled(true);
            }
        }
        if (AcousticEchoCanceler.isAvailable()) {
            platformAec = AcousticEchoCanceler.create(session);
            if (platformAec != null) {
                platformAec.setEnabled(true);
            }
        }

        AudioAttributes attributes = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build();
        AudioFormat outFormat = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(OpusCodec.SAMPLE_RATE)
                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                .build();
        track = new AudioTrack.Builder()
                .setAudioAttributes(attributes)
                .setAudioFormat(outFormat)
                .setBufferSizeInBytes(Math.max(outSize * 3, 9600))
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build();
        track.play();
        try {
            record.startRecording();
        } catch (Exception ex) {
            throw new IllegalStateException("无法开始录音: " + ex.getMessage());
        }
    }

    private void captureLoop() {
        short[] frame = new short[OpusCodec.FRAME_SAMPLES];
        short[] overflow = new short[OpusCodec.FRAME_SAMPLES];
        int overflowCount = 0;

        while (running.get()) {
            int read;
            try {
                read = record.read(frame, 0, frame.length);
            } catch (Exception ex) {
                break;
            }
            if (read <= 0) {
                continue;
            }
            if (muted) {
                if (lastSpeaking) {
                    lastSpeaking = false;
                    listener.onSpeaking(false);
                }
                continue;
            }

            // 处理短暂碎片读取，凑满 20ms 帧再编码
            int samples = read;
            if (samples < frame.length) {
                System.arraycopy(frame, 0, overflow, overflowCount, samples);
                overflowCount += samples;
                if (overflowCount < frame.length) {
                    continue;
                }
                System.arraycopy(overflow, 0, frame, 0, frame.length);
                if (overflowCount > frame.length) {
                    int extra = overflowCount - frame.length;
                    System.arraycopy(overflow, frame.length, overflow, 0, extra);
                    overflowCount = extra;
                } else {
                    overflowCount = 0;
                }
                samples = frame.length;
            }

            boolean speaking = denoiser.process(frame, samples);
            if (speaking != lastSpeaking) {
                lastSpeaking = speaking;
                listener.onSpeaking(speaking);
            }

            if (peers.isEmpty()) {
                continue;
            }
            byte[] packet = encoder == null ? null : encoder.encode(frame);
            if (packet == null) {
                continue;
            }
            byte[] datagram = new byte[PACKET_HEADER + packet.length];
            ByteBuffer.wrap(datagram).putInt(++seq);
            System.arraycopy(packet, 0, datagram, PACKET_HEADER, packet.length);
            sendToPeers(datagram);
        }
    }

    private void sendToPeers(byte[] data) {
        for (InetSocketAddress address : peers.values()) {
            try {
                udp.send(new DatagramPacket(data, data.length, address));
            } catch (Exception ex) {
                // 单个对端发送失败不影响其他成员
            }
        }
    }

    private void receiveLoop() {
        byte[] buffer = new byte[2048];
        DatagramPacket packet = new DatagramPacket(buffer, buffer.length);
        while (running.get()) {
            try {
                packet.setLength(buffer.length);
                udp.receive(packet);
                InetAddress from = packet.getAddress();
                int size = packet.getLength();
                if (size <= PACKET_HEADER) {
                    continue;
                }
                ByteBuffer bufferView = ByteBuffer.wrap(packet.getData(), packet.getOffset(), size);
                int packetSeq = bufferView.getInt();
                String key = from.getHostAddress() + ":" + packet.getPort();
                Integer last = lastSeq.get(key);
                if (last != null && packetSeq <= last && last - packetSeq < 1000) {
                    continue;
                }
                lastSeq.put(key, packetSeq);

                byte[] opus = new byte[size - PACKET_HEADER];
                bufferView.get(opus);
                byte[] pcm = decoder == null ? null : decoder.decode(opus);
                if (pcm != null && track != null) {
                    track.write(pcm, 0, pcm.length);
                }
            } catch (Exception ex) {
                if (!running.get()) {
                    break;
                }
            }
        }
    }

    /** 频道成员变化时，向新成员交换 UDP 候选。 */
    public void updatePeers(List<Models.Member> members) {
        if (!running.get() || members == null) {
            return;
        }
        for (Models.Member member : members) {
            if (member.id.equals(myId) || signaled.contains(member.id)) {
                continue;
            }
            signaled.add(member.id);
            sendCandidate(member.id);
        }
    }

    private void sendCandidate(String peerId) {
        try {
            JSONObject data = new JSONObject();
            data.put("kind", "candidate");
            data.put("addr", localIp);
            data.put("port", udp == null ? 0 : udp.getLocalPort());
            data.put("codec", "opus");
            signaling.sendSignal(peerId, data);
        } catch (Exception ignored) {
        }
    }

    /** 处理同频道的 ICE 简化候选；收到后回发自己的候选，双向打通。 */
    public void onSignal(String from, JSONObject data) {
        if (data == null || !"candidate".equals(data.optString("kind"))) {
            return;
        }
        String addr = data.optString("addr");
        int port = data.optInt("port");
        if (addr.isEmpty() || port <= 0 || addr.equals(localIp) && port == localPort()) {
            return;
        }
        try {
            peers.put(from, new InetSocketAddress(addr, port));
        } catch (Exception ignored) {
            return;
        }
        if (running.get() && signaled.add(from)) {
            sendCandidate(from);
        }
    }

    private int localPort() {
        return udp == null ? 0 : udp.getLocalPort();
    }

    /** 选择用于 UDP 候选的本机地址：优先 IPv4，纯 IPv6 环境回退到全局 IPv6。 */
    private static String findLocalAddress() {
        String ipv6 = null;
        try {
            for (NetworkInterface nif : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!nif.isUp() || nif.isLoopback()) {
                    continue;
                }
                for (InetAddress address : Collections.list(nif.getInetAddresses())) {
                    if (address.isLoopbackAddress() || address.isLinkLocalAddress()
                            || address.isMulticastAddress() || address.isAnyLocalAddress()) {
                        continue;
                    }
                    if (address.getAddress().length == 4) {
                        return address.getHostAddress();
                    }
                    if (ipv6 == null && address.getAddress().length == 16) {
                        ipv6 = address.getHostAddress();
                    }
                }
            }
        } catch (Exception ignored) {
        }
        return ipv6 != null ? ipv6 : "127.0.0.1";
    }

    public void setMuted(boolean value) {
        muted = value;
        if (value && lastSpeaking) {
            lastSpeaking = false;
            listener.onSpeaking(false);
        }
    }

    public boolean isMuted() {
        return muted;
    }

    public boolean isRunning() {
        return running.get();
    }

    public synchronized void stop() {
        running.set(false);
        try {
            if (record != null) {
                record.stop();
            }
        } catch (Exception ignored) {
        }
        try {
            if (track != null) {
                track.stop();
            }
        } catch (Exception ignored) {
        }
        if (udp != null) {
            udp.close();
        }
        joinQuietly(captureThread);
        joinQuietly(receiveThread);

        if (platformNs != null) {
            platformNs.release();
            platformNs = null;
        }
        if (platformAec != null) {
            platformAec.release();
            platformAec = null;
        }
        if (encoder != null) {
            encoder.close();
            encoder = null;
        }
        if (decoder != null) {
            decoder.close();
            decoder = null;
        }
        if (record != null) {
            record.release();
            record = null;
        }
        if (track != null) {
            track.release();
            track = null;
        }
        udp = null;
        captureThread = null;
        receiveThread = null;
        peers.clear();
        signaled.clear();
        lastSeq.clear();
        if (lastSpeaking) {
            lastSpeaking = false;
            listener.onSpeaking(false);
        }
    }

    private static void joinQuietly(Thread thread) {
        if (thread == null || thread == Thread.currentThread()) {
            return;
        }
        try {
            thread.join(300);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
    }
}
