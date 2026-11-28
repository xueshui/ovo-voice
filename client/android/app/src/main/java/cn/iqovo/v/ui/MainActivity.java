package cn.iqovo.v.ui;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.text.InputType;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.io.InputStream;
import java.util.List;

import cn.iqovo.v.Prefs;
import cn.iqovo.v.R;
import cn.iqovo.v.SelfTest;
import cn.iqovo.v.audio.VoiceEngine;
import cn.iqovo.v.net.MediaApi;
import cn.iqovo.v.net.Models;
import cn.iqovo.v.net.Signaling;
import cn.iqovo.v.net.WsClient;

/**
 * OVO 安卓客户端主界面：纯语音、房间 → 最多 6 个语音频道、圆角半透明、可自定义背景。
 * 无 AndroidX / 无第三方依赖，原生 View + 单 Activity，尽量降低内存与 CPU。
 */
public final class MainActivity extends Activity implements Signaling.Listener {

    private static final int REQ_OVERLAY = 100;
    private static final int REQ_IMAGE = 101;
    private static final int REQ_AUDIO = 102;
    private static final int REQ_NOTIFICATION = 103;
    private static final int REQ_HEADER_IMAGE = 104;
    private static final int REQ_AVATAR_IMAGE = 105;

    private static final String[][] PRESETS = {
            {"deep", "深空", "#1C1F2E", "#0B0C11"},
            {"aurora", "极光", "#0E2F2C", "#0A1220"},
            {"lava", "熔岩", "#3B1D24", "#120E13"},
            {"dusk", "暮光", "#271E3D", "#0F1118"},
            {"ocean", "海洋", "#0F2B3C", "#0A1016"},
            {"graphite", "石墨", "#26282F", "#0F1014"},
    };

    private static final String[][] HEADERS = {
            {"aurora", "极光"}, {"dusk", "暮光"}, {"ember", "余烬"},
            {"ocean", "海洋"}, {"forest", "森林"}, {"mono", "石墨"},
    };

    private static final String[] AVATAR_KEYS = {"o1", "o2", "o3", "o4", "o5", "o6"};

    private Signaling signaling;
    private VoiceEngine voice;

    private ImageView backdrop;
    private ImageView imgGuildHeader;
    private View pageHome;
    private View pageGuild;
    private View settingsPanel;
    private LinearLayout containerRooms;
    private LinearLayout containerChannels;
    private LinearLayout containerMembers;
    private LinearLayout containerPresets;
    private LinearLayout containerHeaders;
    private LinearLayout containerAvatars;
    private TextView txtConnectStatus;
    private TextView txtGuildName;
    private TextView txtGuildMeta;
    private TextView txtGuildCode;
    private TextView txtMembersEmpty;
    private TextView txtOverlayHint;
    private TextView txtRoomsEmpty;
    private EditText inputServer;
    private EditText inputName;
    private EditText inputGuild;
    private EditText inputChannel;
    private EditText inputSearch;
    private Button btnConnect;
    private Button btnAddChannel;
    private Button btnMute;
    private Button btnSetPassword;
    private ToggleSwitch switchOverlay;

    private String selectedHeader = "aurora";
    private boolean showGuildPage;
    private boolean pendingVoice;
    private boolean overlayStarted;
    private boolean bindingOverlay;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);
        applySystemBars();

        bindViews();
        signaling = new Signaling(this);
        inputServer.setText(Prefs.server(this));
        inputName.setText(Prefs.name(this));
        applyBackground(Prefs.background(this), Prefs.backgroundUri(this), false);

        bindingOverlay = true;
        switchOverlay.setChecked(Prefs.overlay(this), false);
        bindingOverlay = false;
        updateOverlayHint();

        setupListeners();
        renderPresets();
        renderHeaderChooser();
        renderAvatars();
        render();

        if (getIntent().getBooleanExtra("ovo.selftest", false)) {
            String url = getIntent().getStringExtra("ovo.selftest.url");
            new Thread(() -> SelfTest.run(this, url), "ovo-selftest").start();
        }
    }

    private void applySystemBars() {
        Window window = getWindow();
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.parseColor("#0B0D1A"));
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.setNavigationBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            window.setDecorFitsSystemWindows(false);
        } else {
            window.getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    private void bindViews() {
        backdrop = findViewById(R.id.backdrop);
        imgGuildHeader = findViewById(R.id.imgGuildHeader);
        pageHome = findViewById(R.id.pageHome);
        pageGuild = findViewById(R.id.pageGuild);
        settingsPanel = findViewById(R.id.settingsPanel);
        containerRooms = findViewById(R.id.containerRooms);
        containerChannels = findViewById(R.id.containerChannels);
        containerMembers = findViewById(R.id.containerMembers);
        containerPresets = findViewById(R.id.containerPresets);
        containerHeaders = findViewById(R.id.containerHeaders);
        containerAvatars = findViewById(R.id.containerAvatars);
        txtConnectStatus = findViewById(R.id.txtConnectStatus);
        txtGuildName = findViewById(R.id.txtGuildName);
        txtGuildMeta = findViewById(R.id.txtGuildMeta);
        txtGuildCode = findViewById(R.id.txtGuildCode);
        txtMembersEmpty = findViewById(R.id.txtMembersEmpty);
        txtOverlayHint = findViewById(R.id.txtOverlayHint);
        txtRoomsEmpty = findViewById(R.id.txtRoomsEmpty);
        inputServer = findViewById(R.id.inputServer);
        inputName = findViewById(R.id.inputName);
        inputGuild = findViewById(R.id.inputGuild);
        inputChannel = findViewById(R.id.inputChannel);
        inputSearch = findViewById(R.id.inputSearch);
        btnConnect = findViewById(R.id.btnConnect);
        btnAddChannel = findViewById(R.id.btnAddChannel);
        btnMute = findViewById(R.id.btnMute);
        btnSetPassword = findViewById(R.id.btnSetPassword);
        switchOverlay = findViewById(R.id.switchOverlay);
    }

    private void setupListeners() {
        btnConnect.setOnClickListener(v -> {
            if (signaling.isConnected()) {
                stopVoice();
                signaling.disconnect();
                return;
            }
            String url;
            try {
                url = WsClient.normalizeUrl(inputServer.getText().toString().trim());
            } catch (Exception ex) {
                toast(ex.getMessage() == null
                        ? "地址无效，例如 ws://[IPv6]:8126/ws"
                        : ex.getMessage());
                return;
            }
            String name = inputName.getText().toString().trim();
            Prefs.setServer(this, url);
            Prefs.setName(this, name);
            btnConnect.setEnabled(false);
            btnConnect.setText("连接中…");
            txtConnectStatus.setText("正在连接 " + url + " …");
            signaling.connect(url, name);
        });

        findViewById(R.id.btnSearchJoin).setOnClickListener(v -> joinByInput());
        inputSearch.setOnEditorActionListener((v, actionId, event) -> {
            joinByInput();
            return true;
        });

        findViewById(R.id.btnCreateGuild).setOnClickListener(v -> {
            if (!signaling.isConnected()) {
                toast("请先连接服务器");
                return;
            }
            String name = inputGuild.getText().toString().trim();
            signaling.createGuild(name.isEmpty() ? "我的语音房" : name, selectedHeader);
            inputGuild.setText("");
            showGuildPage = true;
        });

        findViewById(R.id.btnSettings).setOnClickListener(v -> toggleSettings());
        findViewById(R.id.btnCloseSettings).setOnClickListener(v -> toggleSettings());

        findViewById(R.id.btnBack).setOnClickListener(v -> {
            showGuildPage = false;
            render();
        });

        btnAddChannel.setOnClickListener(v -> {
            String name = inputChannel.getText().toString().trim();
            signaling.addChannel(name.isEmpty() ? "语音频道" : name);
            inputChannel.setText("");
        });

        btnMute.setOnClickListener(v -> {
            if (!signaling.isInChannel()) {
                return;
            }
            boolean next = !signaling.isMuted();
            signaling.setMuted(next);
            if (voice != null) {
                voice.setMuted(next);
            }
            render();
        });

        findViewById(R.id.btnLeaveChannel).setOnClickListener(v -> {
            stopVoice();
            pendingVoice = false;
            signaling.leaveChannel();
            syncOverlay();
        });

        findViewById(R.id.btnLeaveGuild).setOnClickListener(v -> {
            stopVoice();
            pendingVoice = false;
            showGuildPage = false;
            signaling.leaveGuild();
            syncOverlay();
        });

        findViewById(R.id.btnCopyCode).setOnClickListener(v -> copyGuildCode());
        txtGuildCode.setOnClickListener(v -> copyGuildCode());
        btnSetPassword.setOnClickListener(v -> showPasswordSettingDialog());
        findViewById(R.id.btnChangeHeader).setOnClickListener(v -> pickHeaderImage());

        findViewById(R.id.btnPickImage).setOnClickListener(v -> pickImage());
        findViewById(R.id.btnResetBg).setOnClickListener(v -> {
            Prefs.setBackground(this, "deep", null);
            applyBackground("deep", null, true);
        });
        findViewById(R.id.btnUploadAvatar).setOnClickListener(v -> pickAvatarImage());

        switchOverlay.setOnCheckedChangeListener((button, checked) -> {
            if (bindingOverlay) {
                return;
            }
            if (!checked) {
                Prefs.setOverlay(this, false);
                syncOverlay();
                return;
            }
            if (!Settings.canDrawOverlays(this)) {
                Prefs.setOverlay(this, false);
                bindingOverlay = true;
                switchOverlay.setChecked(false);
                bindingOverlay = false;
                toast("请先授予悬浮窗权限");
                Intent intent = new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                        Uri.parse("package:" + getPackageName()));
                startActivityForResult(intent, REQ_OVERLAY);
                return;
            }
            Prefs.setOverlay(this, true);
            if (Build.VERSION.SDK_INT >= 33
                    && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, REQ_NOTIFICATION);
            }
            syncOverlay();
        });
    }

    private void joinByInput() {
        if (!signaling.isConnected()) {
            toast("请先连接服务器");
            return;
        }
        String code = inputSearch.getText().toString().trim();
        if (code.length() < 6) {
            toast("请输入 6 位房间号");
            return;
        }
        settingsPanel.setVisibility(View.GONE);
        showGuildPage = true;
        signaling.joinByCode(code, "");
    }

    private void copyGuildCode() {
        Models.Guild guild = signaling.getGuild();
        if (guild == null || guild.code.isEmpty()) {
            return;
        }
        ClipboardManager manager = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        manager.setPrimaryClip(ClipData.newPlainText("OVO 房间号", guild.code));
        toast("房间号 " + guild.code + " 已复制");
    }

    private void showPasswordDialog(String code) {
        EditText input = new EditText(this);
        input.setHint("房间密码");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        input.setSingleLine(true);
        int pad = dp(18);
        input.setPadding(pad, pad / 2, pad, pad / 2);

        new AlertDialog.Builder(this)
                .setTitle("房间 " + code + " 需要密码")
                .setView(input)
                .setNegativeButton("取消", null)
                .setPositiveButton("加入", (dialog, which) -> {
                    String password = input.getText().toString().trim();
                    if (password.isEmpty()) {
                        toast("请输入密码");
                        return;
                    }
                    signaling.joinByCode(code, password);
                })
                .show();
    }

    private void showPasswordSettingDialog() {
        Models.Guild guild = signaling.getGuild();
        if (guild == null || !guild.ownerId.equals(signaling.getMyId())) {
            return;
        }
        EditText input = new EditText(this);
        input.setHint(guild.locked ? "输入新密码，留空取消密码" : "设置 4~32 位密码，留空取消");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        input.setSingleLine(true);
        int pad = dp(18);
        input.setPadding(pad, pad / 2, pad, pad / 2);

        new AlertDialog.Builder(this)
                .setTitle("房间密码")
                .setView(input)
                .setNegativeButton("取消", null)
                .setPositiveButton("保存", (dialog, which) -> {
                    String password = input.getText().toString().trim();
                    if (!password.isEmpty() && password.length() < 4) {
                        toast("密码至少 4 位");
                        return;
                    }
                    signaling.setPassword(password);
                })
                .show();
    }

    private void toggleSettings() {
        settingsPanel.setVisibility(settingsPanel.getVisibility() == View.VISIBLE ? View.GONE : View.VISIBLE);
        updateOverlayHint();
    }

    private void updateOverlayHint() {
        txtOverlayHint.setText(Settings.canDrawOverlays(this)
                ? "在屏幕左上角显示当前频道成员，谁说话谁高亮。"
                : "需要悬浮窗权限：开启时会跳转系统设置，授权后再次打开开关。");
    }

    @Override
    protected void onResume() {
        super.onResume();
        updateOverlayHint();
    }

    private void pickImage() {
        startImagePicker(REQ_IMAGE);
    }

    private void pickHeaderImage() {
        if (!signaling.isInGuild()) {
            toast("请先进入房间");
            return;
        }
        startImagePicker(REQ_HEADER_IMAGE);
    }

    private void pickAvatarImage() {
        if (!signaling.isConnected()) {
            toast("请先连接服务器");
            return;
        }
        startImagePicker(REQ_AVATAR_IMAGE);
    }

    private void startImagePicker(int requestCode) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("image/*");
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        startActivityForResult(intent, requestCode);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_OVERLAY) {
            if (Settings.canDrawOverlays(this)) {
                toast("悬浮窗权限已授予，请再次开启开关");
                txtOverlayHint.setText("在屏幕左上角显示当前频道成员，谁说话谁高亮。");
            }
            return;
        }
        if (resultCode == RESULT_OK && data != null && data.getData() != null) {
            Uri uri = data.getData();
            try {
                getContentResolver().takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (Exception ignored) {
            }
            if (requestCode == REQ_IMAGE) {
                Prefs.setBackground(this, "custom", uri.toString());
                applyBackground("custom", uri.toString(), true);
            } else if (requestCode == REQ_HEADER_IMAGE) {
                uploadGuildHeader(uri);
            } else if (requestCode == REQ_AVATAR_IMAGE) {
                uploadAvatar(uri);
            }
        }
    }

    private void uploadGuildHeader(Uri uri) {
        Models.Guild guild = signaling.getGuild();
        if (guild == null) {
            return;
        }
        String base = signaling.getHttpBase();
        String url = base + "/api/guilds/" + guild.id + "/header?clientId=" + signaling.getMyId();
        txtConnectStatus.setText("正在上传房间头图…");
        MediaApi.uploadImage(this, url, uri, (ok, message) -> {
            if (ok) {
                txtConnectStatus.setText("房间头图已更新");
                toast("房间头图已更新");
            } else {
                txtConnectStatus.setText(message);
                toast(message);
            }
        });
    }

    private void uploadAvatar(Uri uri) {
        String base = signaling.getHttpBase();
        String url = base + "/api/avatars?clientId=" + signaling.getMyId();
        txtConnectStatus.setText("正在上传头像…");
        MediaApi.uploadImage(this, url, uri, (ok, message) -> {
            if (ok) {
                Prefs.setAvatar(this, "");
                txtConnectStatus.setText("头像已更新");
                toast("头像已更新");
                renderAvatars();
            } else {
                txtConnectStatus.setText(message);
                toast(message);
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_AUDIO) {
            boolean granted = grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED;
            if (granted) {
                startVoice();
            } else {
                toast("需要麦克风权限才能语音");
                txtConnectStatus.setText("未获得麦克风权限，只能查看成员");
            }
        }
    }

    // ---------- Signaling.Listener ----------

    @Override
    public void onConnected(String id, String name) {
        btnConnect.setEnabled(true);
        btnConnect.setText("断开");
        txtConnectStatus.setText("已连接 · " + name);
        String saved = Prefs.avatar(this);
        if (!saved.isEmpty()) {
            signaling.setAvatar(saved);
        }
        render();
    }

    @Override
    public void onDisconnected(String reason) {
        stopVoice();
        pendingVoice = false;
        overlayStarted = false;
        OverlayBus.clear();
        OverlayService.stop(this);
        btnConnect.setEnabled(true);
        btnConnect.setText("连接");
        txtConnectStatus.setText("连接已断开：" + reason);
        render();
    }

    @Override
    public void onUpdate() {
        String mine = signaling.getMyAvatar();
        if (Prefs.avatar(this).isEmpty() && mine != null && mine.matches("o[1-6]")) {
            Prefs.setAvatar(this, mine);
            renderAvatars();
        }
        render();
        if (pendingVoice && signaling.isInChannel()) {
            pendingVoice = false;
            ensureAudioThenStart();
        } else if (voice != null && voice.isRunning()) {
            voice.updatePeers(signaling.getChannelMembers());
        }
        syncOverlay();
    }

    @Override
    public void onError(String message) {
        String code = signaling.getLastErrorCode();
        String joinCode = signaling.getPendingJoinCode();
        if (("need_password".equals(code) || "bad_password".equals(code)) && !joinCode.isEmpty()) {
            showPasswordDialog(joinCode);
            return;
        }
        if (!"channel_add_failed".equals(code)) {
            txtConnectStatus.setText("提示：" + message);
        }
        toast(message);
    }

    @Override
    public void onSignal(String from, JSONObject data) {
        if (voice != null) {
            voice.onSignal(from, data);
        }
    }

    // ---------- 渲染 ----------

    private void render() {
        boolean connected = signaling.isConnected();
        boolean inGuild = signaling.isInGuild();

        btnConnect.setEnabled(true);
        btnConnect.setText(connected ? "断开" : "连接");

        pageGuild.setVisibility(showGuildPage && inGuild ? View.VISIBLE : View.GONE);
        pageHome.setVisibility(showGuildPage && inGuild ? View.GONE : View.VISIBLE);

        renderRooms();

        Models.Guild guild = signaling.getGuild();
        if (guild != null) {
            txtGuildName.setText(guild.name);
            String meta = "在线 " + guild.members.size() + " 人";
            if (guild.locked) {
                meta += " · 需要密码";
            }
            txtGuildMeta.setText(meta);
            txtGuildCode.setText(guild.code.isEmpty() ? "------" : guild.code);
            renderGuildHeader(guild);
            btnSetPassword.setVisibility(guild.ownerId.equals(signaling.getMyId())
                    ? View.VISIBLE : View.GONE);
            renderChannels(guild);
            renderMembers();
        } else {
            txtGuildName.setText("语音房间");
            txtGuildMeta.setText("在线 0 人");
            txtGuildCode.setText("------");
            imgGuildHeader.setImageDrawable(null);
            containerChannels.removeAllViews();
            containerMembers.removeAllViews();
            txtMembersEmpty.setVisibility(View.VISIBLE);
        }

        btnMute.setText(signaling.isMuted() ? "取消静音" : "静音");
        boolean inChannel = signaling.isInChannel();
        btnMute.setEnabled(inChannel);
        findViewById(R.id.btnLeaveChannel).setEnabled(inGuild);
        findViewById(R.id.btnLeaveGuild).setEnabled(inGuild);
        findViewById(R.id.btnCopyCode).setEnabled(guild != null);
        findViewById(R.id.btnChangeHeader).setEnabled(guild != null);
    }

    private void renderGuildHeader(Models.Guild guild) {
        imgGuildHeader.setBackgroundResource(R.drawable.bg_input);
        imgGuildHeader.setClipToOutline(true);
        String url = signaling.headerUrl(guild.id, guild.header);
        if (url.isEmpty()) {
            imgGuildHeader.setImageDrawable(null);
            return;
        }
        ImageLoader.header(imgGuildHeader, url, null);
    }

    private void renderRooms() {
        containerRooms.removeAllViews();
        List<Models.Summary> rooms = signaling.getGuilds();
        if (rooms.isEmpty()) {
            txtRoomsEmpty.setVisibility(View.VISIBLE);
            return;
        }
        txtRoomsEmpty.setVisibility(View.GONE);
        for (Models.Summary room : rooms) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackgroundResource(R.drawable.bg_row);
            row.setPadding(dp(10), dp(9), dp(10), dp(9));
            LinearLayout.LayoutParams rowParams = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rowParams.bottomMargin = dp(6);
            row.setLayoutParams(rowParams);

            ImageView thumb = new ImageView(this);
            thumb.setBackgroundResource(R.drawable.bg_input);
            thumb.setClipToOutline(true);
            thumb.setScaleType(ImageView.ScaleType.CENTER_CROP);
            String headerUrl = signaling.headerUrl(room.id, room.header);
            if (!headerUrl.isEmpty()) {
                ImageLoader.header(thumb, headerUrl, null);
            }
            LinearLayout.LayoutParams thumbParams = new LinearLayout.LayoutParams(dp(58), dp(40));
            thumbParams.setMarginEnd(dp(10));
            row.addView(thumb, thumbParams);

            LinearLayout info = new LinearLayout(this);
            info.setOrientation(LinearLayout.VERTICAL);
            info.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView name = text(room.name, 14, "#EEF0FF", true);
            info.addView(name);
            LinearLayout metaRow = new LinearLayout(this);
            metaRow.setOrientation(LinearLayout.HORIZONTAL);
            metaRow.setGravity(Gravity.CENTER_VERTICAL);
            metaRow.setPadding(0, dp(3), 0, 0);
            TextView meta = text(room.memberCount + " 人在线", 11, "#8D92A3", false);
            metaRow.addView(meta);
            if (room.locked) {
                TextView lock = text("密码", 10, "#FFC978", false);
                lock.setPadding(dp(6), 0, 0, 0);
                metaRow.addView(lock);
            }
            if (!room.code.isEmpty()) {
                TextView code = text("房间号 " + room.code, 11, "#8D92A3", false);
                code.setPadding(dp(8), 0, 0, 0);
                code.setOnClickListener(v -> copyText(room.code, "房间号 " + room.code + " 已复制"));
                metaRow.addView(code);
            }
            info.addView(metaRow);
            row.addView(info);

            boolean current = signaling.getGuild() != null && signaling.getGuild().id.equals(room.id);
            TextView action = text(current ? "当前" : "进入", 12, "#E9EBF2", false);
            action.setBackgroundResource(R.drawable.bg_button_ghost);
            action.setPadding(dp(14), dp(7), dp(14), dp(7));
            View.OnClickListener enter = v -> {
                if (current) {
                    showGuildPage = true;
                    render();
                    return;
                }
                if (room.code.isEmpty()) {
                    signaling.joinGuild(room.id);
                } else {
                    signaling.joinByCode(room.code, "");
                }
                showGuildPage = true;
            };
            action.setOnClickListener(enter);
            row.addView(action);
            row.setOnClickListener(enter);
            containerRooms.addView(row);
        }
    }

    private void renderHeaderChooser() {
        containerHeaders.removeAllViews();
        String base = Signaling.httpBaseOf(serverUrl());
        for (String[] header : HEADERS) {
            FrameLayout box = new FrameLayout(this);
            GradientDrawable border = new GradientDrawable();
            border.setCornerRadius(dp(10));
            border.setColor(Color.parseColor("#1AFFFFFF"));
            if (header[0].equals(selectedHeader)) {
                border.setStroke(dp(2), Color.parseColor("#7C8CF8"));
            }
            box.setBackground(border);
            int pad = dp(3);
            box.setPadding(pad, pad, pad, pad);

            ImageView image = new ImageView(this);
            image.setBackgroundResource(R.drawable.bg_input);
            image.setClipToOutline(true);
            image.setScaleType(ImageView.ScaleType.CENTER_CROP);
            String url = base.isEmpty() ? "" : base + "/api/header/" + header[0] + ".jpg";
            if (!url.isEmpty()) {
                ImageLoader.header(image, url, null);
            }
            box.addView(image, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(64), dp(42));
            params.setMarginEnd(dp(8));
            box.setLayoutParams(params);
            box.setOnClickListener(v -> {
                selectedHeader = header[0];
                renderHeaderChooser();
            });
            box.setContentDescription("房间头图 " + header[1]);
            containerHeaders.addView(box);
        }
    }

    private void renderChannels(Models.Guild guild) {
        containerChannels.removeAllViews();
        String currentId = signaling.getCurrentChannelId();
        for (Models.Channel channel : guild.channels) {
            boolean current = channel.id.equals(currentId);
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackgroundResource(current ? R.drawable.bg_chip_speaking : R.drawable.bg_row);
            row.setPadding(dp(12), dp(10), dp(12), dp(10));
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            params.bottomMargin = dp(6);
            row.setLayoutParams(params);

            View dot = new View(this);
            GradientDrawable dotBg = new GradientDrawable();
            dotBg.setShape(GradientDrawable.OVAL);
            dotBg.setColor(Color.parseColor(current ? "#7C8CF8" : "#5C6070"));
            dot.setBackground(dotBg);
            LinearLayout.LayoutParams dotParams = new LinearLayout.LayoutParams(dp(8), dp(8));
            dotParams.setMarginEnd(dp(10));
            row.addView(dot, dotParams);

            TextView name = text(channel.name, 14, current ? "#FFFFFF" : "#E9EBF2", current);
            LinearLayout.LayoutParams nameParams = new LinearLayout.LayoutParams(0,
                    ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            row.addView(name, nameParams);

            TextView count = text(current ? "语音中 · " + channel.memberCount : channel.memberCount + " 人",
                    11, current ? "#CBD2FF" : "#8D92A3", false);
            row.addView(count);

            row.setOnClickListener(v -> {
                pendingVoice = true;
                showGuildPage = true;
                signaling.joinChannel(channel.id);
            });
            containerChannels.addView(row);
        }

        boolean canAdd = guild.channels.size() < 6;
        btnAddChannel.setAlpha(canAdd ? 1f : 0.45f);
    }

    private void renderMembers() {
        containerMembers.removeAllViews();
        List<Models.Member> members = signaling.getChannelMembers();
        if (members.isEmpty()) {
            txtMembersEmpty.setVisibility(View.VISIBLE);
            return;
        }
        txtMembersEmpty.setVisibility(View.GONE);
        for (Models.Member member : members) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackgroundResource(member.speaking && !member.muted
                    ? R.drawable.bg_chip_speaking : R.drawable.bg_row);
            row.setPadding(dp(10), dp(8), dp(12), dp(8));
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            params.bottomMargin = dp(6);
            row.setLayoutParams(params);

            row.addView(avatarView(member, 34));

            TextView name = text(member.name, 14, "#EEF0FF", false);
            LinearLayout.LayoutParams nameParams = new LinearLayout.LayoutParams(0,
                    ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            nameParams.setMarginStart(dp(10));
            row.addView(name, nameParams);

            String state = member.muted ? "已静音" : (member.speaking ? "说话中" : "在线");
            String color = member.muted ? "#FF7A7A" : (member.speaking ? "#AEB8FF" : "#8D92A3");
            row.addView(text(state, 11, color, member.speaking && !member.muted));
            containerMembers.addView(row);
        }
    }

    private void renderAvatars() {
        containerAvatars.removeAllViews();
        String base = Signaling.httpBaseOf(serverUrl());
        String current = Prefs.avatar(this);
        for (String key : AVATAR_KEYS) {
            FrameLayout box = new FrameLayout(this);
            GradientDrawable border = new GradientDrawable();
            border.setShape(GradientDrawable.OVAL);
            border.setColor(Color.TRANSPARENT);
            if (key.equals(current)) {
                border.setStroke(dp(2), Color.parseColor("#7C8CF8"));
            }
            box.setBackground(border);
            int pad = dp(3);
            box.setPadding(pad, pad, pad, pad);

            FrameLayout inner = new FrameLayout(this);
            GradientDrawable circle = new GradientDrawable();
            circle.setShape(GradientDrawable.OVAL);
            circle.setColor(Color.parseColor("#2A2E3A"));
            inner.setBackground(circle);

            TextView letter = new TextView(this);
            letter.setText(key.substring(1));
            letter.setTextColor(Color.parseColor("#EEF0FF"));
            letter.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
            letter.setGravity(Gravity.CENTER);
            inner.addView(letter, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            ImageView image = new ImageView(this);
            image.setScaleType(ImageView.ScaleType.CENTER_CROP);
            inner.addView(image, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            String url = base.isEmpty() ? "" : base + "/api/avatar/" + key + ".jpg";
            if (!url.isEmpty()) {
                ImageLoader.avatar(image, letter, url);
            }
            box.addView(inner, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(44), dp(44));
            params.setMarginEnd(dp(10));
            box.setLayoutParams(params);
            box.setOnClickListener(v -> {
                Prefs.setAvatar(this, key);
                if (signaling.isConnected()) {
                    signaling.setAvatar(key);
                }
                renderAvatars();
            });
            containerAvatars.addView(box);
        }
    }

    private View avatarView(Models.Member member, int sizeDp) {
        FrameLayout box = new FrameLayout(this);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(avatarColor(member));
        box.setBackground(circle);

        TextView letter = new TextView(this);
        letter.setText(initial(member.name));
        letter.setTextColor(Color.parseColor("#10131C"));
        letter.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        letter.setGravity(Gravity.CENTER);
        letter.setTypeface(letter.getTypeface(), android.graphics.Typeface.BOLD);
        box.addView(letter, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        ImageView image = new ImageView(this);
        image.setScaleType(ImageView.ScaleType.CENTER_CROP);
        box.addView(image, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        ImageLoader.avatar(image, letter, signaling.avatarUrl(member));

        box.setLayoutParams(new LinearLayout.LayoutParams(dp(sizeDp), dp(sizeDp)));
        return box;
    }

    // ---------- 音频 ----------

    private void ensureAudioThenStart() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_AUDIO);
            return;
        }
        startVoice();
    }

    private void startVoice() {
        if (!signaling.isInChannel()) {
            return;
        }
        if (voice == null) {
            voice = new VoiceEngine(signaling, new VoiceEngine.Listener() {
                @Override
                public void onSpeaking(boolean speaking) {
                    signaling.setSpeaking(speaking);
                }

                @Override
                public void onInfo(String message) {
                    txtConnectStatus.setText(message);
                }

                @Override
                public void onError(String message) {
                    txtConnectStatus.setText(message);
                }
            });
        }
        if (voice.isRunning()) {
            voice.updatePeers(signaling.getChannelMembers());
            return;
        }
        boolean started = voice.start(signaling.getChannelMembers(), signaling.getMyId());
        voice.setMuted(signaling.isMuted());
        if (!started) {
            pendingVoice = false;
        }
        syncOverlay();
    }

    private void stopVoice() {
        if (voice != null) {
            voice.stop();
        }
        if (signaling != null && signaling.isConnected()) {
            signaling.setSpeaking(false);
        }
    }

    // ---------- 悬浮窗 ----------

    private void syncOverlay() {
        boolean should = Prefs.overlay(this)
                && signaling.isInChannel()
                && Settings.canDrawOverlays(this);
        if (!should) {
            if (overlayStarted) {
                OverlayBus.clear();
                OverlayService.stop(this);
                overlayStarted = false;
            }
            return;
        }
        OverlayBus.publish(signaling.getChannelName(), signaling.getChannelMembers(), signaling.getHttpBase());
        if (!overlayStarted) {
            OverlayService.start(this);
            overlayStarted = true;
        }
    }

    // ---------- 背景 ----------

    private void renderPresets() {
        containerPresets.removeAllViews();
        for (String[] preset : PRESETS) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setBackgroundResource(R.drawable.bg_row);
            row.setPadding(dp(10), dp(7), dp(10), dp(7));
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            params.bottomMargin = dp(6);
            row.setLayoutParams(params);

            View preview = new View(this);
            GradientDrawable gradient = new GradientDrawable();
            gradient.setCornerRadius(dp(8));
            gradient.setOrientation(GradientDrawable.Orientation.TL_BR);
            gradient.setColors(new int[]{Color.parseColor(preset[2]), Color.parseColor(preset[3])});
            preview.setBackground(gradient);
            row.addView(preview, new LinearLayout.LayoutParams(dp(44), dp(30)));

            TextView name = text(preset[1], 13, "#E9EBF2", false);
            LinearLayout.LayoutParams nameParams = new LinearLayout.LayoutParams(0,
                    ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            nameParams.setMarginStart(dp(10));
            row.addView(name, nameParams);

            TextView apply = text("使用", 11, "#8D92A3", false);
            row.addView(apply);

            row.setOnClickListener(v -> {
                Prefs.setBackground(this, preset[0], null);
                applyBackground(preset[0], null, true);
            });
            containerPresets.addView(row);
        }
    }

    private void applyBackground(String key, String uri, boolean persist) {
        if ("custom".equals(key) && uri != null) {
            Bitmap bitmap = loadBitmap(uri);
            if (bitmap != null) {
                backdrop.setBackground(null);
                backdrop.setImageBitmap(bitmap);
                backdrop.setAlpha(0.62f);
                return;
            }
        }
        int[] colors = presetColors(key);
        backdrop.setImageDrawable(null);
        GradientDrawable gradient = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                new int[]{colors[0], colors[1]});
        backdrop.setBackground(gradient);
        backdrop.setAlpha(1f);
    }

    private static int[] presetColors(String key) {
        for (String[] preset : PRESETS) {
            if (preset[0].equals(key)) {
                return new int[]{Color.parseColor(preset[2]), Color.parseColor(preset[3])};
            }
        }
        return new int[]{Color.parseColor("#1C1F2E"), Color.parseColor("#0B0C11")};
    }

    private Bitmap loadBitmap(String uri) {
        try {
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            try (InputStream in = getContentResolver().openInputStream(Uri.parse(uri))) {
                BitmapFactory.decodeStream(in, null, bounds);
            }
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) {
                return null;
            }
            int sample = 1;
            int max = Math.max(bounds.outWidth, bounds.outHeight);
            while (max / sample > 1600) {
                sample *= 2;
            }
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inSampleSize = sample;
            try (InputStream in = getContentResolver().openInputStream(Uri.parse(uri))) {
                return BitmapFactory.decodeStream(in, null, options);
            }
        } catch (Exception ex) {
            return null;
        }
    }

    // ---------- 小工具 ----------

    private String serverUrl() {
        String url = inputServer == null ? "" : inputServer.getText().toString().trim();
        return url.isEmpty() ? Prefs.server(this) : url;
    }

    private void copyText(String value, String message) {
        ClipboardManager manager = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        manager.setPrimaryClip(ClipData.newPlainText("OVO", value));
        toast(message);
    }

    private TextView text(String value, int sp, String color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        view.setTextColor(Color.parseColor(color));
        view.setSingleLine(true);
        view.setEllipsize(TextUtils.TruncateAt.END);
        if (bold) {
            view.setTypeface(view.getTypeface(), android.graphics.Typeface.BOLD);
        }
        return view;
    }

    private static String initial(String name) {
        if (name == null || name.isEmpty()) {
            return "?";
        }
        return name.substring(0, 1).toUpperCase();
    }

    private static int avatarColor(Models.Member member) {
        String key = member.name == null || member.name.isEmpty() ? member.id : member.name;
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

    private int dp(int value) {
        return (int) (value * getResources().getDisplayMetrics().density + 0.5f);
    }

    private void toast(String message) {
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show();
    }

    @Override
    protected void onDestroy() {
        if (voice != null) {
            voice.stop();
        }
        if (signaling != null) {
            signaling.disconnect();
        }
        if (overlayStarted) {
            OverlayBus.clear();
            OverlayService.stop(this);
            overlayStarted = false;
        }
        super.onDestroy();
    }
}
