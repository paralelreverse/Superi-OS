// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.*;
import android.content.*;
import android.content.pm.*;
import android.os.*;
import android.util.Log;
import java.io.File;
import java.util.*;

/** What am, pm, dumpsys, settings and monkey do for a shell that is on the other side of adb. Runs on the main thread. */
final class Adb {
    final StringBuilder o = new StringBuilder(), e = new StringBuilder();
    private int id;
    private boolean later;

    /** Called by the runtime: the number of the question and its words. */
    static void run(String s) {
        String[] p = s.split("\u0001", -1);
        Adb x = new Adb();
        x.id = Integer.parseInt(p[0]);
        int r;
        try { r = x.go(Arrays.copyOfRange(p, 1, p.length)); }
        catch (IllegalArgumentException | java.net.URISyntaxException t) { x.e.append("\nError: ").append(t.getMessage()).append('\n'); r = 255; }
        catch (Throwable t) { x.e.append("\nException occurred while executing '").append(p.length > 2 ? p[2] : p[1]).append("':\n").append(Log.getStackTraceString(t)); r = 255; }
        if (!x.later) x.done(r);
    }
    private void done(int r) { Sys.adb(id, r, o.toString(), e.toString()); }
    private int fail(String s) { e.append(s).append('\n'); return 1; }

    private int go(String[] a) throws Exception {
        switch (a[0]) {
            case "am": return am(a);
            case "pm": return pm(a);
            case "settings": return settings(a);
            case "monkey": return monkey(a);
            case "dumpsys": return dump(a);
            case "svc": return a.length > 1 && (a[1].equals("wifi") || a[1].equals("data") || a[1].equals("power")) ? fail("svc: " + a[1] + " is up to the computer that Tinydroid runs on") : fail("Available commands:\n    power\n    data\n    wifi");
            case "ime": o.append("tinydroid/.Ime\n"); return 0;
            case "appops": return ops(a);
            case "content": Sys.caller(android.os.Process.SHELL_UID); try { return content(a); } finally { Sys.caller(0); }
            case "uiautomator": return look(a);
            default: return fail(a[0] + ": not in Tinydroid");
        }
    }
    static String shown(Intent i) { return i.toString(); }

    // ---- app operations ----
    private static int op(String s) {
        try { return Integer.parseInt(s); } catch (NumberFormatException e) { }
        try { return AppOpsManager.strOpToOp(s); } catch (IllegalArgumentException e) { }
        int o = AppOpsManager.permissionToOpCode(s);
        for (int i = 0; o < 0 && i < AppOpsManager._NUM_OP; i++) if (AppOpsManager.opToName(i).equals(s)) o = i;
        if (o < 0) throw new IllegalArgumentException("Unknown operation string: " + s);
        return o;
    }
    private static boolean there(String p) { if (Ops.uid(p) >= 0) return true; for (Apps.App x : known()) if (x.pkg.equals(p)) return true; return false; }
    private static final String[] MODES = { "allow", "ignore", "deny", "default", "foreground" };
    private static String mode(int m) { return m >= 0 && m < MODES.length ? MODES[m] : "mode=" + m; }
    private int ops(String[] all) {
        ArrayList<String> a = new ArrayList<>();
        for (int i = 1; i < all.length; i++) if (all[i].equals("--user")) i++; else if (!all[i].equals("--uid")) a.add(all[i]);
        Ops s = Ops.get();
        String what = a.isEmpty() ? "" : a.get(0), p = a.size() > 1 ? a.get(1) : "";
        switch (what) {
            case "set": {
                if (a.size() < 4) return fail("Error: Mode not specified.");
                int o = op(a.get(2)), m = Arrays.asList(MODES).indexOf(a.get(3));
                if (m < 0) try { m = Integer.parseInt(a.get(3)); } catch (NumberFormatException e) { return fail("Error: Mode " + a.get(3) + " is not valid."); }
                if (!there(p)) return fail("Error: No UID for " + p + " in user 0");
                s.mode(o, p, m);
                return 0;
            }
            case "get": {
                if (!there(p)) return fail("Error: No UID for " + p + " in user 0");
                TreeMap<Integer, Integer> l = s.said(p);
                if (a.size() > 2) {
                    int o = op(a.get(2));
                    Integer m = l.get(AppOpsManager.opToSwitch(o));
                    out(m == null ? "No operations.\nDefault mode: " + mode(s.mode(o, p)) + "\n" : AppOpsManager.opToName(o) + ": " + mode(m) + "\n");
                } else if (l.isEmpty()) o.append("No operations.\n");
                else for (Map.Entry<Integer, Integer> e : l.entrySet()) out(AppOpsManager.opToName(e.getKey()) + ": " + mode(e.getValue()) + "\n");
                return 0;
            }
            case "query-op": {
                int o = op(p), m = a.size() > 2 ? Math.max(0, Arrays.asList(MODES).indexOf(a.get(2))) : 0;
                boolean any = false;
                for (Apps.App x : known()) if (s.mode(o, x.pkg) == m) { any = true; out(x.pkg + "\n"); }
                if (!any) out("No operations.\n");
                return 0;
            }
            case "reset": s.reset(p.isEmpty() ? null : p); out("Reset all modes for: user 0, " + (p.isEmpty() ? "all packages" : "package " + p) + "\n"); return 0;
            case "write-settings": out("Current settings written.\n"); return 0;
            case "read-settings": out("Last settings read.\n"); return 0;
            default: return fail("AppOps service (appops) commands:\n  set [--user <USER_ID>] <PACKAGE> <OP> allow|ignore|deny|default|foreground\n  get [--user <USER_ID>] <PACKAGE> [<OP>]\n  query-op [--user <USER_ID>] <OP> [<MODE>]\n  reset [--user <USER_ID>] [<PACKAGE>]");
        }
    }
    private void out(String s) { o.append(s); }

    // ---- content providers ----
    private int content(String[] a) throws Exception {
        String what = a.length > 1 ? a[1] : "";
        android.net.Uri uri = null;
        String[] cols = null;
        String where = null, sort = null, method = null, arg = null;
        android.content.ContentValues v = new android.content.ContentValues();
        Bundle more = new Bundle();
        for (int i = 2; i < a.length; i++) {
            String n = i + 1 < a.length ? a[i + 1] : null;
            if (n == null) throw new IllegalArgumentException("Argument expected after " + a[i]);
            switch (a[i++]) {
                case "--user": break;
                case "--uri": uri = android.net.Uri.parse(n); break;
                case "--projection": cols = n.split("[:]+"); break;
                case "--where": where = n; break;
                case "--sort": sort = n; break;
                case "--method": method = n; break;
                case "--arg": arg = n; break;
                case "--bind": case "--extra": {
                    int x = n.indexOf(':'), y = n.indexOf(':', x + 1);
                    if (x < 0 || y < 0) throw new IllegalArgumentException("Binding not well formed: " + n);
                    String k = n.substring(0, x), s = n.substring(y + 1);
                    switch (n.substring(x + 1, y)) {
                        case "b": v.put(k, Boolean.parseBoolean(s)); more.putBoolean(k, Boolean.parseBoolean(s)); break;
                        case "s": v.put(k, s); more.putString(k, s); break;
                        case "i": case "l": v.put(k, Long.parseLong(s)); if (n.charAt(x + 1) == 'i') more.putInt(k, Integer.parseInt(s)); else more.putLong(k, Long.parseLong(s)); break;
                        case "f": case "d": v.put(k, Double.parseDouble(s)); if (n.charAt(x + 1) == 'f') more.putFloat(k, Float.parseFloat(s)); else more.putDouble(k, Double.parseDouble(s)); break;
                        case "n": v.putNull(k); more.putString(k, null); break;
                        default: throw new IllegalArgumentException("Unsupported type: " + n.substring(x + 1, y));
                    }
                    break;
                }
                default: throw new IllegalArgumentException("Unsupported argument: " + a[i - 1]);
            }
        }
        if (what.isEmpty() || uri == null) return fail("usage: adb shell content [insert|update|delete|query|call|gettype] --uri <URI> [--projection <A:B>] [--where <WHERE>] [--sort <ORDER>] [--bind <NAME>:<b|s|i|l|f|d|n>:<VALUE>]... [--method <METHOD> [--arg <ARG>] [--extra <NAME>:<TYPE>:<VALUE>]...]");
        Context app = ActivityThread.currentApplication();
        if (app == null) app = ActivityThread.currentActivityThread().getSystemContext();
        ContentResolver r = app.getContentResolver();
        switch (what) {
            case "query": try (android.database.Cursor c = r.query(uri, cols, where, null, sort)) {
                if (c == null || !c.moveToFirst()) { out("No result found.\n"); return 0; }
                do {
                    out("Row: " + c.getPosition() + " ");
                    for (int i = 0; i < c.getColumnCount(); i++) out((i > 0 ? ", " : "") + c.getColumnName(i) + "=" + (c.getType(i) == android.database.Cursor.FIELD_TYPE_BLOB ? "BLOB" : c.isNull(i) ? "NULL" : c.getString(i)));
                    out("\n");
                } while (c.moveToNext());
                return 0;
            }
            case "insert": r.insert(uri, v); return 0;
            case "update": r.update(uri, v, where, null); return 0;
            case "delete": r.delete(uri, where, null); return 0;
            case "call": { Bundle b = r.call(uri, method, arg, more); if (b != null) b.size(); out("Result: " + b + "\n"); return 0; }
            case "gettype": out("Result: " + r.getType(uri) + "\n"); return 0;
            default: return fail("Unsupported operation: " + what);
        }
    }

    // ---- what is on the screen ----
    private int look(String[] a) {
        if (a.length < 2 || !a[1].equals("dump")) return fail("uiautomator: only `uiautomator dump [--compressed] [file]` is there; tests run with `am instrument`");
        String no = Sys.robot();
        if (no != null) return fail("uiautomator: " + no);
        boolean few = a.length > 2 && a[2].equals("--compressed");
        String to = a.length > (few ? 3 : 2) ? a[few ? 3 : 2] : "/sdcard/window_dump.xml";
        later = true;
        new Thread(() -> {
            try { String x = Access.dump(few); File f = new File(to); if (to.equals("/dev/tty") || to.equals("/proc/self/fd/1")) out(x + "\n"); else Apps.write(f, x.getBytes()); out("UI hierchary dumped to: " + to + "\n"); done(0); }
            catch (Exception t) { fail("ERROR: " + t.getMessage()); done(1); }
        }, "uiautomator").start();
        return 0;
    }

    // ---- activities ----
    /** Hands the words after the command to the parser that the framework has for them. */
    static final class Args extends ShellCommand {
        Args(String[] a, int first) { init(new Binder(), null, null, null, a, first); }
        public int onCommand(String c) { return 0; }
        public void onHelp() { }
    }
    private boolean wait, stop;
    private void debug() { e.append("Warning: Tinydroid has no debugger (JDWP), so nothing waits for one.\n"); }
    private Intent intent(String[] a, int from) throws java.net.URISyntaxException {
        return Intent.parseCommandArgs(new Args(a, from), (x, c) -> {
            switch (x) {
                case "-W": wait = true; return true;
                case "-S": stop = true; return true;
                case "-D": debug(); return true;
                case "-N": case "--splashscreen-show-icon": case "--streaming": case "--track-allocation": case "--task-overlay": case "--lock-task": case "--allow-background-activity-starts": return true;
                case "-P": case "-R": case "--start-profiler": case "--sampling": case "--attach-agent": case "--attach-agent-bind": case "--user": case "--receiver-permission": case "--display": case "--windowingMode": case "--activityType": case "--task": c.getNextArgRequired(); return true;
            }
            return false;
        });
    }
    private int am(String[] a) throws Exception {
        String c = a.length > 1 ? a[1] : "";
        String cur = Pm.get().app.packageName;
        switch (c) {
            case "start": case "start-activity": return start(intent(a, 2));
            case "startservice": case "start-service": case "startforegroundservice": case "start-foreground-service": case "stopservice": case "stop-service": {
                Intent i = intent(a, 2);
                boolean off = c.startsWith("stop");
                e.append(off ? "Stopping service: " : "Starting service: ").append(i).append('\n');
                if (off) { o.append(Am.get().stopService(null, i, i.getType(), 0) == 1 ? "Service stopped\n" : "Service not stopped: was not running.\n"); return 0; }
                ComponentName n = Am.get().startService(null, i, i.getType(), false, cur, null, 0);
                if (n == null) return fail("Error: Not found; no service started. Only the app in front, " + cur + ", can have services.") - 2;
                return 0;
            }
            case "broadcast": {
                Intent i = intent(a, 2);
                i.addFlags(Intent.FLAG_RECEIVER_FOREGROUND);
                o.append("Broadcasting: ").append(i).append('\n');
                Am.get().broadcastIntentWithFeature(null, null, i, i.getType(), null, 0, null, null, null, 0, null, false, false, 0);
                o.append("Broadcast completed: result=0\n");
                return 0;
            }
            case "waited": shown("COLD", Long.parseLong(a[2])); return 0;
            case "force-stop": case "kill": case "crash": case "stop-app": {
                String p = a[a.length - 1];
                if (a.length < 3) return fail("Error: Argument expected after \"" + c + "\"");
                if (!c.equals("kill")) Apps.rm(Apps.state(p));
                if (p.equals(cur) && !Pm.get().home() && !c.equals("kill")) Sys.host("home");
                return 0;
            }
            case "kill-all": return 0;
            case "get-current-user": o.append("0\n"); return 0;
            case "get-config": o.append("config: ").append(Boot.config()).append("\nabi: arm64-v8a\n"); return 0;
            case "get-uid-state": o.append("2\n"); return 0;
            case "stack": case "task": stacks(); return 0;
            case "get-standby-bucket": o.append("10\n"); return 0;
            case "to-uri": case "to-intent-uri": o.append(intent(a, 2).toUri(c.equals("to-uri") ? 0 : Intent.URI_INTENT_SCHEME)).append('\n'); return 0;
            case "set-debug-app": debug(); return 0;
            case "idle-maintenance": case "clear-debug-app": case "wait-for-broadcast-idle": case "unlock-user": case "switch-user": case "package-importance": return 0;
            case "instrument": return instrument(a);
            case "": return fail("Activity manager (activity) commands:\n  start [-S] [-W] <INTENT>\n  startservice <INTENT>\n  broadcast <INTENT>\n  force-stop <PACKAGE>\n  kill <PACKAGE>\n  get-current-user\n  stack list");
            default: return fail("Unknown command: " + c) + 254;
        }
    }
    /** Tests run in a new process, in which the app that they are about is opened. What they say with `-w` comes from there, see droid::follow. */
    private int instrument(String[] a) throws Exception {
        Intent i = new Intent(Probe.START);
        String n = null, form = "";
        for (int k = 2; k < a.length; k++) switch (a[k]) {
            case "-w": case "--no-window-animation": case "--no_window_animation": case "--no-hidden-api-checks": case "--no-test-api-access": case "--no-isolated-storage": break;
            case "-r": case "-m": form = a[k]; i.putExtra(Probe.FORM, form); break;
            case "-e": if (k + 2 >= a.length) return fail("Error: Argument expected after \"-e\""); i.putExtra(a[k + 1], a[k + 2]); k += 2; break;
            case "-p": case "-f": case "--user": case "--abi": k++; break;
            default: if (a[k].startsWith("-")) return fail("Error: Unknown option: " + a[k]); n = a[k];
        }
        if (n == null) return fail("Error: No instrumentation component supplied");
        ComponentName c = n.contains("/") ? ComponentName.unflattenFromString(n) : null;
        if (c == null && n.contains("/")) return fail("Error: Bad component name: " + n);
        PackageParser.Instrumentation t = null;
        Apps.App in = Apps.find(c == null ? n : c.getPackageName());
        if (in != null) for (PackageParser.Instrumentation x : new PackageParser().parsePackage(new File(in.file), 0).instrumentation) if (c == null ? t == null : x.info.name.equals(c.getClassName())) t = x;
        if (t == null && c == null) return fail("Error: No instrumentation found for: " + n);
        if (c == null) c = new ComponentName(in.pkg, t.info.name);
        Apps.App on = t == null ? null : Apps.find(t.info.targetPackage);
        if (on == null) {
            String x = "INSTRUMENTATION_FAILED: " + c.flattenToString();
            refused(form, t == null ? "Unable to find instrumentation info for: " + c : "Unable to find instrumentation target package: " + t.info.targetPackage, x);
            return fail("android.util.AndroidException: " + x);
        }
        // tests run in the process of the app: whoever signed them could do anything there
        if (!on.pkg.equals(in.pkg) && Apps.other(in.file, on)) {
            String x = "Permission Denial: starting instrumentation " + c + " from pid=" + android.os.Process.myPid() + ", uid=" + android.os.Process.myPid() + " not allowed because package " + in.pkg + " does not have a signature matching the target " + on.pkg;
            refused(form, x, x);
            throw new SecurityException(x);
        }
        Probe.SAID.delete();
        Sys.host("open " + on.file + " " + i.setComponent(c).toUri(Intent.URI_INTENT_SCHEME));
        return 0;
    }
    /** The activity manager has said no (`why`), and what `am` makes of it, in the form that was asked for */
    private void refused(String form, String why, String end) {
        // (the bytes of a protocol buffer: all of them are below 128 here)
        if (form.equals("-m")) { o.append(new String(Probe.aborted(end), java.nio.charset.StandardCharsets.ISO_8859_1)); return; }
        o.append("INSTRUMENTATION_STATUS: Error=").append(why).append("\nINSTRUMENTATION_STATUS: id=ActivityManagerService\nINSTRUMENTATION_STATUS_CODE: -1\n");
        if (form.equals("-r")) o.append("onError: commandError=true message=").append(end).append('\n');
    }
    /** Does an app have this activity? Its manifest knows. */
    private static boolean has(Apps.App p, String cls) {
        if (p.main.equals(cls)) return true;
        try { for (PackageParser.Activity x : new PackageParser().parsePackage(new File(p.file), 0).activities) if (x.info.name.equals(cls)) return true; } catch (Exception t) { }
        return false;
    }
    private int start(Intent i) {
        Pm pm = Pm.get();
        String cur = pm.app.packageName;
        ComponentName n = i.getComponent();
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        o.append("Starting: ").append(i).append('\n');
        String p = n != null ? n.getPackageName() : i.getPackage();
        Apps.App to = p == null ? null : Apps.find(p);
        if (n != null) {
            boolean ok = p.equals(cur) ? pm.getActivityInfo(n, 0, 0) != null : to != null && has(to, n.getClassName());
            if (!ok) return fail("Error type 3\nError: Activity class " + n.toShortString() + " does not exist.");
        } else if (p == null || p.equals(cur)) {
            ResolveInfo r = pm.resolveIntent(i, i.getType(), 0x10000, 0);
            if (r == null && !i.hasCategory(Intent.CATEGORY_HOME) && !Intent.ACTION_VIEW.equals(i.getAction())) return fail("Error: Activity not started, unable to resolve " + i);
        } else if (to == null) return fail("Error: Activity not started, unable to resolve " + i);
        if (stop && p != null) {
            Apps.rm(Apps.state(p));
            // the app in front starts afresh, without a word to the old one
            if (p.equals(cur) && !pm.home()) { Sys.host("open " + Boot.file + " " + i.toUri(Intent.URI_INTENT_SCHEME)); return 0; }
        }
        // somebody has just gone home
        if (to != null && (n != null || !to.main.isEmpty()) && Atm.get().rather("open " + to.file + " " + (n != null ? i : new Intent(i).setClassName(to.pkg, to.main)).toUri(Intent.URI_INTENT_SCHEME))) { return 0; }
        final long t = SystemClock.uptimeMillis();
        int r = Atm.get().start(i, i.getType(), null, -1);
        if (r == 3) e.append("Warning: Activity not started, intent has been delivered to currently running top-most instance.\n");
        if (r < 0) return fail("Error: Activity not started, unable to resolve " + i);
        // (in another process it says "Status:" there: droid.rs)
        if (wait && !Atm.get().going()) shown(r == 3 ? "HOT" : "WARM", System.currentTimeMillis() - (SystemClock.uptimeMillis() - t));
        return 0;
    }
    /** What `am start -W` says once the app is on the screen; `since`: when it was started, in ms since 1970 */
    private void shown(String how, long since) {
        later = true;
        Handler h = new Handler(Looper.getMainLooper());
        long end = SystemClock.uptimeMillis() + 10_000;
        h.postDelayed(new Runnable() { public void run() {
            Atm.Act a = Atm.get().resumed;
            Wm.Win w = Wm.get().focus;
            boolean there = a != null && w != null && w.drawn && w.a.token == a.token;
            if (!there && SystemClock.uptimeMillis() < end) { h.postDelayed(this, 10); return; }
            long d = System.currentTimeMillis() - since;
            o.append(there ? "Status: ok" : "Status: timeout").append("\nLaunchState: ").append(how).append("\nActivity: ").append(a == null ? "null" : new ComponentName(a.info.packageName, a.info.name).flattenToShortString()).append("\nTotalTime: ").append(d).append("\nWaitTime: ").append(d + 1).append("\nComplete\n");
            done(0);
        } }, 10);
    }
    private void stacks() {
        List<ActivityManager.RunningTaskInfo> l = Atm.get().getTasks(1);
        int[] d = Sys.display();
        for (ActivityManager.RunningTaskInfo t : l) o.append("RootTask id=1 bounds=[0,0][").append(d[0]).append(',').append(d[1]).append("] displayId=0 userId=0\n  taskId=1: ").append(t.topActivity.flattenToString()).append(" bounds=[0,0][").append(d[0]).append(',').append(d[1]).append("] userId=0 visible=true topActivity=").append(t.topActivity).append("\n");
    }

    // ---- packages ----
    private static List<Apps.App> known() { for (String f : Apps.fresh()) Apps.add(f); return Apps.list(); }
    private static Apps.App find(String p) { for (Apps.App a : known()) if (a.pkg.equals(p)) return a; return null; }
    private int none(String p) { return fail("Error: Unknown package: " + p); }
    private int pm(String[] a) throws Exception {
        String c = a.length > 1 ? a[1] : "";
        ArrayList<String> r = new ArrayList<>();
        HashSet<String> f = new HashSet<>();
        String into = null;
        for (int i = 2; i < a.length; i++) { if (c.equals("install-file") && a[i].equals("-p") && i + 1 < a.length) into = a[++i]; else if (a[i].equals("--user") || a[i].equals("-i") && !c.equals("list") && !c.equals("install-file")) i++; else if (a[i].startsWith("-") && a[i].length() > 1) f.add(a[i]); else r.add(a[i]); }
        String p = r.isEmpty() ? "" : r.get(0);
        switch (c) {
            case "list": return list(p, r.size() > 1 ? r.get(1) : "", f);
            case "path": case "dump-path": {
                if (p.equals("android")) { o.append("package:/system/framework/framework-res.apk\n"); return 0; }
                Apps.App x = find(p);
                if (x == null) return 1;
                // the app at hand has the names that it hears itself, see Pm.install
                ApplicationInfo at = Pm.get().app.applicationInfo;
                if (x.pkg.equals(at.packageName)) { o.append("package:").append(at.sourceDir).append('\n'); if (at.splitSourceDirs != null) for (String s : at.splitSourceDirs) o.append("package:").append(s).append('\n'); return 0; }
                for (String s : Bundles.parts(x.file)) o.append("package:").append(s).append('\n');
                return 0;
            }
            case "install-file": return install(p, into, f);
            case "install-incremental": return fail("Error: Incremental installation not allowed.");
            case "uninstall": {
                Apps.App x = find(p);
                if (x == null) { o.append("Failure [DELETE_FAILED_INTERNAL_ERROR]\n"); return 1; }
                if (x.system) { o.append("Failure [DELETE_FAILED_INTERNAL_ERROR: part of the system]\n"); return 1; }
                boolean front = x.pkg.equals(Pm.get().app.packageName);
                if (f.contains("-k")) { Apps.rm(new File("/data/app-lib/" + x.pkg)); Apps.forget(x); Apps.rm(new File(x.file)); } else Apps.remove(x);
                o.append("Success\n");
                if (front || Pm.get().home()) Sys.host("home");
                return 0;
            }
            case "clear": {
                Apps.App x = find(p);
                if (x == null) { o.append("Failed\n"); return 1; }
                Apps.clear(x);
                o.append("Success\n");
                if (x.pkg.equals(Pm.get().app.packageName) && !Pm.get().home()) Sys.host("home");
                return 0;
            }
            case "dump": return dump(new String[] { "dumpsys", "package", p });
            case "resolve-activity": case "query-activities": {
                Intent i = intent(strip(a), 2);
                String q = i.getComponent() != null ? i.getComponent().getPackageName() : i.getPackage();
                ComponentName n = null;
                Apps.App x = q == null ? null : find(q);
                if (x != null && !x.main.isEmpty() && (i.getComponent() == null || x.main.equals(i.getComponent().getClassName()))) n = new ComponentName(x.pkg, x.main);
                else { ResolveInfo ri = Pm.get().resolveIntent(i, i.getType(), 0x10000, 0); if (ri != null) n = new ComponentName(ri.activityInfo.packageName, ri.activityInfo.name); }
                if (n == null) { o.append("No activity found\n"); return 0; }
                if (f.contains("--brief")) o.append("priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\n").append(n.flattenToShortString()).append('\n');
                else o.append("priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\nActivityInfo:\n  name=").append(n.getClassName()).append("\n  packageName=").append(n.getPackageName()).append("\n  enabled=true exported=true\n");
                return 0;
            }
            case "grant": case "revoke": {
                if (r.size() < 2) return fail("Error: no permission specified");
                Apps.App x = find(p);
                if (x == null) return none(p);
                String q = r.get(1);
                PackageParser.Package k = new PackageParser().parsePackage(new File(x.file), 0);
                if (!k.requestedPermissions.contains(q)) return fail("\nException occurred while executing '" + c + "':\njava.lang.SecurityException: Package " + p + " has not requested permission " + q) + 254;
                Pm.grants(p, g -> {
                    if (c.equals("grant")) g.add(q); else g.remove(q);
                    if (p.equals(Pm.get().app.packageName)) { Pm.granted.clear(); Pm.granted.addAll(g); }
                });
                return 0;
            }
            case "enable": case "disable": case "disable-user": case "default-state": case "hide": case "unhide": case "suspend": case "unsuspend": case "set-installer": return fail("Error: " + c + ": not in Tinydroid");
            case "get-install-location": o.append("0[auto]\n"); return 0;
            case "get-max-users": o.append("Maximum supported users: 1\n"); return 0;
            case "has-feature": { boolean h = Pm.get().hasSystemFeature(p, 0); o.append(h).append('\n'); return h ? 0 : 1; }
            case "trim-caches": case "compile": case "reconcile-secondary-dex-files": case "bg-dexopt-job": case "force-dex-opt": case "set-home-activity": case "art": o.append("Success\n"); return 0;
            case "": return fail("Package manager (package) commands:\n  list packages [-f] [-i] [-s] [-3] [-U] [--show-versioncode] [FILTER]\n  path PACKAGE\n  install [-r] [-d] [-g] [-S BYTES] [PATH|-]\n  uninstall [-k] PACKAGE\n  clear PACKAGE\n  resolve-activity [--brief] <INTENT>\n  grant|revoke PACKAGE PERMISSION");
            default: return fail("Unknown command: " + c) + 254;
        }
    }
    private static String[] strip(String[] a) { ArrayList<String> l = new ArrayList<>(); for (int i = 0; i < a.length; i++) { if (a[i].equals("--brief") || a[i].equals("--components")) continue; if (a[i].equals("--query-flags")) { i++; continue; } l.add(a[i]); } return l.toArray(new String[0]); }
    private int list(String what, String filter, Set<String> f) {
        switch (what) {
            case "package": case "packages": {
                List<Apps.App> l = known();
                l.sort((x, y) -> x.pkg.compareTo(y.pkg));
                if (!f.contains("-3") && !f.contains("-d") && "android".contains(filter)) o.append("package:").append(f.contains("-f") ? "/system/framework/framework-res.apk=" : "").append("android").append(f.contains("--show-versioncode") ? " versionCode:30" : "").append(f.contains("-U") ? " uid:1000" : "").append('\n');
                if (!f.contains("-d")) for (Apps.App a : l) {
                    if (f.contains("-3") && a.system || f.contains("-s") && !a.system || !a.pkg.contains(filter)) continue;
                    o.append("package:").append(f.contains("-f") ? Bundles.base(a.file) + "=" : "").append(a.pkg).append(f.contains("--show-versioncode") ? " versionCode:" + a.code : "").append(f.contains("-U") ? " uid:" + Pm.UID : "").append(f.contains("-i") ? "  installer=" + Apps.from(a) : "").append('\n');
                }
                return 0;
            }
            case "features": for (String s : Pm.FEATURES) o.append("feature:").append(s).append('\n'); return 0;
            case "users": o.append("Users:\n\tUserInfo{0:Owner:c13} running\n"); return 0;
            case "libraries": o.append("library:android.test.base\nlibrary:android.test.mock\nlibrary:android.test.runner\nlibrary:org.apache.http.legacy\n"); return 0;
            case "instrumentation": for (Apps.App a : known()) try { for (PackageParser.Instrumentation x : new PackageParser().parsePackage(new File(a.file), 0).instrumentation) if (filter.isEmpty() || filter.equals(x.info.targetPackage)) o.append("instrumentation:").append(a.pkg).append('/').append(x.info.name).append(" (target=").append(x.info.targetPackage).append(")\n"); } catch (Exception e) { } return 0;
            case "permission-groups": case "permissions": return 0;
            default: return fail("Error: unknown list type '" + what + "'") - 2;
        }
    }
    /** A file has come in: is it an app, and may it take the place of another one? `into`: it is a part that comes to those of this app */
    private int install(String tmp, String into, Set<String> f) {
        String w = null, in = tmp;
        PackageParser.Package p = null;
        // a folder has the parts of one app
        try { if (into != null) { File d = new File(tmp); if (!d.isDirectory()) { d = new File(tmp + "d"); d.mkdirs(); new File(tmp).renameTo(new File(d, "0.apk")); } in = tmp = d.getPath(); Installer.inherit(d, into); }
            if (new File(tmp).isDirectory()) tmp = Bundles.order(new File(tmp)).getPath(); else if (PackageParser.parseApkLite(new File(tmp), 0).isSplitRequired) w = "INSTALL_FAILED_MISSING_SPLIT: Missing split for the app"; if (w == null) p = new PackageParser().parsePackage(new File(tmp), 0); }
        catch (java.io.IOException x) { w = x.getMessage(); }
        catch (PackageParser.PackageParserException x) { w = PackageManager.installStatusToString(x.error, String.valueOf(x.getMessage()).replace(tmp, "base.apk")); }
        if (p != null) {
            Apps.App old = find(p.packageName);
            byte[][] s = Sys.certs(Bundles.base(tmp)), t = old == null || old.system ? null : Sys.certs(Bundles.base(old.file));
            if (s == null) w = "INSTALL_PARSE_FAILED_NO_CERTIFICATES: Failed to collect certificates from base.apk";
            else if (!Bundles.fits(tmp)) w = "INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries, res=-113";
            else if (old != null && old.system) w = "INSTALL_FAILED_ALREADY_EXISTS: " + p.packageName + " is part of the system";
            else if (old != null && f.contains("-R")) w = "INSTALL_FAILED_ALREADY_EXISTS: Attempt to re-install " + p.packageName + " without first uninstalling.";
            else if (t != null && t.length > 1 && !same(s, t)) w = "INSTALL_FAILED_UPDATE_INCOMPATIBLE: Package " + p.packageName + " signatures do not match previously installed version; ignoring!";
            else if (old != null && p.mVersionCode < old.code && !f.contains("-d")) w = "INSTALL_FAILED_VERSION_DOWNGRADE: Downgrade detected: Update version code " + p.mVersionCode + " is older than current " + old.code;
            if (w == null) {
                boolean front = p.packageName.equals(Pm.get().app.packageName);
                if (Apps.place(new File(tmp), p.packageName, null) == null) w = "INSTALL_FAILED_INVALID_APK";
                else {
                    if (f.contains("-g")) { PackageParser.Package q = p; Pm.grants(p.packageName, g -> { for (String x : q.requestedPermissions) if (Pm.dangerous(x)) g.add(x); }); }
                    if (new File(in).isDirectory()) Apps.rm(new File(in));
                    // the name of a store that has nothing to do with it is not written down. (All in one line: a tool may take a second one that comes later for a failure)
                    o.append("Success").append(f.contains("-i") ? " (-i was left out: only an app that installs another one counts as its installer)" : "").append('\n');
                    // the home screen shows what there is now; an app whose code was replaced ends
                    if (front || Pm.get().home()) Sys.host("home");
                    return 0;
                }
            }
        }
        if (new File(in).isDirectory()) Apps.rm(new File(in));
        o.append("Failure [").append(w).append("]\n");
        return 1;
    }
    /** Is one of the certificates in both? The first entry is something else. */
    static boolean same(byte[][] a, byte[][] b) { for (int i = 1; i < a.length; i++) for (int k = 1; k < b.length; k++) if (Arrays.equals(a[i], b[k])) return true; return false; }

    // ---- the rest ----
    private int settings(String[] a) {
        // there is one user
        for (int i = 1; i < a.length - 1; i++) if (a[i].equals("--user")) { ArrayList<String> l = new ArrayList<>(Arrays.asList(a)); l.subList(i, i + 2).clear(); return settings(l.toArray(new String[0])); }
        String c = a.length > 1 ? a[1] : "", ns = a.length > 2 ? a[2] : "", k = a.length > 3 ? a[3] : "";
        if (!Arrays.asList("system", "secure", "global").contains(ns)) return fail("Invalid namespace '" + ns + "'") + 254;
        Settings v = Settings.get();
        switch (c) {
            case "get": o.append(v.get(ns, k)).append('\n'); return 0;
            case "put": v.put(ns, k, a.length > 4 ? a[4] : ""); return 0;
            case "delete": case "reset": o.append("Deleted ").append(v.get(ns, k) != null ? 1 : 0).append(" rows\n"); v.put(ns, k, null); return 0;
            case "list": for (String x : v.list(ns)) o.append(x).append('\n'); return 0;
            default: return fail("Invalid command: " + c) + 254;
        }
    }
    static void open(String pkg) { try { new Adb().monkey(new String[] { "monkey", "-p", pkg, "1" }); } catch (Exception t) { Log.w("tinydroid", "cannot open " + pkg, t); } }
    private int monkey(String[] a) throws Exception {
        String p = null;
        for (int i = 1; i < a.length - 1; i++) if (a[i].equals("-p")) p = a[i + 1];
        Apps.App x = p == null ? null : find(p);
        if (x == null || x.main.isEmpty()) { o.append("** No activities found to run, monkey aborted.\n"); return 252; }
        o.append("Events injected: 1\n## Network stats: elapsed time=0ms (0ms mobile, 0ms wifi, 0ms not connected)\n");
        int n = o.length();
        int r = start(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setClassName(x.pkg, x.main));
        o.setLength(n);
        e.setLength(0);
        return r;
    }
    private int dump(String[] a) throws Exception {
        String k = a[1];
        Atm t = Atm.get();
        Atm.Act top = t.resumed;
        String cur = top == null ? "null" : "ActivityRecord{" + Integer.toHexString(System.identityHashCode(top)) + " u0 " + new ComponentName(top.info.packageName, top.info.name).flattenToShortString() + " t1}";
        switch (k) {
            case "activity": case "activity_task": {
                String s = a.length > 2 ? a[2] : "activities";
                if (s.equals("services")) { o.append("ACTIVITY MANAGER SERVICES (dumpsys activity services)\n"); for (Am.Svc x : Am.get().svcs.values()) o.append("  * ServiceRecord{").append(Integer.toHexString(System.identityHashCode(x))).append(" u0 ").append(x.n.flattenToShortString()).append("}\n    startRequested=").append(x.started).append(" connections=").append(x.conns()).append('\n'); return 0; }
                if (s.equals("broadcasts") || s.equals("providers") || s.equals("processes") || s.equals("p")) { o.append("ACTIVITY MANAGER RUNNING PROCESSES (dumpsys activity processes)\n  *APP* UID 10085 ProcessRecord{1 4321:").append(Pm.get().app.packageName).append("/u0a85}\n"); return 0; }
                if (s.equals("top")) {
                    java.io.StringWriter b = new java.io.StringWriter();
                    java.io.PrintWriter w = new java.io.PrintWriter(b);
                    android.view.WindowManagerGlobal g = android.view.WindowManagerGlobal.getInstance();
                    String no = Sys.robot();
                    if (no != null) w.println("  Views: " + no);
                    else for (String x : g.getViewRootNames()) { android.view.View v = g.getRootView(x); if (v == null) continue; w.println("  WINDOW " + x); v.getViewRootImpl().dump("    ", null, w, null); }
                    w.flush();
                    o.append("TASK ").append(Pm.get().app.packageName).append(" id=1\n  ACTIVITY ").append(cur).append(" pid=4321\n").append(b);
                    return 0;
                }
                o.append("ACTIVITY MANAGER ACTIVITIES (dumpsys activity activities)\nDisplay #0 (activities from top to bottom):\n  Stack #1: type=standard mode=fullscreen\n    * Task{1 #1 A=").append(Pm.get().app.packageName).append(" U=0 sz=").append(t.stack.size()).append("}\n");
                for (int i = t.stack.size() - 1; i >= 0; i--) { Atm.Act x = t.stack.get(i); o.append("      * Hist #").append(i).append(": ActivityRecord{").append(Integer.toHexString(System.identityHashCode(x))).append(" u0 ").append(new ComponentName(x.info.packageName, x.info.name).flattenToShortString()).append(" t1}\n          Intent { ").append(x.intent).append(" }\n          state=").append(new String[] { "INITIALIZING", "RESUMED", "PAUSING", "PAUSED", "STOPPED" }[x.state]).append(" finishing=").append(x.finishing).append('\n'); }
                o.append("\n    mResumedActivity: ").append(cur).append("\n  ResumedActivity: ").append(cur).append("\n  mFocusedApp=").append(cur).append('\n');
                return 0;
            }
            case "window": {
                Wm w = Wm.get();
                int[] d = Sys.display();
                o.append("WINDOW MANAGER WINDOWS (dumpsys window windows)\n");
                int n = 0;
                for (Wm.Win x : w.sorted()) o.append("  Window #").append(n++).append(' ').append(name(x)).append(":\n    mOwnerUid=10085 package=").append(Pm.get().app.packageName).append(" ty=").append(x.a.type).append(" fl=").append(Integer.toHexString(x.a.flags)).append("\n    frame=").append(x.frame.toShortString()).append(" isVisible=").append(x.shown()).append('\n');
                o.append("\n  Display: mDisplayId=0\n    init=").append(d[0]).append('x').append(d[1]).append(' ').append(d[2]).append("dpi cur=").append(d[0]).append('x').append(d[1]).append(" app=").append(d[0]).append('x').append(d[1]).append("\n  mCurrentFocus=").append(w.focus == null ? "null" : name(w.focus)).append("\n  mFocusedApp=").append(cur).append("\n  mCurrentRotation=ROTATION_").append(d[4] * 90).append("\n");
                return 0;
            }
            case "display": { int[] d = Sys.display(); o.append("DISPLAY MANAGER (dumpsys display)\n  mStableDisplaySize=Point(").append(d[0]).append(", ").append(d[1]).append(")\n  mDefaultViewport=DisplayViewport{valid=true, displayId=0, orientation=").append(d[4]).append(", deviceWidth=").append(d[0]).append(", deviceHeight=").append(d[1]).append("}\n  mBaseDisplayInfo=DisplayInfo{\"Built-in Screen\", real ").append(d[0]).append(" x ").append(d[1]).append(", density ").append(d[2]).append(", state ON}\n"); return 0; }
            case "battery": { Intent b = Am.battery(); o.append("Current Battery Service state:\n  AC powered: false\n  USB powered: true\n  Wireless powered: false\n  status: ").append(b.getIntExtra("status", 0)).append("\n  health: ").append(b.getIntExtra("health", 0)).append("\n  present: true\n  level: ").append(b.getIntExtra("level", 0)).append("\n  scale: 100\n  voltage: ").append(b.getIntExtra("voltage", 0)).append("\n  temperature: ").append(b.getIntExtra("temperature", 0)).append("\n  technology: Li-ion\n"); return 0; }
            case "dbinfo": {
                java.io.StringWriter b = new java.io.StringWriter();
                java.io.PrintWriter w = new java.io.PrintWriter(b);
                android.database.sqlite.SQLiteDebug.dump(new android.util.PrintWriterPrinter(w), Arrays.copyOfRange(a, 2, a.length));
                w.flush();
                o.append("Applications Database Info:\n\n** Database info for pid ").append(android.os.Process.myPid()).append(" [").append(Pm.get().app.packageName).append("] **\n").append(b);
                return 0;
            }
            case "power": o.append("POWER MANAGER (dumpsys power)\n  mWakefulness=Awake\n  Display Power: state=ON\n"); return 0;
            case "input": o.append("INPUT MANAGER (dumpsys input)\n  Input Reader State:\n    SurfaceOrientation: ").append(Sys.display()[4]).append('\n'); return 0;
            case "input_method": o.append("Current Input Method Manager state:\n  mInputShown=").append(Wm.get().imeHeight > 0).append('\n'); return 0;
            case "package": {
                ArrayList<Apps.App> l = new ArrayList<>();
                for (Apps.App x : known()) if (a.length < 3 || a[2].startsWith("-") || a[2].isEmpty() || x.pkg.equals(a[2])) l.add(x);
                if (l.isEmpty()) { o.append("Unable to find package: ").append(a[2]).append('\n'); return 0; }
                for (Apps.App x : l) if (!x.main.isEmpty()) o.append(l.get(0) == x ? "Activity Resolver Table:\n  Non-Data Actions:\n      android.intent.action.MAIN:\n" : "").append("        ").append(Integer.toHexString(x.pkg.hashCode())).append(' ').append(new ComponentName(x.pkg, x.main).flattenToShortString()).append('\n');
                o.append("\nPackages:\n");
                java.text.SimpleDateFormat df = new java.text.SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.ROOT);
                for (Apps.App x : l) {
                    o.append("  Package [").append(x.pkg).append("] (").append(Integer.toHexString(x.pkg.hashCode())).append("):\n    userId=").append(Pm.UID).append("\n    codePath=").append(x.file).append("\n    resourcePath=").append(x.file).append("\n    legacyNativeLibraryDir=/data/app-lib/").append(x.pkg).append("\n    primaryCpuAbi=arm64-v8a\n    versionCode=").append(x.code).append(" targetSdk=").append(x.target).append("\n    versionName=").append(x.version).append("\n    dataDir=/data/user/0/").append(x.pkg).append("\n    firstInstallTime=").append(df.format(new Date(x.time))).append("\n    lastUpdateTime=").append(df.format(new Date(x.time))).append("\n    pkgFlags=[ ").append(x.system ? "SYSTEM " : "").append("HAS_CODE ]\n");
                    if (l.size() > 1) continue;
                    PackageParser.Package q = new PackageParser().parsePackage(new File(x.file), 0);
                    Set<String> g = Pm.grants(x.pkg);
                    o.append("    requested permissions:\n");
                    for (String s : q.requestedPermissions) o.append("      ").append(s).append('\n');
                    o.append("    install permissions:\n");
                    for (String s : q.requestedPermissions) if (!Pm.dangerous(s)) o.append("      ").append(s).append(": granted=true\n");
                    o.append("    User 0: ceDataInode=1 installed=true hidden=false suspended=false stopped=false notLaunched=false enabled=0\n      runtime permissions:\n");
                    for (String s : q.requestedPermissions) if (Pm.dangerous(s)) o.append("        ").append(s).append(": granted=").append(g.contains(s)).append('\n');
                }
                return 0;
            }
            default: return fail("Can't find service: " + k);
        }
    }
    private static String name(Wm.Win w) { return "Window{" + Integer.toHexString(System.identityHashCode(w)) + " u0 " + w.a.getTitle() + "}"; }
}
