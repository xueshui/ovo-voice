package cn.iqovo.v.net;

import android.util.Base64;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Collections;
import java.util.Locale;

import javax.net.ssl.SNIHostName;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/**
 * 极简 WebSocket 客户端（RFC 6455 文本帧），零第三方依赖。
 * 支持 ws:// 与 wss://，自带掩码、分片重组、Ping/Pong。
 */
public final class WsClient {
    public interface Listener {
        void onOpen();
        void onMessage(String text);
        void onClosed(String reason);
    }

    private static final int MAX_MESSAGE = 256 * 1024;

    private final Listener listener;
    private Socket socket;
    private InputStream in;
    private OutputStream out;
    private volatile boolean running;
    private volatile boolean notified;
    private Thread reader;

    public WsClient(Listener listener) {
        this.listener = listener;
    }

    public void connect(String url) throws Exception {
        URI uri = URI.create(normalizeUrl(url));
        String scheme = uri.getScheme() == null ? "ws" : uri.getScheme().toLowerCase(Locale.ROOT);
        boolean tls = scheme.equals("wss") || scheme.equals("https");
        String host = extractHost(uri);
        if (host == null || host.isEmpty()) {
            throw new IllegalArgumentException("地址缺少主机名");
        }
        int port = uri.getPort();
        if (port <= 0) {
            port = tls ? 443 : 80;
        }
        String path = uri.getRawPath();
        if (path == null || path.isEmpty()) {
            path = "/";
        }
        if (uri.getRawQuery() != null) {
            path += "?" + uri.getRawQuery();
        }

        Socket raw = new Socket();
        raw.setTcpNoDelay(true);
        raw.connect(new InetSocketAddress(host, port), 8000);

        if (tls) {
            SSLSocket ssl = (SSLSocket) ((SSLSocketFactory) SSLSocketFactory.getDefault())
                    .createSocket(raw, host, port, true);
            SSLParameters params = ssl.getSSLParameters();
            params.setEndpointIdentificationAlgorithm("HTTPS");
            // IP 字面量（含 IPv6）不能做 SNI，否则握手会失败
            if (!isIpLiteral(host)) {
                try {
                    params.setServerNames(Collections.singletonList(new SNIHostName(host)));
                } catch (Exception ignored) {
                    // 部分系统不支持 SNI 时保持默认
                }
            }
            ssl.setSSLParameters(params);
            ssl.startHandshake();
            socket = ssl;
        } else {
            socket = raw;
        }

        socket.setSoTimeout(0);
        in = new BufferedInputStream(socket.getInputStream(), 8192);
        out = socket.getOutputStream();
        handshake(host, port, tls, path);

        running = true;
        reader = new Thread(this::readLoop, "ovo-ws");
        reader.setDaemon(true);
        reader.start();
        listener.onOpen();
    }

    /**
     * 规范化信令地址：补全 ws:// 前缀、给未加方括号的 IPv6 地址补上 []，
     * 缺省路径补 /ws。支持 ws://[2001:db8::1]:8126/ws 与 ws://203.0.113.10:8126/ws。
     */
    public static String normalizeUrl(String raw) {
        String url = raw == null ? "" : raw.trim();
        if (url.isEmpty()) {
            throw new IllegalArgumentException("请填写服务器地址");
        }

        String scheme = "ws";
        String rest = url;
        int schemeEnd = url.indexOf("://");
        if (schemeEnd >= 0) {
            scheme = url.substring(0, schemeEnd).toLowerCase(Locale.ROOT);
            if (!scheme.equals("ws") && !scheme.equals("wss")) {
                throw new IllegalArgumentException("地址需以 ws:// 或 wss:// 开头");
            }
            rest = url.substring(schemeEnd + 3);
        }

        int cut = -1;
        for (int i = 0; i < rest.length(); i++) {
            char c = rest.charAt(i);
            if (c == '/' || c == '?' || c == '#') {
                cut = i;
                break;
            }
        }
        String authority = cut < 0 ? rest : rest.substring(0, cut);
        String tail = cut < 0 ? "" : rest.substring(cut);
        if (authority.isEmpty()) {
            throw new IllegalArgumentException("地址缺少主机名");
        }

        if (!authority.startsWith("[")) {
            int firstColon = authority.indexOf(':');
            int lastColon = authority.lastIndexOf(':');
            if (firstColon != lastColon) {
                // 不是 [IPv6]:端口 的写法，整体作为 IPv6 地址补方括号
                authority = "[" + authority + "]";
            }
        }
        if (tail.isEmpty()) {
            tail = "/ws";
        }
        return scheme + "://" + authority + tail;
    }

    /** 从 URI 中取主机名，去掉 IPv6 的方括号。 */
    private static String extractHost(URI uri) {
        String host = uri.getHost();
        if (host == null || host.isEmpty()) {
            host = uri.getRawAuthority();
        }
        if (host == null) {
            return null;
        }
        int at = host.lastIndexOf('@');
        if (at >= 0) {
            host = host.substring(at + 1);
        }
        if (host.startsWith("[") && host.endsWith("]")) {
            host = host.substring(1, host.length() - 1);
        }
        return host;
    }

    private static boolean isIpLiteral(String host) {
        if (host.indexOf(':') >= 0) {
            return true;
        }
        for (int i = 0; i < host.length(); i++) {
            char c = host.charAt(i);
            if (c != '.' && (c < '0' || c > '9')) {
                return false;
            }
        }
        return !host.isEmpty();
    }

    private void handshake(String host, int port, boolean tls, String path) throws Exception {
        byte[] nonce = new byte[16];
        new SecureRandom().nextBytes(nonce);
        String key = Base64.encodeToString(nonce, Base64.NO_WRAP);
        boolean isV6 = host.indexOf(':') >= 0;
        String hostName = isV6 ? "[" + host + "]" : host;
        boolean defaultPort = (tls && port == 443) || (!tls && port == 80);
        String hostHeader = defaultPort ? hostName : hostName + ":" + port;
        String request = "GET " + path + " HTTP/1.1\r\n" +
                "Host: " + hostHeader + "\r\n" +
                "Upgrade: websocket\r\n" +
                "Connection: Upgrade\r\n" +
                "Sec-WebSocket-Key: " + key + "\r\n" +
                "Sec-WebSocket-Version: 13\r\n" +
                "User-Agent: OVO-Android/0.1\r\n\r\n";
        out.write(request.getBytes(StandardCharsets.UTF_8));
        out.flush();

        String status = readLine();
        if (status == null || !status.contains(" 101 ")) {
            throw new IllegalStateException("握手失败: " + status);
        }
        String accept = null;
        String line;
        while ((line = readLine()) != null && !line.isEmpty()) {
            int idx = line.indexOf(':');
            if (idx > 0 && line.substring(0, idx).trim().equalsIgnoreCase("Sec-WebSocket-Accept")) {
                accept = line.substring(idx + 1).trim();
            }
        }
        String expected = Base64.encodeToString(
                MessageDigest.getInstance("SHA-1")
                        .digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").getBytes(StandardCharsets.US_ASCII)),
                Base64.NO_WRAP);
        if (accept == null || !accept.equals(expected)) {
            throw new IllegalStateException("WebSocket 校验失败");
        }
    }

    private String readLine() throws Exception {
        ByteArrayOutputStream buf = new ByteArrayOutputStream(128);
        int b;
        while ((b = in.read()) != -1) {
            if (b == '\n') {
                break;
            }
            if (b != '\r') {
                buf.write(b);
            }
            if (buf.size() > 4096) {
                throw new IllegalStateException("响应头过长");
            }
        }
        if (b == -1 && buf.size() == 0) {
            return null;
        }
        return buf.toString("UTF-8");
    }

    private void readLoop() {
        String reason = "连接已关闭";
        try {
            while (running) {
                int b0 = in.read();
                if (b0 < 0) {
                    break;
                }
                int b1 = in.read();
                if (b1 < 0) {
                    break;
                }
                boolean fin = (b0 & 0x80) != 0;
                int opcode = b0 & 0x0F;
                boolean masked = (b1 & 0x80) != 0;
                long length = b1 & 0x7F;
                if (length == 126) {
                    length = ((long) readByte() << 8) | readByte();
                } else if (length == 127) {
                    length = 0;
                    for (int i = 0; i < 8; i++) {
                        length = (length << 8) | readByte();
                    }
                }
                if (length < 0 || length > MAX_MESSAGE) {
                    reason = "消息过大";
                    break;
                }
                byte[] mask = null;
                if (masked) {
                    mask = new byte[4];
                    readFully(mask);
                }
                byte[] payload = new byte[(int) length];
                readFully(payload);
                if (mask != null) {
                    for (int i = 0; i < payload.length; i++) {
                        payload[i] ^= mask[i & 3];
                    }
                }

                if (opcode == 0x8) {
                    reason = "服务器关闭连接";
                    break;
                } else if (opcode == 0x9) {
                    sendFrame(0xA, payload);
                } else if (opcode == 0x1 || opcode == 0x0) {
                    if (opcode == 0x1) {
                        textBuffer.setLength(0);
                    }
                    textBuffer.append(new String(payload, StandardCharsets.UTF_8));
                    if (textBuffer.length() > MAX_MESSAGE) {
                        reason = "消息过大";
                        break;
                    }
                    if (fin) {
                        listener.onMessage(textBuffer.toString());
                        textBuffer.setLength(0);
                    }
                }
            }
        } catch (Exception ex) {
            reason = ex.getMessage() == null ? ex.getClass().getSimpleName() : ex.getMessage();
        } finally {
            running = false;
            closeQuietly();
            if (!notified) {
                notified = true;
                listener.onClosed(reason);
            }
        }
    }

    private final StringBuilder textBuffer = new StringBuilder(2048);

    private int readByte() throws Exception {
        int b = in.read();
        if (b < 0) {
            throw new IllegalStateException("连接已断开");
        }
        return b;
    }

    private void readFully(byte[] buffer) throws Exception {
        int offset = 0;
        while (offset < buffer.length) {
            int read = in.read(buffer, offset, buffer.length - offset);
            if (read < 0) {
                throw new IllegalStateException("连接已断开");
            }
            offset += read;
        }
    }

    public void sendText(String text) throws Exception {
        sendFrame(0x1, text.getBytes(StandardCharsets.UTF_8));
    }

    private synchronized void sendFrame(int opcode, byte[] payload) throws Exception {
        if (!running || out == null) {
            throw new IllegalStateException("连接未就绪");
        }
        ByteArrayOutputStream frame = new ByteArrayOutputStream(payload.length + 14);
        frame.write(0x80 | opcode);
        if (payload.length <= 125) {
            frame.write(0x80 | payload.length);
        } else if (payload.length <= 0xFFFF) {
            frame.write(0x80 | 126);
            frame.write((payload.length >> 8) & 0xFF);
            frame.write(payload.length & 0xFF);
        } else {
            frame.write(0x80 | 127);
            for (int i = 7; i >= 0; i--) {
                frame.write((int) (((long) payload.length >> (8 * i)) & 0xFF));
            }
        }
        byte[] mask = new byte[4];
        new SecureRandom().nextBytes(mask);
        frame.write(mask);
        for (int i = 0; i < payload.length; i++) {
            frame.write(payload[i] ^ mask[i & 3]);
        }
        out.write(frame.toByteArray());
        out.flush();
    }

    public void close() {
        running = false;
        closeQuietly();
        if (!notified) {
            notified = true;
            listener.onClosed("主动断开");
        }
    }

    private void closeQuietly() {
        try {
            if (socket != null) {
                socket.close();
            }
        } catch (Exception ignored) {
        }
    }
}
