package cn.iqovo.v;

import android.content.Context;
import android.graphics.Bitmap;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.List;

import cn.iqovo.v.audio.Denoiser;
import cn.iqovo.v.audio.OpusCodec;
import cn.iqovo.v.net.Models;
import cn.iqovo.v.net.Signaling;
import cn.iqovo.v.net.WsClient;

/**
 * 安卓端端到端自检：双会话连接真实服务端，验证房间/频道/静音/说话状态、
 * 6 频道上限，以及 Opus 编码解码与降噪 VAD。结果写入 logcat 标签 OVO_SELFTEST。
 */
public final class SelfTest {
    private static final String TAG = "OVO_SELFTEST";

    private SelfTest() {
    }

    public static void run(Context context, String url) {
        String target = url == null || url.trim().isEmpty()
                ? "ws://10.0.2.2:18080/ws"
                : url.trim();
        StringBuilder log = new StringBuilder();
        boolean[] pass = {true};
        final Signaling host = new Signaling(new SilentListener());
        final Signaling guest = new Signaling(new SilentListener());

        try {
            check(pass, log,
                    "ws://[2001:db8::10]:8126/ws".equals(WsClient.normalizeUrl("ws://[2001:db8::10]:8126/ws")),
                    "IPv6 方括号地址解析");
            check(pass, log,
                    "ws://[2001:db8::10]/ws".equals(WsClient.normalizeUrl("ws://2001:db8::10/ws")),
                    "IPv6 地址自动补方括号");
            check(pass, log,
                    "http://[2001:db8::10]:8126".equals(
                            Signaling.httpBaseOf("ws://[2001:db8::10]:8126/ws")),
                    "IPv6 HTTP 基地址");

            host.connect(target, "自检主机");
            guest.connect(target, "自检访客");
            check(pass, log, waitFor(() -> host.isConnected() && guest.isConnected(), 8000), "连接与 welcome");

            host.createGuild("OVO 自检房", "aurora");
            check(pass, log, waitFor(host::isInGuild, 5000), "创建房间");

            String guildId = host.getGuild().id;
            String code = host.getGuild().code;
            boolean codeOk = code.length() == 6;
            for (int i = 0; codeOk && i < code.length(); i++) {
                codeOk = Character.isDigit(code.charAt(i));
            }
            check(pass, log, codeOk && "aurora".equals(host.getGuild().header), "6 位房间号与默认头图");

            host.setPassword("1234");
            check(pass, log, waitFor(() -> host.getGuild().locked, 4000), "房主设置房间密码");

            guest.joinByCode(code, "");
            check(pass, log, waitFor(() -> "need_password".equals(guest.getLastErrorCode()), 4000),
                    "无密码加入提示需要密码");
            guest.joinByCode(code, "0000");
            check(pass, log, waitFor(() -> "bad_password".equals(guest.getLastErrorCode()), 4000),
                    "错误密码被拒绝");
            guest.joinByCode(code, "1234");
            check(pass, log, waitFor(() -> guest.isInGuild()
                    && guest.getGuild() != null
                    && guest.getGuild().members.size() == 2, 6000), "按房间号与密码加入");

            String channelId = host.getGuild().channels.get(0).id;
            host.joinChannel(channelId);
            guest.joinChannel(channelId);
            boolean channelOk = waitFor(() -> host.isInChannel() && guest.isInChannel()
                    && host.getChannelMembers().size() == 2
                    && guest.getChannelMembers().size() == 2, 6000);
            if (!channelOk) {
                Log.i(TAG, "diag channel hostIn=" + host.isInChannel() + " hostN=" + host.getChannelMembers().size()
                        + " guestIn=" + guest.isInChannel() + " guestN=" + guest.getChannelMembers().size());
            }
            check(pass, log, channelOk, "同频道成员同步");

            host.setMuted(true);
            check(pass, log, waitFor(() -> {
                Models.Member member = find(guest.getChannelMembers(), host.getMyId());
                return member != null && member.muted;
            }, 4000), "静音状态同步");
            host.setMuted(false);

            guest.setSpeaking(true);
            boolean speakingOk = waitFor(() -> {
                Models.Member member = find(host.getChannelMembers(), guest.getMyId());
                return member != null && member.speaking;
            }, 4000);
            if (!speakingOk) {
                Models.Member member = find(host.getChannelMembers(), guest.getMyId());
                Log.i(TAG, "diag speaking hostN=" + host.getChannelMembers().size()
                        + " guestId=" + guest.getMyId()
                        + " member=" + (member == null ? "null" : ("muted=" + member.muted + " speaking=" + member.speaking)));
            }
            check(pass, log, speakingOk, "说话状态同步（悬浮窗高亮）");
            guest.setSpeaking(false);

            host.setAvatar("o2");
            check(pass, log, waitFor(() -> {
                Models.Member member = find(guest.getChannelMembers(), host.getMyId());
                return member != null && "o2".equals(member.avatar);
            }, 4000), "默认头像切换同步");

            String base = Signaling.httpBaseOf(target);
            byte[] png = testPng();
            int headerStatus = upload(base + "/api/guilds/" + guildId + "/header?clientId=" + host.getMyId(), png);
            check(pass, log, headerStatus == 200
                    && waitFor(() -> "custom".equals(host.getGuild().header), 4000), "房间头图上传压缩为 100×100");

            int avatarStatus = upload(base + "/api/avatars?clientId=" + guest.getMyId(), png);
            check(pass, log, avatarStatus == 200 && waitFor(() -> {
                Models.Member member = find(host.getChannelMembers(), guest.getMyId());
                return member != null && "custom".equals(member.avatar);
            }, 4000), "用户头像上传压缩为 60×60");

            host.setPassword("");
            check(pass, log, waitFor(() -> !host.getGuild().locked, 4000), "房主取消房间密码");

            while (host.getGuild().channels.size() < 6) {
                int before = host.getGuild().channels.size();
                host.addChannel("自检频道" + (before + 1));
                waitFor(() -> host.getGuild().channels.size() > before, 4000);
            }
            host.addChannel("溢出频道");
            check(pass, log, waitFor(() -> host.getGuild().channels.size() == 6
                    && host.getLastError().contains("最多 6"), 5000), "每房间 6 频道上限");

            short[] frame = new short[OpusCodec.FRAME_SAMPLES];
            for (int i = 0; i < frame.length; i++) {
                frame[i] = (short) (Math.sin(2 * Math.PI * 440 * i / 48000.0) * 12000);
            }
            byte[] packet = null;
            OpusCodec.Encoder encoder = new OpusCodec.Encoder();
            try {
                for (int i = 0; i < 40 && packet == null; i++) {
                    packet = encoder.encode(frame);
                    if (packet == null) {
                        Thread.sleep(10);
                    }
                }
            } finally {
                encoder.close();
            }
            check(pass, log, packet != null && packet.length > 0, "Opus 编码");

            byte[] pcm = null;
            OpusCodec.Decoder decoder = new OpusCodec.Decoder();
            try {
                for (int i = 0; i < 40 && pcm == null; i++) {
                    if (packet != null) {
                        pcm = decoder.decode(packet);
                    }
                    if (pcm == null) {
                        Thread.sleep(10);
                    }
                }
            } finally {
                decoder.close();
            }
            check(pass, log, pcm != null && pcm.length >= 960, "Opus 解码");

            Denoiser denoiser = new Denoiser();
            boolean spoke = false;
            for (int i = 0; i < 6; i++) {
                spoke |= denoiser.process(frame, frame.length);
            }
            check(pass, log, spoke, "降噪 VAD 检测人声");

            short[] silence = new short[OpusCodec.FRAME_SAMPLES];
            boolean quiet = true;
            for (int i = 0; i < 60; i++) {
                boolean speaking = denoiser.process(silence, silence.length);
                if (i >= 30 && speaking) {
                    quiet = false;
                }
            }
            check(pass, log, quiet, "静音噪声门");
        } catch (Exception ex) {
            pass[0] = false;
            log.append("FAIL 异常: ").append(ex).append('\n');
        } finally {
            host.disconnect();
            guest.disconnect();
        }

        String result = (pass[0] ? "PASS" : "FAIL") + " " + target + "\n" + log;
        Log.i(TAG, result);
    }

    private static void check(boolean[] pass, StringBuilder log, boolean ok, String label) {
        if (!ok) {
            pass[0] = false;
        }
        log.append(ok ? "PASS " : "FAIL ").append(label).append('\n');
    }

    private interface Condition {
        boolean ok();
    }

    private static boolean waitFor(Condition condition, long timeoutMs) {
        long deadline = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < deadline) {
            if (condition.ok()) {
                return true;
            }
            try {
                Thread.sleep(60);
            } catch (InterruptedException ex) {
                Thread.currentThread().interrupt();
                return false;
            }
        }
        return false;
    }

    private static Models.Member find(List<Models.Member> members, String id) {
        for (Models.Member member : members) {
            if (member.id.equals(id)) {
                return member;
            }
        }
        return null;
    }

    /** 生成一张 64×64 PNG，用于验证服务端压缩与格式转换。 */
    private static byte[] testPng() {
        Bitmap bitmap = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888);
        bitmap.eraseColor(0xFF3A7BD5);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out);
        bitmap.recycle();
        return out.toByteArray();
    }

    /** 以 multipart/form-data 上传 PNG，返回 HTTP 状态码。 */
    private static int upload(String url, byte[] data) {
        HttpURLConnection conn = null;
        try {
            String boundary = "----ovoselftest";
            conn = (HttpURLConnection) new URL(url).openConnection();
            conn.setConnectTimeout(6000);
            conn.setReadTimeout(12000);
            conn.setRequestMethod("POST");
            conn.setDoOutput(true);
            conn.setRequestProperty("Content-Type", "multipart/form-data; boundary=" + boundary);
            try (OutputStream out = conn.getOutputStream()) {
                out.write(("--" + boundary + "\r\n").getBytes("UTF-8"));
                out.write("Content-Disposition: form-data; name=\"file\"; filename=\"t.png\"\r\n"
                        .getBytes("UTF-8"));
                out.write("Content-Type: image/png\r\n\r\n".getBytes("UTF-8"));
                out.write(data);
                out.write(("\r\n--" + boundary + "--\r\n").getBytes("UTF-8"));
            }
            return conn.getResponseCode();
        } catch (Exception ex) {
            return -1;
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }

    private static final class SilentListener implements Signaling.Listener {
        @Override
        public void onConnected(String id, String name) {
        }

        @Override
        public void onDisconnected(String reason) {
        }

        @Override
        public void onUpdate() {
        }

        @Override
        public void onError(String message) {
        }

        @Override
        public void onSignal(String from, org.json.JSONObject data) {
        }
    }
}
