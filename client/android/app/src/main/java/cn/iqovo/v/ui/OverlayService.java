package cn.iqovo.v.ui;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Color;
import android.graphics.PixelFormat;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.provider.Settings;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.List;

/**
 * 安卓端桌面悬浮窗：屏幕左上角显示当前频道成员，谁说话谁高亮。
 * 使用 TYPE_APPLICATION_OVERLAY + 前台服务，未授予悬浮窗权限时不展示。
 */
public final class OverlayService extends Service {
    private static final String CHANNEL_ID = "ovo_overlay";
    private static final int NOTIFICATION_ID = 101;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable refresh = this::render;

    private WindowManager windowManager;
    private View overlayView;
    private LinearLayout chipContainer;
    private TextView titleView;

    public static void start(Context context) {
        Intent intent = new Intent(context, OverlayService.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            context.startForegroundService(intent);
        } else {
            context.startService(intent);
        }
    }

    public static void stop(Context context) {
        context.stopService(new Intent(context, OverlayService.class));
    }

    @Override
    public void onCreate() {
        super.onCreate();
        if (!Settings.canDrawOverlays(this)) {
            stopSelf();
            return;
        }
        startForegroundCompat();
        windowManager = (WindowManager) getSystemService(WINDOW_SERVICE);
        addOverlay();
        OverlayBus.addListener(refresh);
        render();
    }

    private void startForegroundCompat() {
        NotificationManager manager = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel = new NotificationChannel(
                    CHANNEL_ID, "OVO 悬浮窗", NotificationManager.IMPORTANCE_LOW);
            channel.setShowBadge(false);
            manager.createNotificationChannel(channel);
        }
        Intent intent = new Intent(this, MainActivity.class);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            flags |= PendingIntent.FLAG_IMMUTABLE;
        }
        PendingIntent pending = PendingIntent.getActivity(this, 0, intent, flags);
        Notification.Builder builder = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        builder.setSmallIcon(android.R.drawable.ic_btn_speak_now)
                .setContentTitle("OVO 连接你我")
                .setContentText("频道悬浮窗已开启")
                .setContentIntent(pending)
                .setOngoing(true);
        Notification notification = builder.build();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
    }

    private void addOverlay() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundResource(cn.iqovo.v.R.drawable.bg_panel);
        int pad = dp(10);
        root.setPadding(pad, dp(8), pad, dp(8));

        titleView = new TextView(this);
        titleView.setTextColor(Color.parseColor("#D8DBEA"));
        titleView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        titleView.setSingleLine(true);
        titleView.setEllipsize(TextUtils.TruncateAt.END);
        root.addView(titleView);

        HorizontalScrollView scroller = new HorizontalScrollView(this);
        scroller.setHorizontalScrollBarEnabled(false);
        scroller.setVerticalScrollBarEnabled(false);
        chipContainer = new LinearLayout(this);
        chipContainer.setOrientation(LinearLayout.HORIZONTAL);
        chipContainer.setPadding(0, dp(6), 0, 0);
        scroller.addView(chipContainer, new HorizontalScrollView.LayoutParams(
                HorizontalScrollView.LayoutParams.WRAP_CONTENT,
                HorizontalScrollView.LayoutParams.WRAP_CONTENT));
        root.addView(scroller);

        int width = getResources().getDisplayMetrics().widthPixels - dp(18);
        WindowManager.LayoutParams params = new WindowManager.LayoutParams(
                width,
                WindowManager.LayoutParams.WRAP_CONTENT,
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                        ? WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
                        : WindowManager.LayoutParams.TYPE_PHONE,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                        | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                        | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT);
        params.gravity = Gravity.TOP | Gravity.START;
        params.x = dp(9);
        params.y = dp(46);
        overlayView = root;
        windowManager.addView(overlayView, params);
    }

    private void render() {
        if (chipContainer == null) {
            return;
        }
        String channel = OverlayBus.channelName();
        List<OverlayBus.Chip> chips = OverlayBus.chips();
        if (channel.isEmpty()) {
            overlayView.setVisibility(View.GONE);
            return;
        }
        overlayView.setVisibility(View.VISIBLE);
        titleView.setText(channel + " · " + chips.size() + " 人在频道");
        chipContainer.removeAllViews();
        if (chips.isEmpty()) {
            TextView hint = new TextView(this);
            hint.setText("等待成员加入…");
            hint.setTextColor(Color.parseColor("#8D92A3"));
            hint.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
            chipContainer.addView(hint);
            return;
        }
        for (OverlayBus.Chip chip : chips) {
            chipContainer.addView(buildChip(chip));
        }
    }

    private View buildChip(OverlayBus.Chip chip) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setBackgroundResource(chip.speaking
                ? cn.iqovo.v.R.drawable.bg_chip_speaking
                : cn.iqovo.v.R.drawable.bg_chip);
        row.setPadding(dp(6), dp(4), dp(9), dp(4));
        LinearLayout.LayoutParams rowParams = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        rowParams.setMargins(0, 0, dp(6), 0);
        row.setLayoutParams(rowParams);

        FrameLayout avatarBox = new FrameLayout(this);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(chip.color);
        avatarBox.setBackground(circle);

        TextView letter = new TextView(this);
        letter.setText(initial(chip.name));
        letter.setTextColor(Color.parseColor("#10131C"));
        letter.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        letter.setGravity(Gravity.CENTER);
        avatarBox.addView(letter, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        ImageView picture = new ImageView(this);
        picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
        avatarBox.addView(picture, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        ImageLoader.avatar(picture, letter, chip.avatarUrl);

        LinearLayout.LayoutParams avatarParams = new LinearLayout.LayoutParams(dp(22), dp(22));
        row.addView(avatarBox, avatarParams);

        TextView name = new TextView(this);
        name.setText(chip.name);
        name.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        name.setTextColor(Color.parseColor(chip.speaking ? "#FFFFFF" : "#D8DBEA"));
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setMaxWidth(dp(110));
        LinearLayout.LayoutParams nameParams = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        nameParams.setMargins(dp(6), 0, 0, 0);
        row.addView(name, nameParams);

        if (chip.muted) {
            TextView muted = new TextView(this);
            muted.setText("静音");
            muted.setTextSize(TypedValue.COMPLEX_UNIT_SP, 9);
            muted.setTextColor(Color.parseColor("#FF7A7A"));
            LinearLayout.LayoutParams mutedParams = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
            mutedParams.setMargins(dp(5), 0, 0, 0);
            row.addView(muted, mutedParams);
        }
        return row;
    }

    private static String initial(String name) {
        if (name == null || name.isEmpty()) {
            return "?";
        }
        return name.substring(0, 1).toUpperCase();
    }

    private int dp(int value) {
        return (int) (value * getResources().getDisplayMetrics().density + 0.5f);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        OverlayBus.removeListener(refresh);
        if (overlayView != null && windowManager != null) {
            try {
                windowManager.removeView(overlayView);
            } catch (Exception ignored) {
            }
            overlayView = null;
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
