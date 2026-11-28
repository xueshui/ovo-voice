package cn.iqovo.v.net;

import java.util.ArrayList;
import java.util.List;

/** 与服务端协议一致的内存模型。房间纯内存，成员上限由服务端控制。 */
public final class Models {
    private Models() {
    }

    public static final class Member {
        public String id = "";
        public String name = "";
        public String channelId = "";
        public String avatar = "";
        public boolean muted;
        public boolean speaking;
    }

    public static final class Channel {
        public String id = "";
        public String name = "";
        public int memberCount;
    }

    public static final class Guild {
        public String id = "";
        public String name = "";
        public String code = "";
        public String header = "";
        public String ownerId = "";
        public boolean locked;
        public final List<Channel> channels = new ArrayList<>();
        public final List<Member> members = new ArrayList<>();
    }

    public static final class Summary {
        public String id = "";
        public String name = "";
        public String code = "";
        public String header = "";
        public boolean locked;
        public int channelCount;
        public int memberCount;
    }
}
