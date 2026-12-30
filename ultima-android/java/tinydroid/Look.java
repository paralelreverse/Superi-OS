package tinydroid;

import android.graphics.Rect;
import android.util.Log;
import android.view.*;
import android.widget.TextView;

/** Prints what is on the screen, for the script command "views". Whoever asks has been asked himself first: core/src/robot.rs */
final class Look {
    static void views(String only) {
        WindowManagerGlobal g = WindowManagerGlobal.getInstance();
        for (String n : g.getViewRootNames()) { Log.w("views", "== " + n); tree(g.getRootView(n), 0, only); }
    }
    static void app(String pkg) { if (!pkg.equals(Pm.get().app.packageName)) Adb.open(pkg); }
    /** Where somebody could tap in the window in front, and with an "e" where he could write: for the script command "jelajah". Another app is in front? Then this one opens again. */
    static void spots(String pkg) {
        if (!pkg.isEmpty() && !pkg.equals(Pm.get().app.packageName)) { Adb.open(pkg); return; }
        WindowManagerGlobal g = WindowManagerGlobal.getInstance();
        StringBuilder s = new StringBuilder("spots ").append(Pm.get().app.packageName);
        String[] n = g.getViewRootNames();
        for (int i = n.length - 1; i >= 0; i--) {
            View v = g.getRootView(n[i]);
            if (v == null || !(v.getLayoutParams() instanceof WindowManager.LayoutParams) || (((WindowManager.LayoutParams) v.getLayoutParams()).flags & (WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE | WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE)) != 0) continue;
            int[] at = new int[2];
            v.getLocationOnScreen(at);
            spot(v, at, new Rect(), s);
            break;
        }
        Sys.host(s.toString());
    }
    private static void spot(View v, int[] at, Rect r, StringBuilder s) {
        if (v.getVisibility() != View.VISIBLE || v.getAlpha() == 0 || s.length() > 3000) return;
        if (v.isEnabled() && (v.isClickable() || v.isLongClickable() || v.onCheckIsTextEditor()) && v.getGlobalVisibleRect(r)) s.append(' ').append(at[0] + r.centerX()).append(',').append(at[1] + r.centerY()).append(v.onCheckIsTextEditor() ? "e" : "");
        // a view that draws its buttons and fields itself (all of Compose is one) names them to those who cannot see it
        android.view.accessibility.AccessibilityNodeProvider p = v.getAccessibilityNodeProvider();
        if (p != null) node(p, android.view.accessibility.AccessibilityNodeProvider.HOST_VIEW_ID, 0, r, s);
        if (v instanceof ViewGroup) for (int i = 0; i < ((ViewGroup) v).getChildCount(); i++) spot(((ViewGroup) v).getChildAt(i), at, r, s);
    }
    private static void node(android.view.accessibility.AccessibilityNodeProvider p, int id, int deep, Rect r, StringBuilder s) {
        android.view.accessibility.AccessibilityNodeInfo n = deep > 60 || s.length() > 3000 ? null : p.createAccessibilityNodeInfo(id);
        if (n == null) return;
        n.getBoundsInScreen(r);
        if (id != android.view.accessibility.AccessibilityNodeProvider.HOST_VIEW_ID && n.isVisibleToUser() && n.isEnabled() && !r.isEmpty() && (n.isClickable() || n.isLongClickable() || n.isEditable())) s.append(' ').append(r.centerX()).append(',').append(r.centerY()).append(n.isEditable() ? "e" : "");
        for (int i = 0; i < n.getChildCount(); i++) { int k = android.view.accessibility.AccessibilityNodeInfo.getVirtualDescendantId(n.getChildId(i)); if (k != android.view.accessibility.AccessibilityNodeProvider.HOST_VIEW_ID) node(p, k, deep + 1, r, s); }
        n.recycle();
    }
    /** Does the activity in front show nothing but one view that draws for itself? */
    static boolean alone() {
        Atm.Act a = Atm.get().resumed;
        WindowManagerGlobal g = WindowManagerGlobal.getInstance();
        int[] n = new int[2];
        for (String s : g.getViewRootNames()) { View v = g.getRootView(s); if (a != null && v != null && v.getLayoutParams() instanceof WindowManager.LayoutParams && ((WindowManager.LayoutParams) v.getLayoutParams()).token == a.token) count(v, n); }
        return n[0] == 1 && n[1] == 0;
    }
    /** Views that draw for themselves, and others that one can see */
    private static void count(View v, int[] n) {
        if (v.getVisibility() != View.VISIBLE || v.getAlpha() == 0 || v.getWidth() == 0 || v.getHeight() == 0) return;
        if (v instanceof SurfaceView) { n[0]++; return; }
        if (v instanceof ViewGroup) for (int i = 0; i < ((ViewGroup) v).getChildCount(); i++) count(((ViewGroup) v).getChildAt(i), n);
        // what lies behind the bars of the system is a plain one
        else if (v.getClass() != View.class) n[1]++;
    }
    private static void tree(View v, int d, String only) {
        if (v == null) return;
        Rect r = new Rect();
        int[] at = new int[2];
        v.getLocationOnScreen(at);
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < d; i++) s.append(' ');
        s.append(v.getClass().getName()).append(' ').append(at[0]).append(',').append(at[1]).append(' ').append(v.getWidth()).append('x').append(v.getHeight());
        if (v.getVisibility() != View.VISIBLE) s.append(v.getVisibility() == View.GONE ? " gone" : " invisible");
        if (v.getAlpha() != 1) s.append(" alpha ").append(v.getAlpha());
        if (v.getTranslationX() != 0 || v.getTranslationY() != 0) s.append(" moved ").append(v.getTranslationX()).append(',').append(v.getTranslationY());
        if (v.isClickable()) s.append(" click");
        if (v.isFocused()) s.append(" focus");
        if (v.isLayoutRequested()) s.append(" wants-layout");
        if (v.getId() > 0) try { s.append(" #").append(v.getResources().getResourceEntryName(v.getId())); } catch (Exception e) { }
        if (v.getContentDescription() != null) s.append(" (").append(v.getContentDescription()).append(')');
        if (v instanceof TextView) { TextView t = (TextView) v; s.append(" \"").append(t.getText()).append("\" size ").append(t.getTextSize()); if (t.getLetterSpacing() != 0) s.append(" spacing ").append(t.getLetterSpacing()); if (t.getFontVariationSettings() != null) s.append(' ').append(t.getFontVariationSettings()); if (t.getTypeface() != null) s.append(" weight ").append(t.getTypeface().getWeight()); }
        android.graphics.drawable.Drawable b = v.getBackground();
        if (b != null) s.append(" bg ").append(b.getClass().getSimpleName());
        if (b instanceof android.graphics.drawable.ColorDrawable) s.append(' ').append(Integer.toHexString(((android.graphics.drawable.ColorDrawable) b).getColor()));
        if (v.getAccessibilityNodeProvider() != null) s.append(" virtual");
        if (only.isEmpty() || s.indexOf(only) >= 0) Log.w("views", s.toString());
        if (v instanceof ViewGroup) for (int i = 0; i < ((ViewGroup) v).getChildCount(); i++) tree(((ViewGroup) v).getChildAt(i), d + 1, only);
    }
}
