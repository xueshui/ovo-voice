package cn.iqovo.v.ui;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.util.AttributeSet;
import android.view.View;

/**
 * 自绘左右拨动开关：替换原生 CheckBox，与 OVO 的圆角半透明风格一致。
 */
public final class ToggleSwitch extends View {
    public interface OnCheckedChangeListener {
        void onCheckedChanged(ToggleSwitch view, boolean checked);
    }

    private static final int COLOR_OFF = Color.parseColor("#2A2E3A");
    private static final int COLOR_ON = Color.parseColor("#7C8CF8");
    private static final int COLOR_THUMB = Color.parseColor("#F4F6FF");

    private final Paint trackPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint thumbPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private boolean checked;
    private float progress;
    private OnCheckedChangeListener listener;
    private ValueAnimator animator;

    public ToggleSwitch(Context context) {
        this(context, null);
    }

    public ToggleSwitch(Context context, AttributeSet attrs) {
        super(context, attrs);
        setClickable(true);
        setFocusable(true);
        trackPaint.setStyle(Paint.Style.FILL);
        thumbPaint.setStyle(Paint.Style.FILL);
        thumbPaint.setColor(COLOR_THUMB);
    }

    public boolean isChecked() {
        return checked;
    }

    public void setChecked(boolean value) {
        setChecked(value, true);
    }

    public void setChecked(boolean value, boolean animate) {
        if (checked == value && progress == (value ? 1f : 0f)) {
            return;
        }
        checked = value;
        if (animator != null) {
            animator.cancel();
        }
        if (!animate) {
            progress = value ? 1f : 0f;
            invalidate();
            return;
        }
        animator = ValueAnimator.ofFloat(progress, value ? 1f : 0f);
        animator.setDuration(160);
        animator.addUpdateListener(animation -> {
            progress = (float) animation.getAnimatedValue();
            invalidate();
        });
        animator.start();
    }

    public void setOnCheckedChangeListener(OnCheckedChangeListener value) {
        listener = value;
    }

    @Override
    public boolean performClick() {
        toggle();
        return super.performClick();
    }

    private void toggle() {
        setChecked(!checked, true);
        if (listener != null) {
            listener.onCheckedChanged(this, checked);
        }
    }

    @Override
    protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
        int width = resolve(widthMeasureSpec, dp(48));
        int height = resolve(heightMeasureSpec, dp(28));
        setMeasuredDimension(width, height);
    }

    private int resolve(int spec, int fallback) {
        int mode = MeasureSpec.getMode(spec);
        int size = MeasureSpec.getSize(spec);
        if (mode == MeasureSpec.EXACTLY) {
            return size;
        }
        if (mode == MeasureSpec.AT_MOST) {
            return Math.min(fallback, size);
        }
        return fallback;
    }

    @Override
    protected void onDraw(Canvas canvas) {
        float h = getHeight();
        float w = getWidth();
        float radius = h / 2f;
        int color = blend(COLOR_OFF, COLOR_ON, progress);
        trackPaint.setColor(color);
        canvas.drawRoundRect(0, 0, w, h, radius, radius, trackPaint);

        float inset = dp(3);
        float thumbRadius = radius - inset;
        float start = radius;
        float end = w - radius;
        float cx = start + (end - start) * progress;
        canvas.drawCircle(cx, radius, thumbRadius, thumbPaint);
    }

    private static int blend(int from, int to, float t) {
        int r = (int) (Color.red(from) + (Color.red(to) - Color.red(from)) * t);
        int g = (int) (Color.green(from) + (Color.green(to) - Color.green(from)) * t);
        int b = (int) (Color.blue(from) + (Color.blue(to) - Color.blue(from)) * t);
        return Color.rgb(r, g, b);
    }

    private int dp(int value) {
        return (int) (value * getResources().getDisplayMetrics().density + 0.5f);
    }
}
