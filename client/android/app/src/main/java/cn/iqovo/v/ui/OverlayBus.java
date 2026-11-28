package cn.iqovo.v.ui;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;

import cn.iqovo.v.net.Models;

/** 主界面与悬浮窗之间的轻量数据桥，避免进程内广播与序列化开销。 */
public final class OverlayBus {
    public static final class Chip {
        public final String name;
        public final boolean speaking;
        public final boolean muted;
        public final int color;
        public final String avatarUrl;

        Chip(String name, boolean speaking, boolean muted, int color, String avatarUrl) {
            this.name = name;
            this.speaking = speaking;
            this.muted = muted;
            this.color = color;
            this.avatarUrl = avatarUrl;
        }
    }

    private static final List<Runnable> listeners = new CopyOnWriteArrayList<>();
    private static volatile String channelName = "";
    private static volatile List<Chip> chips = new ArrayList<>();

    private OverlayBus() {
    }

    public static void publish(String channel, List<Models.Member> members, String httpBase) {
        List<Chip> next = new ArrayList<>();
        if (members != null) {
            for (Models.Member member : members) {
                next.add(new Chip(member.name, member.speaking && !member.muted, member.muted,
                        colorFor(member.name, member.id), avatarUrl(httpBase, member)));
            }
        }
        channelName = channel == null ? "" : channel;
        chips = next;
        for (Runnable listener : listeners) {
            listener.run();
        }
    }

    public static void clear() {
        publish("", null, "");
    }

    private static String avatarUrl(String base, Models.Member member) {
        if (base == null || base.isEmpty() || member.avatar == null || member.avatar.isEmpty()) {
            return "";
        }
        if ("custom".equals(member.avatar)) {
            return base + "/api/avatars/" + member.id + ".jpg";
        }
        return base + "/api/avatar/" + member.avatar + ".jpg";
    }

    public static String channelName() {
        return channelName;
    }

    public static List<Chip> chips() {
        return chips;
    }

    public static void addListener(Runnable listener) {
        listeners.add(listener);
    }

    public static void removeListener(Runnable listener) {
        listeners.remove(listener);
    }

    private static int colorFor(String name, String id) {
        String key = name == null || name.isEmpty() ? id : name;
        int hash = 17;
        for (int i = 0; i < key.length(); i++) {
            hash = hash * 31 + key.charAt(i);
        }
        int[] palette = {
                0xFF6D7BF5, 0xFF2EB89E, 0xFFF28B6B,
                0xFFD56B9C, 0xFF5B9BE8, 0xFFB08CE8
        };
        return palette[Math.abs(hash) % palette.length];
    }
}
