package cn.iqovo.v;

import android.content.Context;
import android.content.SharedPreferences;

/** 本地轻量设置：服务器、昵称、背景、悬浮窗开关。 */
public final class Prefs {
    private static final String FILE = "ovo";
    private static final String KEY_SERVER = "server";
    private static final String KEY_NAME = "name";
    private static final String KEY_BG = "bg";
    private static final String KEY_BG_URI = "bg_uri";
    private static final String KEY_OVERLAY = "overlay";
    private static final String KEY_AVATAR = "avatar";

    public static final String DEFAULT_SERVER = "";

    private Prefs() {
    }

    private static SharedPreferences sp(Context context) {
        return context.getSharedPreferences(FILE, Context.MODE_PRIVATE);
    }

    public static String server(Context context) {
        String value = sp(context).getString(KEY_SERVER, DEFAULT_SERVER);
        // 旧版本默认指向已下线的官网域名，升级后视为未填写，提示用户输入服务器 IP。
        if ("wss://v.iqovo.cn/ws".equals(value)) {
            return "";
        }
        return value;
    }

    public static void setServer(Context context, String value) {
        sp(context).edit().putString(KEY_SERVER, value).apply();
    }

    public static String name(Context context) {
        return sp(context).getString(KEY_NAME, "");
    }

    public static void setName(Context context, String value) {
        sp(context).edit().putString(KEY_NAME, value).apply();
    }

    public static String background(Context context) {
        return sp(context).getString(KEY_BG, "deep");
    }

    public static void setBackground(Context context, String key, String uri) {
        sp(context).edit().putString(KEY_BG, key).putString(KEY_BG_URI, uri).apply();
    }

    public static String backgroundUri(Context context) {
        return sp(context).getString(KEY_BG_URI, null);
    }

    public static boolean overlay(Context context) {
        return sp(context).getBoolean(KEY_OVERLAY, false);
    }

    public static void setOverlay(Context context, boolean value) {
        sp(context).edit().putBoolean(KEY_OVERLAY, value).apply();
    }

    /** 记住用户选择的默认头像（o1..o6），重连后自动恢复。 */
    public static String avatar(Context context) {
        return sp(context).getString(KEY_AVATAR, "");
    }

    public static void setAvatar(Context context, String key) {
        sp(context).edit().putString(KEY_AVATAR, key).apply();
    }
}
