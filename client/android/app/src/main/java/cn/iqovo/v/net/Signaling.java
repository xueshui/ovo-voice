package cn.iqovo.v.net;

import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/**
 * 信令会话：复用服务端 JSON 协议，维护房间 / 频道 / 成员状态。
 * 所有状态变更都切回主线程，UI 与悬浮窗可直接读取。
 */
public final class Signaling {
    public interface Listener {
        void onConnected(String id, String name);
        void onDisconnected(String reason);
        void onUpdate();
        void onError(String message);
        void onSignal(String from, JSONObject data);
    }

    private static final String TAG = "OVO-Signal";

    private final Handler main = new Handler(Looper.getMainLooper());
    private final java.util.concurrent.ExecutorService sender =
            new java.util.concurrent.ThreadPoolExecutor(0, 1, 30, java.util.concurrent.TimeUnit.SECONDS,
                    new java.util.concurrent.LinkedBlockingQueue<>(), runnable -> {
                        Thread thread = new Thread(runnable, "ovo-signal-send");
                        thread.setDaemon(true);
                        return thread;
                    });
    private final List<Models.Summary> guilds = new ArrayList<>();
    private final List<Models.Member> channelMembers = new ArrayList<>();
    private final Listener listener;

    private WsClient client;
    private Models.Guild guild;
    private String myId = "";
    private String myName = "";
    private String myAvatar = "";
    private String currentChannelId;
    private String lastError = "";
    private String lastErrorCode = "";
    private String pendingJoinCode = "";
    private String lastUrl = "";
    private boolean connected;
    private boolean muted;

    public Signaling(Listener listener) {
        this.listener = listener;
    }

    public void connect(String url, String name) {
        disconnect();
        final String target;
        try {
            target = WsClient.normalizeUrl(url);
        } catch (Exception ex) {
            listener.onDisconnected(ex.getMessage() == null ? "地址无效" : ex.getMessage());
            return;
        }
        final String nick = name == null || name.trim().isEmpty() ? "语音用户" : name.trim();
        final WsClient[] holder = new WsClient[1];
        final WsClient ws = new WsClient(new WsClient.Listener() {
            @Override
            public void onOpen() {
                main.post(() -> {
                    if (client != holder[0]) {
                        return;
                    }
                    try {
                        final String payload = new JSONObject().put("type", "hello").put("name", nick).toString();
                        sender.execute(() -> {
                            try {
                                holder[0].sendText(payload);
                            } catch (Exception ex) {
                                Log.w(TAG, "发送昵称失败", ex);
                            }
                        });
                    } catch (Exception ex) {
                        notifyError("发送昵称失败: " + ex.getMessage());
                    }
                });
            }

            @Override
            public void onMessage(String text) {
                main.post(() -> {
                    if (client == holder[0]) {
                        handle(text);
                    }
                });
            }

            @Override
            public void onClosed(String reason) {
                main.post(() -> {
                    if (client != holder[0]) {
                        return;
                    }
                    client = null;
                    connected = false;
                    clearState();
                    listener.onDisconnected(reason);
                    listener.onUpdate();
                });
            }
        });
        holder[0] = ws;
        client = ws;
        lastUrl = target;
        lastError = "";
        lastErrorCode = "";
        new Thread(() -> {
            try {
                ws.connect(target);
            } catch (Exception ex) {
                main.post(() -> {
                    if (client == ws) {
                        client = null;
                        listener.onDisconnected(ex.getMessage() == null ? "连接失败" : ex.getMessage());
                    }
                });
            }
        }, "ovo-signal-connect").start();
    }

    public void disconnect() {
        WsClient old = client;
        client = null;
        connected = false;
        clearState();
        if (old != null) {
            old.close();
        }
    }

    private void clearState() {
        guild = null;
        guilds.clear();
        channelMembers.clear();
        currentChannelId = null;
        myId = "";
        myName = "";
        myAvatar = "";
        muted = false;
    }

    private void handle(String text) {
        try {
            JSONObject msg = new JSONObject(text);
            String type = msg.optString("type", "");
            switch (type) {
                case "welcome":
                    myId = msg.optString("id");
                    myName = msg.optString("name");
                    connected = true;
                    listener.onConnected(myId, myName);
                    break;
                case "guild_list":
                    parseGuildList(msg.optJSONArray("guilds"));
                    break;
                case "guild_state":
                    applyGuild(msg.optJSONObject("guild"));
                    pendingJoinCode = "";
                    break;
                case "guild_updated":
                    applyGuild(msg.optJSONObject("guild"));
                    break;
                case "channel_state":
                    currentChannelId = msg.optString("channelId", null);
                    channelMembers.clear();
                    parseMembersInto(msg.optJSONArray("members"), channelMembers);
                    syncOwnMuted();
                    break;
                case "channel_member_joined": {
                    Models.Member joined = parseMember(msg.optJSONObject("member"));
                    if (joined != null) {
                        removeMember(channelMembers, joined.id);
                        channelMembers.add(joined);
                    }
                    break;
                }
                case "channel_member_left":
                    removeMember(channelMembers, msg.optString("id"));
                    break;
                case "guild_member_joined": {
                    Models.Member joined = parseMember(msg.optJSONObject("member"));
                    if (joined != null && guild != null) {
                        removeMember(guild.members, joined.id);
                        guild.members.add(joined);
                    }
                    break;
                }
                case "guild_member_left":
                    if (guild != null) {
                        removeMember(guild.members, msg.optString("id"));
                    }
                    break;
                case "member_updated": {
                    Models.Member updated = parseMember(msg.optJSONObject("member"));
                    if (updated != null) {
                        applyMemberUpdate(updated);
                    }
                    break;
                }
                case "signal": {
                    JSONObject data = msg.optJSONObject("data");
                    if (data != null) {
                        listener.onSignal(msg.optString("from"), data);
                    }
                    break;
                }
                case "error": {
                    lastError = msg.optString("message", "未知错误");
                    lastErrorCode = msg.optString("code", "");
                    listener.onError(lastError);
                    break;
                }
                default:
                    return;
            }
            listener.onUpdate();
        } catch (Exception ex) {
            Log.w(TAG, "消息解析失败", ex);
        }
    }

    private void parseGuildList(JSONArray array) {
        guilds.clear();
        if (array == null) {
            return;
        }
        for (int i = 0; i < array.length(); i++) {
            JSONObject item = array.optJSONObject(i);
            if (item == null) {
                continue;
            }
            Models.Summary summary = new Models.Summary();
            summary.id = item.optString("id");
            summary.name = item.optString("name");
            summary.code = item.optString("code");
            summary.header = item.optString("header");
            summary.locked = item.optBoolean("locked");
            summary.channelCount = item.optInt("channelCount");
            summary.memberCount = item.optInt("memberCount");
            guilds.add(summary);
        }
    }

    private void applyGuild(JSONObject obj) {
        if (obj == null) {
            return;
        }
        Models.Guild next = new Models.Guild();
        next.id = obj.optString("id");
        next.name = obj.optString("name");
        next.code = obj.optString("code");
        next.header = obj.optString("header");
        next.ownerId = obj.optString("ownerId");
        next.locked = obj.optBoolean("locked");
        JSONArray channels = obj.optJSONArray("channels");
        if (channels != null) {
            for (int i = 0; i < channels.length(); i++) {
                JSONObject ch = channels.optJSONObject(i);
                if (ch == null) {
                    continue;
                }
                Models.Channel channel = new Models.Channel();
                channel.id = ch.optString("id");
                channel.name = ch.optString("name");
                channel.memberCount = ch.optInt("memberCount");
                next.channels.add(channel);
            }
        }
        parseMembersInto(obj.optJSONArray("members"), next.members);
        guild = next;

        Models.Member me = findMember(next.members, myId);
        if (me != null) {
            myAvatar = me.avatar;
        }
        String ownChannel = me == null ? "" : (me.channelId == null ? "" : me.channelId);
        if (ownChannel.isEmpty()) {
            currentChannelId = null;
            channelMembers.clear();
        } else if (!ownChannel.equals(currentChannelId)) {
            currentChannelId = ownChannel;
            channelMembers.clear();
        }
        syncOwnMuted();
    }

    private void applyMemberUpdate(Models.Member updated) {
        if (guild != null) {
            for (int i = 0; i < guild.members.size(); i++) {
                Models.Member member = guild.members.get(i);
                if (member.id.equals(updated.id)) {
                    member.name = updated.name;
                    member.muted = updated.muted;
                    member.speaking = updated.speaking;
                    member.channelId = updated.channelId;
                    member.avatar = updated.avatar;
                    break;
                }
            }
            for (Models.Channel channel : guild.channels) {
                channel.memberCount = countInChannel(guild.members, channel.id);
            }
        }
        for (Models.Member member : channelMembers) {
            if (member.id.equals(updated.id)) {
                member.name = updated.name;
                member.muted = updated.muted;
                member.speaking = updated.speaking;
                member.channelId = updated.channelId;
                member.avatar = updated.avatar;
                break;
            }
        }
        if (updated.id.equals(myId)) {
            myAvatar = updated.avatar;
        }
        syncOwnMuted();
    }

    private void syncOwnMuted() {
        Models.Member me = findMember(channelMembers, myId);
        if (me != null) {
            muted = me.muted;
        }
    }

    private static int countInChannel(List<Models.Member> members, String channelId) {
        int count = 0;
        for (Models.Member member : members) {
            if (channelId.equals(member.channelId)) {
                count++;
            }
        }
        return count;
    }

    private static void parseMembersInto(JSONArray array, List<Models.Member> target) {
        if (array == null) {
            return;
        }
        for (int i = 0; i < array.length(); i++) {
            Models.Member member = parseMember(array.optJSONObject(i));
            if (member != null) {
                target.add(member);
            }
        }
    }

    private static Models.Member parseMember(JSONObject obj) {
        if (obj == null) {
            return null;
        }
        Models.Member member = new Models.Member();
        member.id = obj.optString("id");
        member.name = obj.optString("name");
        member.muted = obj.optBoolean("muted");
        member.speaking = obj.optBoolean("speaking");
        member.channelId = obj.optString("channelId", "");
        member.avatar = obj.optString("avatar", "");
        return member;
    }

    private static void removeMember(List<Models.Member> list, String id) {
        for (Iterator<Models.Member> it = list.iterator(); it.hasNext(); ) {
            if (it.next().id.equals(id)) {
                it.remove();
                return;
            }
        }
    }

    private static Models.Member findMember(List<Models.Member> list, String id) {
        for (Models.Member member : list) {
            if (member.id.equals(id)) {
                return member;
            }
        }
        return null;
    }

    private void notifyError(String message) {
        lastError = message;
        listener.onError(message);
    }

    public void createGuild(String name, String header) {
        try {
            JSONObject payload = new JSONObject().put("type", "guild.create").put("name", name);
            if (header != null && !header.isEmpty()) {
                payload.put("header", header);
            }
            sendQuietly(payload);
        } catch (Exception ignored) {
        }
    }

    public void joinGuild(String guildId) {
        try {
            sendQuietly(new JSONObject().put("type", "guild.join").put("guildId", guildId));
        } catch (Exception ignored) {
        }
    }

    /** 按 6 位房间号加入；密码为空时由服务端返回 need_password。 */
    public void joinByCode(String code, String password) {
        String trimmed = code == null ? "" : code.trim();
        if (trimmed.isEmpty()) {
            return;
        }
        pendingJoinCode = trimmed;
        try {
            JSONObject payload = new JSONObject().put("type", "guild.join").put("code", trimmed);
            if (password != null && !password.isEmpty()) {
                payload.put("password", password);
            }
            sendQuietly(payload);
        } catch (Exception ignored) {
        }
    }

    /** 房主设置房间密码；空字符串表示取消密码。 */
    public void setPassword(String password) {
        try {
            sendQuietly(new JSONObject().put("type", "guild.setPassword")
                    .put("password", password == null ? "" : password));
        } catch (Exception ignored) {
        }
    }

    /** 切换头像：o1..o6 为默认头像，custom 由上传接口设置。 */
    public void setAvatar(String key) {
        if (key == null || key.isEmpty()) {
            return;
        }
        myAvatar = key;
        try {
            sendQuietly(new JSONObject().put("type", "avatar.set").put("avatar", key));
        } catch (Exception ignored) {
        }
    }

    public void leaveGuild() {
        try {
            sendQuietly(new JSONObject().put("type", "guild.leave"));
        } catch (Exception ignored) {
        }
    }

    public void addChannel(String name) {
        try {
            sendQuietly(new JSONObject().put("type", "guild.addChannel").put("name", name));
        } catch (Exception ignored) {
        }
    }

    public void joinChannel(String channelId) {
        try {
            sendQuietly(new JSONObject().put("type", "channel.join").put("channelId", channelId));
        } catch (Exception ignored) {
        }
    }

    public void leaveChannel() {
        try {
            sendQuietly(new JSONObject().put("type", "channel.leave"));
        } catch (Exception ignored) {
        }
    }

    public void setMuted(boolean value) {
        try {
            sendQuietly(new JSONObject().put("type", "state").put("muted", value));
        } catch (Exception ignored) {
        }
    }

    public void setSpeaking(boolean value) {
        main.post(() -> {
            try {
                sendQuietly(new JSONObject().put("type", "state").put("speaking", value));
            } catch (Exception ignored) {
            }
        });
    }

    public void sendSignal(String to, JSONObject data) {
        try {
            sendQuietly(new JSONObject().put("type", "signal").put("to", to).put("data", data));
        } catch (Exception ignored) {
        }
    }

    private void sendQuietly(JSONObject payload) {
        final String text = payload.toString();
        sender.execute(() -> {
            WsClient ws = client;
            if (ws == null || !connected) {
                return;
            }
            try {
                ws.sendText(text);
            } catch (Exception ex) {
                Log.w(TAG, "发送失败", ex);
                main.post(() -> notifyError("发送失败: " + ex.getMessage()));
            }
        });
    }

    public List<Models.Summary> getGuilds() {
        return guilds;
    }

    public Models.Guild getGuild() {
        return guild;
    }

    public List<Models.Member> getChannelMembers() {
        return channelMembers;
    }

    public String getCurrentChannelId() {
        return currentChannelId;
    }

    public String getChannelName() {
        if (guild == null || currentChannelId == null) {
            return "";
        }
        for (Models.Channel channel : guild.channels) {
            if (channel.id.equals(currentChannelId)) {
                return channel.name;
            }
        }
        return "";
    }

    public String getMyId() {
        return myId;
    }

    public String getMyName() {
        return myName;
    }

    public boolean isConnected() {
        return connected;
    }

    public boolean isInGuild() {
        return guild != null;
    }

    public boolean isInChannel() {
        return currentChannelId != null;
    }

    public boolean isMuted() {
        return muted;
    }

    public String getLastError() {
        return lastError;
    }

    public String getLastErrorCode() {
        return lastErrorCode;
    }

    public String getPendingJoinCode() {
        return pendingJoinCode;
    }

    public String getMyAvatar() {
        return myAvatar;
    }

    /** 由信令地址推导 HTTP 基地址，用于头像与头图接口。 */
    public String getHttpBase() {
        return httpBaseOf(lastUrl);
    }

    public static String httpBaseOf(String raw) {
        String url = raw == null ? "" : raw.trim();
        if (url.startsWith("wss://")) {
            url = "https://" + url.substring(6);
        } else if (url.startsWith("ws://")) {
            url = "http://" + url.substring(5);
        }
        int ws = url.lastIndexOf("/ws");
        if (ws > 0 && ws == url.length() - 3) {
            url = url.substring(0, ws);
        }
        while (url.endsWith("/")) {
            url = url.substring(0, url.length() - 1);
        }
        return url;
    }

    /** 解析成员头像地址：自定义头像按 clientId 取，默认头像按 o1..o6 取。 */
    public String avatarUrl(Models.Member member) {
        if (member == null || member.avatar == null || member.avatar.isEmpty()) {
            return "";
        }
        String base = getHttpBase();
        if (base.isEmpty()) {
            return "";
        }
        if ("custom".equals(member.avatar)) {
            return base + "/api/avatars/" + member.id + ".jpg";
        }
        return base + "/api/avatar/" + member.avatar + ".jpg";
    }

    /** 房间头图地址：custom 走房间自定义接口，其余走默认头图。 */
    public String headerUrl(String guildId, String header) {
        String base = getHttpBase();
        if (base.isEmpty() || header == null || header.isEmpty()) {
            return "";
        }
        if ("custom".equals(header)) {
            return base + "/api/guilds/" + guildId + "/header";
        }
        return base + "/api/header/" + header + ".jpg";
    }
}
