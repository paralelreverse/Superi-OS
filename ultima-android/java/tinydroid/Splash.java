package tinydroid;

import android.app.Application;
import android.content.pm.ActivityInfo;
import android.content.res.TypedArray;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.os.*;
import android.view.*;

/**
 * What a phone shows until an activity has drawn itself: the background of the theme that its manifest names. Most activities are quicker than that and never see one;
 * Flutter and others keep their window empty until their own engine has made a picture, and have put their logo there.
 */
final class Splash {
    private static final int PATIENCE = 120;
    private static final int[] LOOK = { android.R.attr.windowBackground, android.R.attr.windowSplashscreenContent, android.R.attr.windowIsTranslucent, android.R.attr.windowDisablePreview, android.R.attr.windowIsFloating, android.R.attr.windowShowWallpaper };
    private final Wm.Win w;
    private SurfaceControl sc;
    private boolean over;
    private Splash(Wm.Win w) { this.w = w; }
    /** A window of an activity is there for the first time, and empty. */
    static void begin(Wm.Win w) {
        Splash s = w.splash = new Splash(w);
        new Handler(Looper.getMainLooper()).postDelayed(s::show, PATIENCE);
    }
    void end() {
        over = true; w.splash = null;
        if (sc == null) return;
        try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { t.hide(sc); t.remove(sc); t.apply(); }
        sc = null;
    }
    private void show() {
        if (over || !w.shown() || w.frame.isEmpty()) return;
        ActivityInfo a = Atm.get().info(w.a.token);
        Application app = Boot.thread.getApplication();
        if (a == null || app == null) return;
        Drawable d;
        try {
            TypedArray t = new ContextThemeWrapper(app, a.getThemeResource()).obtainStyledAttributes(LOOK);
            d = t.getBoolean(2, false) || t.getBoolean(3, false) || t.getBoolean(4, false) || t.getBoolean(5, false) ? null : t.getDrawable(0);
            Drawable more = d == null ? null : t.getDrawable(1);
            if (more != null) d = new android.graphics.drawable.LayerDrawable(new Drawable[] { d, more });
            t.recycle();
        } catch (RuntimeException e) { return; }
        if (d == null) return;
        int x = w.frame.width(), y = w.frame.height();
        sc = new SurfaceControl.Builder(Wm.get().ss).setName("splash").setBufferSize(x, y).build();
        Surface f = new Surface();
        f.copyFrom(sc);
        try {
            Canvas c = f.lockCanvas(null);
            try { c.drawColor(0xff000000); d.setBounds(0, 0, x, y); d.draw(c); } finally { f.unlockCanvasAndPost(c); }
            // above the empty window, below whatever belongs to it
            try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { t.setLayer(sc, w.z() + 1).setPosition(sc, w.frame.left, w.frame.top).show(sc); t.apply(); }
        } catch (RuntimeException e) { end(); } finally { f.release(); }
    }
}
