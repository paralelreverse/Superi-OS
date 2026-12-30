package tinydroid;

import android.content.*;
import android.content.pm.*;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.system.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** Shared storage: types of files, names for documents, and the providers that hand them to apps. */
public final class Store {
    public static final String DOCS = "com.android.externalstorage.documents", MEDIA = "media", LOADS = "downloads";
    public static final File ROOT = new File("/storage/emulated/0"), PC = new File(ROOT, "Computer"), DOWN = new File(ROOT, "Download");
    /** Files on their way to another app. */
    static final File HAND = new File("/data/system/share");

    /** Type of a file by its name. The framework has a table that knows more, but it would stay in memory. */
    public static String mime(String n) {
        int i = n.lastIndexOf('.');
        switch (i < 0 ? "" : n.substring(i + 1).toLowerCase(Locale.ROOT)) {
            case "jpg": case "jpeg": case "jpe": return "image/jpeg";
            case "png": return "image/png";
            case "gif": return "image/gif";
            case "webp": return "image/webp";
            case "bmp": return "image/x-ms-bmp";
            case "svg": return "image/svg+xml";
            case "heic": return "image/heic";
            case "heif": return "image/heif";
            case "ico": return "image/x-icon";
            case "tif": case "tiff": return "image/tiff";
            case "mp4": case "m4v": return "video/mp4";
            case "3gp": return "video/3gpp";
            case "mkv": return "video/x-matroska";
            case "webm": return "video/webm";
            case "avi": return "video/avi";
            case "mov": return "video/quicktime";
            case "ts": return "video/mp2ts";
            case "mp3": return "audio/mpeg";
            case "m4a": return "audio/mp4";
            case "aac": return "audio/aac";
            case "ogg": case "oga": return "audio/ogg";
            case "opus": return "audio/opus";
            case "flac": return "audio/flac";
            case "wav": return "audio/x-wav";
            case "mid": case "midi": return "audio/midi";
            case "amr": return "audio/amr";
            case "dng": return "image/x-adobe-dng";
            case "avif": return "image/avif";
            case "mpg": case "mpeg": return "video/mpeg";
            case "wmv": return "video/x-ms-wmv";
            case "flv": return "video/x-flv";
            case "m3u": return "audio/x-mpegurl";
            case "m3u8": return "application/vnd.apple.mpegurl";
            case "pls": return "audio/x-scpls";
            case "srt": return "application/x-subrip";
            case "vtt": return "text/vtt";
            case "txt": case "text": case "log": case "conf": case "ini": return "text/plain";
            case "md": case "markdown": return "text/markdown";
            case "htm": case "html": return "text/html";
            case "css": return "text/css";
            case "csv": return "text/csv";
            case "xml": return "text/xml";
            case "ics": return "text/calendar";
            case "vcf": return "text/x-vcard";
            case "rtf": return "text/rtf";
            case "c": case "h": case "cpp": case "java": case "py": case "sh": case "rs": case "kt": return "text/plain";
            case "json": return "application/json";
            case "js": return "application/javascript";
            case "pdf": return "application/pdf";
            case "epub": return "application/epub+zip";
            case "zip": return "application/zip";
            case "gz": return "application/gzip";
            case "tar": return "application/x-tar";
            case "7z": return "application/x-7z-compressed";
            case "rar": return "application/rar";
            case "apk": case "xapk": case "apks": case "apkm": return "application/vnd.android.package-archive";
            case "doc": return "application/msword";
            case "docx": return "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
            case "xls": return "application/vnd.ms-excel";
            case "xlsx": return "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
            case "ppt": return "application/vnd.ms-powerpoint";
            case "pptx": return "application/vnd.openxmlformats-officedocument.presentationml.presentation";
            case "odt": return "application/vnd.oasis.opendocument.text";
        }
        return "application/octet-stream";
    }
    /** The usual ending for a type, or null. */
    static String ext(String mime) {
        switch (String.valueOf(mime)) {
            case "image/jpeg": case "image/jpg": return "jpg"; case "image/png": return "png"; case "image/gif": return "gif"; case "image/webp": return "webp"; case "image/svg+xml": return "svg";
            case "video/mp4": return "mp4"; case "video/webm": return "webm"; case "video/3gpp": return "3gp"; case "audio/mpeg": return "mp3"; case "audio/mp4": return "m4a"; case "audio/ogg": return "ogg"; case "audio/x-wav": case "audio/wav": return "wav"; case "audio/flac": return "flac"; case "audio/mpegurl": case "audio/x-mpegurl": return "m3u";
            case "text/plain": return "txt"; case "text/markdown": return "md"; case "text/html": return "html"; case "text/csv": return "csv"; case "text/xml": case "application/xml": return "xml"; case "text/calendar": return "ics"; case "text/x-vcard": case "text/vcard": return "vcf";
            case "application/json": return "json"; case "application/pdf": return "pdf"; case "application/zip": return "zip"; case "application/gzip": return "gz"; case "application/epub+zip": return "epub"; case "application/vnd.android.package-archive": return "apk";
        }
        return null;
    }
    /** Does a type fit one of these patterns? */
    public static boolean fits(String mime, String... want) {
        if (want == null || want.length == 0) return true;
        for (String w : want) {
            if (w == null || w.equals("*/*") || w.equals("*") || w.equalsIgnoreCase(mime)) return true;
            if (w.endsWith("/*") && mime.regionMatches(true, 0, w, 0, w.length() - 1)) return true;
        }
        return false;
    }
    /** What a name may not contain on any of the systems below. */
    public static String clean(String n) {
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < n.length(); i++) { char c = n.charAt(i); s.append(c < 32 || c == 127 || "/\\:*?\"<>|".indexOf(c) >= 0 ? '_' : c); }
        String r = s.toString().trim();
        while (r.startsWith("..")) r = r.substring(1);
        if (r.length() > 120) { int i = r.lastIndexOf('.'); String e = i > 0 && r.length() - i < 12 ? r.substring(i) : ""; r = r.substring(0, 120 - e.length()) + e; }
        return r.isEmpty() || r.equals(".") ? "file" : r;
    }
    /** A file in this folder that does not exist yet, with an ending that suits the type. */
    public static File fresh(File dir, String mime, String name) {
        name = clean(name);
        String e = ext(mime);
        if (e != null && !mime(name).equals(mime) && !(mime.equals("text/plain") && mime(name).startsWith("text/"))) name += "." + e;
        File f = new File(dir, name);
        int i = name.lastIndexOf('.');
        String a = i > 0 ? name.substring(0, i) : name, z = i > 0 ? name.substring(i) : "";
        for (int k = 1; f.exists(); k++) f = new File(dir, a + " (" + k + ")" + z);
        return f;
    }

    /** The same, and it is there from now on, empty: nobody else gets this name while somebody is still about to write it. */
    static File reserve(File dir, String mime, String name) throws IOException { while (true) { File f = fresh(dir, mime, name); if (f.createNewFile()) return f; } }

    // ---- documents: "primary:Download/a.txt" ----
    static File file(String id) throws FileNotFoundException {
        int i = id.indexOf(':');
        String r = i < 0 ? id : id.substring(0, i), p = i < 0 ? "" : id.substring(i + 1);
        File b = r.equals("primary") ? ROOT : r.equals("home") ? new File(ROOT, "Documents") : r.equals("share") ? HAND : null;
        if (b == null || ("/" + p + "/").contains("/../")) throw new FileNotFoundException("No document " + id);
        return p.isEmpty() ? b : new File(b, p);
    }
    static String id(File f) {
        String p = f.getPath(), r = ROOT.getPath(), h = HAND.getPath();
        if (p.startsWith("/sdcard")) p = r + p.substring(7);
        if (p.equals(r)) return "primary:";
        return p.startsWith(r + "/") ? "primary:" + p.substring(r.length() + 1) : p.startsWith(h + "/") ? "share:" + p.substring(h.length() + 1) : null;
    }
    public static Uri uri(File f) { return DocumentsContract.buildDocumentUri(DOCS, id(f)); }

    // ---- the providers of the system exist once somebody asks for them ----
    private static final HashMap<String, ContentProvider> live = new HashMap<>();
    static ProviderInfo info(String auth) {
        String n = People.AUTH.equals(auth) ? "tinydroid.People" : Dates.AUTH.equals(auth) ? "tinydroid.Dates" : Calls.AUTH.equals(auth) || Calls.BLOCKED.equals(auth) ? "tinydroid.Calls" : Texts.SMS.equals(auth) || Texts.MMS.equals(auth) || Texts.BOTH.equals(auth) ? "tinydroid.Texts" : "user_dictionary".equals(auth) ? "tinydroid.Words" : DOCS.equals(auth) ? "tinydroid.Docs" : MEDIA.equals(auth) ? "tinydroid.Media" : LOADS.equals(auth) ? "tinydroid.Loads" : null;
        if (n == null) return null;
        ProviderInfo p = new ProviderInfo();
        p.authority = auth; p.name = n; p.packageName = "android"; p.processName = "android"; p.exported = p.grantUriPermissions = p.enabled = true;
        if (auth.equals(DOCS)) p.readPermission = p.writePermission = "android.permission.MANAGE_DOCUMENTS";
        String what = n.equals("tinydroid.People") ? "CONTACTS" : n.equals("tinydroid.Dates") ? "CALENDAR" : auth.equals(Calls.AUTH) ? "CALL_LOG" : null;
        if (what != null) { p.readPermission = "android.permission.READ_" + what; p.writePermission = "android.permission.WRITE_" + what; }
        // who may write messages is another question (Texts)
        if (n.equals("tinydroid.Texts")) p.readPermission = "android.permission.READ_SMS";
        p.applicationInfo = new ApplicationInfo(); p.applicationInfo.packageName = "android"; p.applicationInfo.uid = 1000;
        return p;
    }
    static synchronized IContentProvider provider(String auth) {
        // these three are about the same tables
        if (auth.equals(Texts.SMS) || auth.equals(Texts.MMS)) auth = Texts.BOTH;
        ContentProvider p = live.get(auth);
        if (p == null) {
            p = auth.equals(People.AUTH) ? new People() : auth.equals(Dates.AUTH) ? new Dates() : auth.equals(Calls.AUTH) || auth.equals(Calls.BLOCKED) ? new Calls(auth.equals(Calls.BLOCKED)) : auth.equals(Texts.BOTH) ? new Texts() : auth.equals("user_dictionary") ? new Words() : auth.equals(DOCS) ? new Docs() : auth.equals(MEDIA) ? new Media() : new Loads();
            ProviderInfo i = info(auth);
            if (auth.equals(Texts.BOTH)) i.authority = Texts.BOTH + ";" + Texts.SMS + ";" + Texts.MMS;
            p.attachInfo(Boot.thread.getSystemContext(), i);
            live.put(auth, p);
        }
        return p.getIContentProvider();
    }

    // ---- screens of the system, which run in the process of the app ----
    static boolean ours(String cls) { return cls.startsWith("tinydroid."); }
    /** Those that can be asked for by name */
    private static final List<String> SCREENS = Arrays.asList("tinydroid.Pick", "tinydroid.Downloads", "tinydroid.Paper", "tinydroid.Share", "tinydroid.Allow", "tinydroid.Ask", "tinydroid.Crop", "tinydroid.Whom", "tinydroid.Install", Tempat.PAGE);
    static ActivityInfo screen(String cls) {
        ActivityInfo a = new ActivityInfo();
        ApplicationInfo p = a.applicationInfo = new ApplicationInfo();
        // without a source of its own it gets the resources of the framework and nothing else
        p.packageName = a.packageName = "android"; p.processName = a.processName = Pm.get().app.applicationInfo.processName; p.uid = Pm.UID; p.targetSdkVersion = 30; p.minSdkVersion = 30; p.dataDir = p.credentialProtectedDataDir = p.deviceProtectedDataDir = "/data/system"; p.enabled = true; p.flags = ApplicationInfo.FLAG_SYSTEM | ApplicationInfo.FLAG_INSTALLED | ApplicationInfo.FLAG_HAS_CODE | ApplicationInfo.FLAG_SUPPORTS_RTL;
        a.name = cls; a.enabled = a.exported = true; a.nonLocalizedLabel = p.nonLocalizedLabel = tr("Files");
        a.theme = !cls.equals("tinydroid.Pick") && !cls.equals("tinydroid.Downloads") && !cls.equals("tinydroid.Crop") && !cls.equals(Tempat.PAGE) ? android.R.style.Theme_Translucent_NoTitleBar : android.R.style.Theme_Material_Light_NoActionBar;
        a.softInputMode = android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN;
        // where the language is chosen everything is written anew in it
        a.configChanges = cls.equals(Tempat.PAGE) ? ~(ActivityInfo.CONFIG_LOCALE | ActivityInfo.CONFIG_LAYOUT_DIRECTION) : -1;
        return a;
    }
    /** The screen of the system that answers an intent, or null. */
    static String answers(Intent i, String type) {
        String a = i.getAction(), p = i.getPackage(), t = type != null ? type : i.getType();
        if (i.getComponent() != null) { String c = i.getComponent().getClassName(); return SCREENS.contains(c) ? c : c.equals(Ask.CHOOSER) || c.equals(Vpn.ASK) || c.equals(Ask.RECORD) ? "tinydroid.Ask" : null; }
        if (Ask.takes(i)) return "tinydroid.Ask";
        if (p == null && Whom.takes(i, type)) return "tinydroid.Whom";
        if (Tempat.takes(a)) return Tempat.PAGE;
        if (a != null && Install.takes(a, i, t)) return "tinydroid.Install";
        if (a == null || p != null && !p.endsWith(".documentsui")) return null;
        switch (a) {
            case Crop.ACTION: return "tinydroid.Crop";
            case android.app.DownloadManager.ACTION_VIEW_DOWNLOADS: return "tinydroid.Downloads";
            case Intent.ACTION_GET_CONTENT: case Intent.ACTION_OPEN_DOCUMENT: case Intent.ACTION_CREATE_DOCUMENT: case Intent.ACTION_OPEN_DOCUMENT_TREE: case "android.provider.action.PICK_IMAGES": return "tinydroid.Pick";
            case Intent.ACTION_PICK: { Uri u = i.getData(); return u != null && MEDIA.equals(u.getAuthority()) || t != null && (t.startsWith("image/") || t.startsWith("video/") || t.startsWith("audio/")) ? "tinydroid.Pick" : null; }
        }
        return null;
    }

    // ---- copies ----
    /** In pieces, so that size does not matter. */
    static long copy(InputStream i, OutputStream o) throws IOException { byte[] b = new byte[64 << 10]; long n = 0; int k; while ((k = i.read(b)) > 0) { o.write(b, 0, k); n += k; } return n; }
    public static void copy(File a, File b) throws IOException {
        if (a.isDirectory()) {
            if (!b.isDirectory() && !b.mkdirs()) throw new IOException("mkdir " + b);
            String[] l = a.list();
            if (l != null) for (String n : l) copy(new File(a, n), new File(b, n));
            return;
        }
        try (InputStream i = new FileInputStream(a); OutputStream o = new FileOutputStream(b)) { copy(i, o); } catch (IOException e) { b.delete(); throw e; }
        b.setLastModified(a.lastModified());
    }
    public static boolean remove(File f) { if (f.isDirectory()) { String[] l = f.list(); if (l != null) for (String n : l) remove(new File(f, n)); } return f.delete(); }
    public static boolean move(File a, File b) { if (a.renameTo(b)) return true; try { copy(a, b); return remove(a); } catch (IOException e) { remove(b); return false; } }
    /** Everything in one question to the system: null if there is no such file. */
    static StructStat stat(File f) { try { return Os.stat(f.getPath()); } catch (ErrnoException e) { return null; } }
    /** For people: 1.4 MB, or 1,4 MB where one writes it so */
    public static String size(long n) {
        if (n < 1000) return n + " B";
        double d = n / 1000.0; int i = 0;
        while (d >= 999.5 && i < 3) { d /= 1000; i++; }
        return String.format(Boot.locale(), d < 9.95 ? "%.1f %cB" : "%.0f %cB", d, "kMGT".charAt(i));
    }
    /** The day, or the time if that is today, as the device writes them */
    public static String date(long ms) {
        Context c = Boot.thread.getSystemContext();
        Date d = new Date(ms);
        return android.text.format.DateUtils.isToday(ms) ? tr("today {0}", android.text.format.DateFormat.getTimeFormat(c).format(d)) : android.text.format.DateFormat.getMediumDateFormat(c).format(d);
    }
    static void toast(String t) { Sys.host("toast 3500 " + t); }
}
