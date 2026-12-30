package id.tinydroid.home;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import java.util.*;
import tinydroid.Browse;
import tinydroid.Setelan;

import static tinydroid.Sys.tr;

/** What can be chosen: how many pictures a second, whether games may take what they want, and whether the status bar counts pictures. */
public class Atur extends Activity {
    private final List<Runnable> marks = new ArrayList<>();
    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }
    private TextView text(String s, float sp, int color, String font) { TextView t = new TextView(this); t.setText(s); t.setTextSize(sp); t.setTextColor(color); t.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_START); t.setTypeface(Typeface.create(font, 0)); return t; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        TextView title = text(tr("Settings"), 20, Color.WHITE, "sans-serif-medium");
        title.setGravity(Gravity.CENTER_VERTICAL); title.setBackgroundColor(Browse.DEEP); title.setPadding(dp(20), dp(24), dp(20), 0);
        root.addView(title, new LinearLayout.LayoutParams(-1, dp(80)));
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        l.setPadding(0, dp(8), 0, dp(24));
        ScrollView s = new ScrollView(this);
        s.addView(l);
        root.addView(s, new LinearLayout.LayoutParams(-1, 0, 1));

        section(l, tr("Frames per second (FPS)"));
        String[] what = { tr("Only draws when something has changed, in step with the monitor (about 60). Uses the least power."), tr("Less smooth, easiest on the CPU."), tr("Right for most monitors."), tr("For monitors with 90 Hz or more."), tr("For monitors with 120 Hz or more. Uses the most power.") };
        for (int i = 0; i < Setelan.FPS.length; i++) {
            int n = Setelan.FPS[i];
            row(l, n == 0 ? tr("Dynamic") : n + " FPS", what[i], true, () -> Setelan.fps() == n, () -> Setelan.fps(n));
        }
        l.addView(new Track(), new LinearLayout.LayoutParams(-1, dp(64)));
        TextView t = text(tr("This is how movement looks with the choice above. If an app can't keep up with it, the number is divided evenly, such as 120 to 60, so that nothing stutters. Games are not divided: every frame is shown as soon as it is ready, and Unity games that usually stop at 60 go up to 90 or 120, too. If a game runs too fast, choose 60."), 13, 0xff5b6b8a, "sans-serif");
        t.setPadding(dp(20), 0, dp(20), dp(8));
        l.addView(t);
        section(l, tr("Game mode"));
        String[] game = { tr("Automatic"), tr("On"), tr("Off") }, why = { tr("Turns on by itself when a game is opened."), tr("For all apps, not only games."), tr("Games use as little RAM as other apps.") };
        for (int i = 0; i < Setelan.GAME.length; i++) { String n = Setelan.GAME[i]; row(l, game[i], why[i], true, () -> Setelan.game().equals(n), () -> Setelan.game(n)); }
        t = text(tr("In game mode RAM has no limit, and there are 60 frames per second unless something else is chosen above. All of this ends when the game is closed."), 13, 0xff5b6b8a, "sans-serif");
        t.setPadding(dp(20), 0, dp(20), dp(8));
        l.addView(t);
        section(l, tr("Processor"));
        row(l, tr("Several cores at once"), tr("Apps that have a lot to compute use up to four cores and are done sooner. Turn this off if an app has problems with it. Applies from the next app you open."), false, Setelan::many, () -> Setelan.many(!Setelan.many()));
        section(l, tr("Game graphics (OpenGL)"));
        String[] gl = { tr("Automatic"), tr("Graphics card"), tr("Processor") }, for_ = { tr("The graphics card for games, the processor for other apps."), tr("For all apps. The driver alone can use hundreds of MB of RAM."), tr("Uses the least RAM. Choose this if a game looks wrong.") };
        for (int i = 0; i < Setelan.GL.length; i++) { String n = Setelan.GL[i]; row(l, gl[i], for_[i], true, () -> Setelan.gl().equals(n), () -> Setelan.gl(n)); }
        row(l, tr("Straight to the window"), tr("What the graphics card draws is shown without being copied first, which is faster. Turn this off if a game stays blank or flickers."), false, Setelan::straight, () -> Setelan.straight(!Setelan.straight()));
        t = text(tr("Applies from the next app you open."), 13, 0xff5b6b8a, "sans-serif");
        t.setPadding(dp(20), 0, dp(20), dp(8));
        l.addView(t);
        section(l, tr("Web pages"));
        String[] web = { tr("Automatic"), tr("Hidden ones, too"), tr("Off") }, when = { tr("Chrome or Chromium of this computer runs without a window, and only while a web page can be seen in an app."), tr("Also for apps that load pages in the background. Uses more RAM."), tr("Apps only get a button that opens the page in the computer's browser.") };
        for (int i = 0; i < Setelan.WEB.length; i++) { String n = Setelan.WEB[i]; row(l, web[i], when[i], true, () -> Setelan.web().equals(n), () -> Setelan.web(n)); }
        t = text(tr("The number in the status bar does not include the RAM of this browser. It is shown separately, such as 38 MB + web 140 MB."), 13, 0xff5b6b8a, "sans-serif");
        t.setPadding(dp(20), 0, dp(20), dp(8));
        l.addView(t);
        section(l, tr("Device"));
        row(l, tr("Language and time"), tr("Language, region, time zone and clock. Until you choose something, they are the same as on this computer."), false, null, () -> startActivity(new android.content.Intent().setClassName("android", "tinydroid.Tempat")));
        section(l, tr("Status bar"));
        row(l, tr("Show FPS"), tr("How many frames were really shown in the last second."), false, Setelan::meter, () -> Setelan.meter(!Setelan.meter()));
        // a device in a browser has no disk
        long[] w = Setelan.written();
        if (w[0] + w[1] > 0) {
            section(l, "SSD");
            row(l, tr("Cache in RAM"), tr("Temporary videos and pictures of apps are not written to the SSD. Applies from the next app you open."), false, () -> !Setelan.safe(), () -> Setelan.safe(!Setelan.safe()));
            TextView n = text(tr("Since Tinydroid was opened: {0} written to the SSD, {1} kept in RAM.", size(w[0]), size(w[1])), 13, 0xff5b6b8a, "sans-serif");
            n.setPadding(dp(20), 0, dp(20), dp(8));
            l.addView(n);
        }
        setContentView(root);
    }
    private static String size(long n) { return String.format(Locale.getDefault(), n < 10 << 20 ? "%.1f MB" : "%.0f MB", n / 1048576f); }
    private void section(LinearLayout l, String s) { TextView t = text(s, 14, Browse.BLUE, "sans-serif-medium"); t.setPadding(dp(20), dp(16), dp(20), dp(4)); l.addView(t); }
    private interface Is { boolean on(); }
    /** A line to tap: a circle for one of several, a square for on and off. */
    private void row(LinearLayout l, String name, String about, boolean one, Is is, Runnable set) {
        LinearLayout r = new LinearLayout(this);
        r.setGravity(Gravity.CENTER_VERTICAL); r.setPadding(dp(20), dp(10), dp(20), dp(10));
        r.setBackground(new RippleDrawable(ColorStateList.valueOf(0x1f1f57c3), null, new ColorDrawable(-1)));
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL);
        c.addView(text(name, 16, Browse.INK, "sans-serif"));
        c.addView(text(about, 13, 0xff5b6b8a, "sans-serif"));
        r.addView(c, new LinearLayout.LayoutParams(0, -2, 1));
        View m = new View(this) {
            final Paint p = new Paint(1);
            @Override protected void onDraw(Canvas g) {
                float x = getWidth() / 2f, y = getHeight() / 2f, k = dp(9), w = dp(2);
                boolean on = is.on();
                p.setColor(on ? Browse.BLUE : 0xff8a99b5);
                p.setStyle(on && !one ? Paint.Style.FILL : Paint.Style.STROKE); p.setStrokeWidth(w);
                if (one) g.drawCircle(x, y, k, p); else g.drawRoundRect(x - k, y - k, x + k, y + k, dp(3), dp(3), p);
                p.setStyle(Paint.Style.FILL);
                if (on && one) g.drawCircle(x, y, k * .55f, p);
                if (on && !one) { p.setColor(-1); p.setStyle(Paint.Style.STROKE); g.drawLines(new float[] { x - k * .5f, y, x - k * .1f, y + k * .4f, x - k * .1f, y + k * .4f, x + k * .55f, y - k * .4f }, p); }
            }
        };
        // a line that leads somewhere has nothing to mark
        if (is != null) { marks.add(m::invalidate); r.addView(m, new LinearLayout.LayoutParams(dp(40), dp(40))); }
        r.setContentDescription(name);
        r.setOnClickListener(v -> { set.run(); for (Runnable q : marks) q.run(); });
        l.addView(r);
    }

    /** Something that moves all the time at the same speed: whoever looks at it sees the difference. */
    private class Track extends View implements Choreographer.FrameCallback {
        final Paint p = new Paint(1);
        long at;
        Track() { super(Atur.this); }
        @Override protected void onAttachedToWindow() { super.onAttachedToWindow(); Choreographer.getInstance().postFrameCallback(this); }
        @Override protected void onDetachedFromWindow() { super.onDetachedFromWindow(); Choreographer.getInstance().removeFrameCallback(this); }
        @Override protected void onWindowVisibilityChanged(int v) { super.onWindowVisibilityChanged(v); Choreographer.getInstance().removeFrameCallback(this); if (v == VISIBLE) Choreographer.getInstance().postFrameCallback(this); }
        @Override public void doFrame(long t) { at = t; invalidate(); if (getWindowVisibility() == VISIBLE) Choreographer.getInstance().postFrameCallback(this); }
        @Override protected void onDraw(Canvas c) {
            float l = dp(20), w = getWidth() - 2 * l, y = getHeight() / 2f, r = dp(11), way = w - 2 * r;
            p.setColor(0xffe4edfc); c.drawRoundRect(l, y - r, l + w, y + r, r, r, p);
            // there and back in four seconds
            float k = at / 1000000 % 4000 / 2000f, x = l + r + way * (k < 1 ? k : 2 - k);
            p.setColor(Browse.BLUE); c.drawCircle(x, y, r, p);
        }
    }
}
