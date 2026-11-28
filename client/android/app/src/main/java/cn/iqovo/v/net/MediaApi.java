package cn.iqovo.v.net;

import android.content.Context;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.UUID;

/**
 * 轻量 HTTP 图片上传：头像 60×60、头图 100×100 均交由服务端压缩为 JPG。
 * 不引入第三方网络库，单次上传用独立线程即可。
 */
public final class MediaApi {
    private static final String TAG = "OVO-Media";
    private static final int MAX_BYTES = 6 << 20;
    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    public interface Callback {
        void onDone(boolean ok, String message);
    }

    private MediaApi() {
    }

    public static void uploadImage(Context context, String url, Uri uri, Callback callback) {
        final Context app = context.getApplicationContext();
        new Thread(() -> {
            byte[] data;
            try (InputStream in = app.getContentResolver().openInputStream(uri)) {
                if (in == null) {
                    fail(callback, "无法读取图片");
                    return;
                }
                data = readAll(in);
            } catch (Exception ex) {
                fail(callback, "读取图片失败");
                return;
            }
            if (data.length == 0) {
                fail(callback, "图片为空");
                return;
            }
            String type = guessMime(data);
            if (type == null) {
                fail(callback, "只支持 PNG、JPG 图片");
                return;
            }
            String message = post(url, data, type);
            MAIN.post(() -> callback.onDone(message == null, message == null ? "" : message));
        }, "ovo-media-upload").start();
    }

    private static byte[] readAll(InputStream in) throws Exception {
        ByteArrayOutputStream out = new ByteArrayOutputStream(64 * 1024);
        byte[] buf = new byte[16 * 1024];
        int total = 0;
        int n;
        while ((n = in.read(buf)) > 0) {
            total += n;
            if (total > MAX_BYTES) {
                throw new IllegalStateException("图片超过 6MB");
            }
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }

    private static String guessMime(byte[] data) {
        if (data.length > 8
                && (data[0] & 0xFF) == 0x89 && data[1] == 'P' && data[2] == 'N' && data[3] == 'G') {
            return "image/png";
        }
        if (data.length > 3 && (data[0] & 0xFF) == 0xFF && (data[1] & 0xFF) == 0xD8) {
            return "image/jpeg";
        }
        return null;
    }

    /** 返回 null 表示成功，否则为错误提示。 */
    private static String post(String url, byte[] data, String mime) {
        HttpURLConnection conn = null;
        try {
            String boundary = "----ovo" + UUID.randomUUID().toString().replace("-", "");
            conn = (HttpURLConnection) new URL(url).openConnection();
            conn.setConnectTimeout(8000);
            conn.setReadTimeout(15000);
            conn.setRequestMethod("POST");
            conn.setDoOutput(true);
            conn.setRequestProperty("Content-Type", "multipart/form-data; boundary=" + boundary);

            try (OutputStream out = conn.getOutputStream()) {
                out.write(("--" + boundary + "\r\n").getBytes("UTF-8"));
                out.write(("Content-Disposition: form-data; name=\"file\"; filename=\"upload.jpg\"\r\n")
                        .getBytes("UTF-8"));
                out.write(("Content-Type: " + mime + "\r\n\r\n").getBytes("UTF-8"));
                out.write(data);
                out.write(("\r\n--" + boundary + "--\r\n").getBytes("UTF-8"));
            }

            int code = conn.getResponseCode();
            if (code >= 200 && code < 300) {
                return null;
            }
            String body = "";
            try (InputStream err = conn.getErrorStream()) {
                if (err != null) {
                    body = new String(readAll(err), "UTF-8");
                }
            } catch (Exception ignored) {
            }
            Log.w(TAG, "上传失败 " + code + " " + body);
            return "上传失败（" + code + "）";
        } catch (Exception ex) {
            Log.w(TAG, "上传异常", ex);
            return "上传失败，请检查网络";
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }

    private static void fail(Callback callback, String message) {
        MAIN.post(() -> callback.onDone(false, message));
    }
}
