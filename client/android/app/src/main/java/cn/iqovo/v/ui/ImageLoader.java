package cn.iqovo.v.ui;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Shader;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;
import android.widget.ImageView;
import android.widget.TextView;

import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * 头像 / 头图加载器：内存 LruCache + 双线程下载，避免重复请求与主线程 IO。
 * 图片本身已在服务端压缩为 60×60 / 100×100，直接解码开销很小。
 */
public final class ImageLoader {
    private static final LruCache<String, Bitmap> CACHE =
            new LruCache<String, Bitmap>(6 * 1024 * 1024) {
                @Override
                protected int sizeOf(String key, Bitmap value) {
                    return value.getByteCount();
                }
            };
    private static final ExecutorService POOL = Executors.newFixedThreadPool(2, runnable -> {
        Thread thread = new Thread(runnable, "ovo-image");
        thread.setDaemon(true);
        return thread;
    });
    private static final Set<String> LOADING = ConcurrentHashMap.newKeySet();
    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    private ImageLoader() {
    }

    /** 圆形头像；加载完成前显示首字母占位。 */
    public static void avatar(ImageView image, TextView placeholder, String url) {
        String key = url == null ? "" : url;
        image.setTag(key);
        if (key.isEmpty()) {
            image.setVisibility(ImageView.GONE);
            placeholder.setVisibility(TextView.VISIBLE);
            return;
        }
        Bitmap cached = CACHE.get(key);
        if (cached != null) {
            image.setImageBitmap(cached);
            image.setVisibility(ImageView.VISIBLE);
            placeholder.setVisibility(TextView.GONE);
            return;
        }
        image.setImageDrawable(null);
        image.setVisibility(ImageView.GONE);
        placeholder.setVisibility(TextView.VISIBLE);
        fetch(key, true, bitmap -> {
            if (!key.equals(image.getTag())) {
                return;
            }
            if (bitmap == null) {
                return;
            }
            image.setImageBitmap(bitmap);
            image.setVisibility(ImageView.VISIBLE);
            placeholder.setVisibility(TextView.GONE);
        });
    }

    /** 房间头图；returns 是否已有缓存可直接显示。 */
    public static boolean header(ImageView image, String url, Runnable onLoaded) {
        String key = url == null ? "" : url;
        image.setTag(key);
        if (key.isEmpty()) {
            image.setImageDrawable(null);
            return false;
        }
        Bitmap cached = CACHE.get(key);
        if (cached != null) {
            image.setImageBitmap(cached);
            return true;
        }
        fetch(key, false, bitmap -> {
            if (bitmap == null || !key.equals(image.getTag())) {
                return;
            }
            image.setImageBitmap(bitmap);
            if (onLoaded != null) {
                onLoaded.run();
            }
        });
        return false;
    }

    public static void clear() {
        CACHE.evictAll();
    }

    private interface BitmapReady {
        void onReady(Bitmap bitmap);
    }

    private static void fetch(String url, boolean circle, BitmapReady ready) {
        if (!LOADING.add(url)) {
            return;
        }
        POOL.execute(() -> {
            Bitmap bitmap = download(url);
            if (bitmap != null && circle) {
                bitmap = circleCrop(bitmap);
            }
            final Bitmap result = bitmap;
            if (result != null) {
                CACHE.put(url, result);
            }
            MAIN.post(() -> {
                LOADING.remove(url);
                ready.onReady(result);
            });
        });
    }

    private static Bitmap download(String url) {
        HttpURLConnection conn = null;
        try {
            conn = (HttpURLConnection) new URL(url).openConnection();
            conn.setConnectTimeout(6000);
            conn.setReadTimeout(8000);
            try (InputStream in = conn.getInputStream()) {
                return BitmapFactory.decodeStream(in);
            }
        } catch (Exception ignored) {
            return null;
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }

    private static Bitmap circleCrop(Bitmap src) {
        int size = Math.min(src.getWidth(), src.getHeight());
        if (size <= 0) {
            return src;
        }
        Bitmap out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(out);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setShader(new BitmapShader(src, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
        float r = size / 2f;
        canvas.drawCircle(r, r, r, paint);
        if (out != src) {
            src.recycle();
        }
        return out;
    }
}
