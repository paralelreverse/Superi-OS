// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.AppOpsManager;
import android.content.*;
import android.database.Cursor;
import android.net.Uri;
import android.os.*;
import java.io.File;
import java.io.IOException;
import java.util.*;
import java.util.regex.*;

/** The settings provider is a map. What somebody has changed is in a file, so that the next app finds it changed. */
public abstract class Settings extends Binder implements IContentProvider {
    private static Settings me;
    static synchronized Settings get() { if (me == null) { Settings s = Sys.implement(Settings.class); s.init(); me = s; } return me; }
    private static final File FILE = new File("/data/system/settings");
    /** "system/font_scale" and the like to the value */
    final TreeMap<String, String> v = new TreeMap<>();
    private final TreeMap<String, String> plain = new TreeMap<>();

    void init() {
        String[] d = { "global/airplane_mode_on", "0", "global/auto_time", "1", "global/auto_time_zone", "1", "global/device_provisioned", "1", "secure/user_setup_complete", "1", "global/adb_enabled", "0", "global/development_settings_enabled", "0",
            "global/window_animation_scale", "1", "global/transition_animation_scale", "1", "global/animator_duration_scale", "1", "system/screen_brightness", "128", "system/screen_brightness_mode", "0", "system/screen_off_timeout", "600000", "system/font_scale", "1.0",
            "system/haptic_feedback_enabled", "0", "system/sound_effects_enabled", "0", "system/accelerometer_rotation", "0", "secure/default_input_method", "tinydroid/.Ime", "secure/enabled_input_methods", "tinydroid/.Ime", "system/show_password", "1", "system/vibrate_when_ringing", "0", "system/ringtone", Bells.uri(0), "system/notification_sound", Bells.uri(1), "system/alarm_alert", Bells.uri(2), "secure/install_non_market_apps", "1",
            "global/http_proxy", "", "global/wifi_on", "1", "global/mobile_data", "0", "global/data_roaming", "0", "global/device_name", "Tinydroid", "secure/bluetooth_name", "Tinydroid",
            // each app has another one, and it stays: some games know their players by it
            "secure/android_id", Sys.id("android_id " + Pm.get().app.packageName).substring(0, 16) };
        for (int i = 0; i < d.length; i += 2) plain.put(d[i], d[i + 1]);
        plain.put("system/system_locales", SystemProperties.get("tinydroid.locales"));
        String h = SystemProperties.get("tinydroid.hours");
        if (!h.isEmpty()) plain.put("system/time_12_24", h);
        v.putAll(plain);
        if (FILE.exists()) try {
            for (String l : Apps.read(FILE).split("\n")) { int i = l.indexOf('='); if (i > 0) v.put(l.substring(0, i), l.substring(i + 1).replace("\\n", "\n").replace("\\\\", "\\")); else if (l.startsWith("-")) v.remove(l.substring(1)); }
        } catch (IOException e) { android.util.Log.w("tinydroid", "settings", e); }
    }
    private void save() {
        StringBuilder s = new StringBuilder();
        for (Map.Entry<String, String> e : v.entrySet()) if (!e.getValue().equals(plain.get(e.getKey()))) s.append(e.getKey()).append('=').append(e.getValue().replace("\\", "\\\\").replace("\n", "\\n")).append('\n');
        for (String k : plain.keySet()) if (!v.containsKey(k)) s.append('-').append(k).append('\n');
        if (s.length() == 0) FILE.delete(); else Apps.write(FILE, s.toString().getBytes());
    }
    synchronized String get(String table, String k) { return v.get(table + "/" + k); }
    void put(String table, String k, String x) {
        String at = table + "/" + k;
        synchronized (this) {
            String old = x == null ? v.remove(at) : v.put(at, x);
            if (Objects.equals(old, x)) return;
            save();
        }
        if (at.equals("system/user_rotation")) try { Wm.user(x == null ? "0" : x); } catch (NumberFormatException e) { }
        if (at.equals("system/time_12_24")) Boot.counts();
        // the names Android has for the rate of the screen
        if (at.equals("system/peak_refresh_rate") || at.equals("system/min_refresh_rate")) try { Setelan.fps(x == null ? 0 : Math.round(Float.parseFloat(x))); } catch (NumberFormatException e) { }
        try { ((IContentService) Services.get("content")).notifyChange(new Uri[] { Uri.parse("content://settings/" + at) }, null, false, 0, 0, Build.VERSION.SDK_INT, "android"); } catch (RemoteException e) { }
    }
    /** An app may change what concerns the user if it was told so, and nothing of the system. */
    private static void may(String table, String pkg, String k) {
        if (Binder.getCallingUid() < 10000 || Probe.may("android.permission.WRITE_SECURE_SETTINGS") || Pm.grants(pkg).contains("android.permission.WRITE_SECURE_SETTINGS")) return;
        if (!table.equals("system")) throw new SecurityException("Permission denial: writing to settings requires:android.permission.WRITE_SECURE_SETTINGS");
        int m = Ops.get().mode(AppOpsManager.OP_WRITE_SETTINGS, pkg);
        if (m != AppOpsManager.MODE_ALLOWED && (m != AppOpsManager.MODE_DEFAULT || Pm.get().perm("android.permission.WRITE_SETTINGS", pkg) != 0)) throw new SecurityException(pkg + " was not granted  this permission: android.permission.WRITE_SETTINGS.");
        if (!android.provider.Settings.System.PUBLIC_SETTINGS.contains(k) && Pm.get().app.applicationInfo.targetSdkVersion > 22)
            throw new IllegalArgumentException(android.provider.Settings.System.PRIVATE_SETTINGS.contains(k) ? "You cannot change private secure settings." : "You cannot keep your settings in the secure settings.");
    }
    public IBinder asBinder() { return this; }
    public Bundle call(String pkg, String feat, String auth, String method, String key, Bundle extras) {
        Bundle b = new Bundle();
        int i = method.indexOf('_');
        String table = i < 0 ? "" : method.substring(i + 1);
        if (method.startsWith("GET_")) b.putString("value", get(table, key));
        else if (method.startsWith("PUT_")) { may(table, pkg, key); put(table, key, extras == null ? null : extras.getString("value")); }
        else if (method.startsWith("DELETE_")) { may(table, pkg, key); b.putInt("result_rows_deleted", get(table, key) == null ? 0 : 1); put(table, key, null); }
        else if (method.equals("LIST_config")) b.putSerializable("value", new HashMap<String, String>());
        else if (method.startsWith("LIST_")) b.putStringArrayList("result_settings_list", list(table));
        return b;
    }
    synchronized ArrayList<String> list(String table) { ArrayList<String> l = new ArrayList<>(); for (Map.Entry<String, String> e : v.entrySet()) if (e.getKey().startsWith(table + "/")) l.add(e.getKey().substring(table.length() + 1) + "=" + e.getValue()); return l; }

    // the same as a table of names and values
    private static final Pattern NAME = Pattern.compile("[\\s(]*name\\s*=\\s*(?:\\?|'([^']*)'|\"([^\"]*)\")[\\s)]*");
    private static String table(Uri u) { List<String> p = u.getPathSegments(); if (p.isEmpty() || p.size() > 2) throw new IllegalArgumentException("Invalid URI:" + u); return p.get(0); }
    /** Which one is meant; null: all of them */
    private static String name(Uri u, Bundle q) {
        List<String> p = u.getPathSegments();
        String w = q == null ? null : q.getString(ContentResolver.QUERY_ARG_SQL_SELECTION);
        String[] a = q == null ? null : q.getStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS);
        if (p.size() == 2) return p.get(1);
        if (w == null || w.isEmpty()) return null;
        Matcher m = NAME.matcher(w);
        if (!m.matches()) throw new IllegalArgumentException("Unsupported where clause: " + w);
        return m.group(1) != null ? m.group(1) : m.group(2) != null ? m.group(2) : a != null && a.length == 1 ? a[0] : null;
    }
    public String getType(Uri u) { return u.getPathSegments().size() < 2 ? "vnd.android.cursor.dir/" + table(u) : "vnd.android.cursor.item/" + table(u); }
    public Cursor query(String pkg, String feat, Uri u, String[] proj, Bundle q, ICancellationSignal c) {
        String t = table(u), n = name(u, q);
        android.database.MatrixCursor m = new android.database.MatrixCursor(proj == null ? new String[] { "_id", "name", "value" } : proj);
        int id = 0;
        for (String l : list(t)) { id++; int i = l.indexOf('='); if (n == null || n.equals(l.substring(0, i))) m.newRow().add("_id", id).add("name", l.substring(0, i)).add("value", l.substring(i + 1)); }
        return m;
    }
    public Uri insert(String pkg, String feat, Uri u, ContentValues x, Bundle q) {
        String t = table(u), k = x.getAsString("name");
        if (k == null || k.isEmpty()) return null;
        may(t, pkg, k);
        put(t, k, x.getAsString("value"));
        return Uri.parse("content://settings/" + t + "/" + k);
    }
    public int bulkInsert(String pkg, String feat, Uri u, ContentValues[] l) { int n = 0; for (ContentValues x : l) if (insert(pkg, feat, u, x, null) != null) n++; return n; }
    public int update(String pkg, String feat, Uri u, ContentValues x, Bundle q) {
        String t = table(u), k = name(u, q);
        if (k == null || get(t, k) == null) return 0;
        may(t, pkg, k);
        put(t, k, x.getAsString("value"));
        return 1;
    }
    public int delete(String pkg, String feat, Uri u, Bundle q) {
        String t = table(u), k = name(u, q);
        if (k == null || get(t, k) == null) return 0;
        may(t, pkg, k);
        put(t, k, null);
        return 1;
    }
}
