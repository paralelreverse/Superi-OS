package tinydroid;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.webkit.*;
import java.io.File;
import java.util.*;

/**
 * android.webkit as apps know it. The engine behind it is the browser of this computer (WebEngine), and many apps never need one:
 * they make a WebView at their start, or ask for cookies and the name of the browser. All of that is answered here, without it.
 */
public abstract class Web implements WebViewFactoryProvider {
    private static WebViewFactoryProvider me;
    /** Called by the runtime in place of WebViewFactory.getProvider. */
    static WebViewFactoryProvider get() { if (me == null) me = Sys.implement(Web.class); return me; }
    /** The name of the browser: an Android WebView on a device called Tinydroid, with the version of the engine that is there */
    static String agent() { String v = WebEngine.version(); return "Mozilla/5.0 (Linux; Android " + Build.VERSION.RELEASE + "; " + Build.MODEL + " Build/" + Build.ID + "; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/" + v + " Mobile Safari/537.36"; }
    private Statics st; private WebIconDatabase ic; private WebStorage ws; private WebViewDatabase db; private GeolocationPermissions geo; private ServiceWorkerController sw; private TracingController tr;
    public Statics getStatics() { if (st == null) st = Sys.implement(St.class); return st; }
    public WebViewProvider createWebView(WebView v, WebView.PrivateAccess p) { WebPage w = Sys.implement(WebPage.class); w.v = v; w.p = p; w.s = Sys.implement(Set.class); w.s.page = w; w.s.files = Pm.get().app.applicationInfo.targetSdkVersion < 30; return w; }
    public CookieManager getCookieManager() { return WebCookies.get(); }
    public WebIconDatabase getWebIconDatabase() { if (ic == null) ic = Sys.implement(WebIconDatabase.class); return ic; }
    public WebStorage getWebStorage() { if (ws == null) ws = new Store(); return ws; }
    public WebViewDatabase getWebViewDatabase(Context c) { if (db == null) db = Sys.implement(WebViewDatabase.class); return db; }
    public GeolocationPermissions getGeolocationPermissions() { if (geo == null) geo = new GeolocationPermissions(); return geo; }
    public ServiceWorkerController getServiceWorkerController() { if (sw == null) sw = Sys.implement(Worker.class); return sw; }
    public TracingController getTracingController() { if (tr == null) tr = Sys.implement(TracingController.class); return tr; }
    public ClassLoader getWebViewClassLoader() { return Web.class.getClassLoader(); }

    /** What draws web pages, as a package: apps want to know its version before they make a page. */
    abstract static class Update extends IWebViewUpdateService.Stub {
        static final String NAME = "com.android.webview";
        public android.content.pm.PackageInfo getCurrentWebViewPackage() {
            android.content.pm.PackageInfo p = new android.content.pm.PackageInfo();
            android.content.pm.ApplicationInfo a = p.applicationInfo = new android.content.pm.ApplicationInfo();
            a.packageName = p.packageName = NAME; a.processName = NAME; a.nonLocalizedLabel = "Android System WebView"; a.enabled = true; a.uid = android.os.Process.SYSTEM_UID;
            a.flags = android.content.pm.ApplicationInfo.FLAG_SYSTEM | android.content.pm.ApplicationInfo.FLAG_INSTALLED | android.content.pm.ApplicationInfo.FLAG_HAS_CODE;
            a.minSdkVersion = 21; a.targetSdkVersion = Build.VERSION.SDK_INT;
            p.versionName = WebEngine.version();
            // the way Chromium counts: 138.0.7204.63 is 720406300
            String[] v = p.versionName.split("\\.");
            try { p.setLongVersionCode(Long.parseLong(v[2]) * 100000 + Long.parseLong(v[3]) * 100); } catch (RuntimeException e) { }
            return p;
        }
        public String getCurrentWebViewPackageName() { return NAME; }
        public WebViewProviderInfo[] getAllWebViewPackages() { return new WebViewProviderInfo[] { new WebViewProviderInfo(NAME, "Android System WebView", true, true, null) }; }
        public WebViewProviderInfo[] getValidWebViewPackages() { return getAllWebViewPackages(); }
        public WebViewProviderResponse waitForAndGetProvider() { return new WebViewProviderResponse(getCurrentWebViewPackage(), WebViewFactory.LIBLOAD_SUCCESS); }
    }
    abstract static class St implements Statics {
        public String getDefaultUserAgent(Context c) { return agent(); }
        public String findAddress(String s) { return null; }
        public void initSafeBrowsing(Context c, ValueCallback<Boolean> r) { if (r != null) WebEngine.main.post(() -> r.onReceiveValue(false)); }
        public void setSafeBrowsingWhitelist(List<String> h, ValueCallback<Boolean> r) { if (r != null) WebEngine.main.post(() -> r.onReceiveValue(true)); }
        public Uri getSafeBrowsingPrivacyPolicyUrl() { return Uri.parse("https://www.google.com/chrome/privacy/"); }
        public void clearClientCertPreferences(Runnable r) { if (r != null) WebEngine.main.post(r); }
        public Uri[] parseFileChooserResult(int code, Intent i) {
            if (code != -1 || i == null) return null;
            android.content.ClipData c = i.getClipData();
            if (c != null) { Uri[] r = new Uri[c.getItemCount()]; for (int k = 0; k < r.length; k++) r[k] = c.getItemAt(k).getUri(); return r; }
            return i.getData() == null ? null : new Uri[] { i.getData() };
        }
    }
    abstract static class Worker extends ServiceWorkerController { private ServiceWorkerWebSettings s; public ServiceWorkerWebSettings getServiceWorkerWebSettings() { if (s == null) s = Sys.implement(ServiceWorkerWebSettings.class); return s; } }
    /** What pages have stored lies in the engine's own folder. */
    private static final class Store extends WebStorage {
        private static void clear(File f) { File[] l = f.listFiles(); if (l != null) for (File x : l) clear(x); f.delete(); }
        public void deleteAllData() { if (WebEngine.up) { WebPage p = WebEngine.pages.size() == 0 ? null : WebEngine.pages.valueAt(0); if (p != null) { p.evaluateJavaScript("try{localStorage.clear();sessionStorage.clear()}catch(e){}", null); if (p.getUrl() != null) deleteOrigin(p.getUrl()); } } else for (String n : new String[] { "Local Storage", "IndexedDB", "Session Storage", "WebStorage" }) clear(new File(WebEngine.folder(), "engine/Default/" + n)); }
        public void deleteOrigin(String o) { Uri u = Uri.parse(o); if (WebEngine.up && WebEngine.pages.size() > 0) WebEngine.say(WebEngine.pages.keyAt(0), "Storage.clearDataForOrigin", WebEngine.o("origin", u.getScheme() + "://" + u.getEncodedAuthority(), "storageTypes", "local_storage,indexeddb,websql,cache_storage,service_workers"), null); }
        public void getOrigins(ValueCallback<Map> r) { WebEngine.main.post(() -> r.onReceiveValue(new HashMap<>())); }
        public void getUsageForOrigin(String o, ValueCallback<Long> r) { WebEngine.main.post(() -> r.onReceiveValue(0L)); }
        public void getQuotaForOrigin(String o, ValueCallback<Long> r) { WebEngine.main.post(() -> r.onReceiveValue(0L)); }
    }
    /** What an app has chosen. It hears its own choice again, and most of it means nothing here. */
    abstract static class Set extends WebSettings {
        WebPage page; private String agent; private int zoom = 100, font = 16, fixed = 13, least = 8, cache = LOAD_DEFAULT, mixed = MIXED_CONTENT_NEVER_ALLOW;
        /** JavaScript, files of the device, windows of their own */
        boolean js, files, many;
        private boolean dom, wide, over, zooms = true, built, shows = true, open, content = true, images = true, noimg, noload, hand = true, fromfile, all, data, form = true, off;
        /** Whoever only added a word to our name may have done so before the engine ran for the first time: then the version in it was a guess. */
        String agent() { return agent == null ? Web.agent() : agent.replace("Chrome/" + WebEngine.GUESS + " ", "Chrome/" + WebEngine.version() + " "); }
        public String getUserAgentString() { return agent(); }
        public void setUserAgentString(String s) { agent = s == null || s.isEmpty() ? null : s; page.agent(); }
        public boolean getJavaScriptEnabled() { return js; }
        public void setJavaScriptEnabled(boolean b) { if (js != b) { js = b; page.scripts(b); } }
        public boolean getDomStorageEnabled() { return dom; } public void setDomStorageEnabled(boolean b) { dom = b; }
        public boolean getDatabaseEnabled() { return data; } public void setDatabaseEnabled(boolean b) { data = b; }
        public boolean getUseWideViewPort() { return wide; } public void setUseWideViewPort(boolean b) { if (wide != b) { wide = b; page.wide(); } }
        int letters(int n) { return Math.max(1, n * zoom / 100); }
        public boolean getLoadWithOverviewMode() { return over; } public void setLoadWithOverviewMode(boolean b) { over = b; }
        public boolean supportZoom() { return zooms; } public void setSupportZoom(boolean b) { zooms = b; }
        public boolean getBuiltInZoomControls() { return built; } public void setBuiltInZoomControls(boolean b) { built = b; }
        public boolean getDisplayZoomControls() { return shows; } public void setDisplayZoomControls(boolean b) { shows = b; }
        public boolean getAllowFileAccess() { return files; } public void setAllowFileAccess(boolean b) { files = b; }
        public boolean getAllowContentAccess() { return content; } public void setAllowContentAccess(boolean b) { content = b; }
        public boolean getAllowFileAccessFromFileURLs() { return fromfile; } public void setAllowFileAccessFromFileURLs(boolean b) { fromfile = b; }
        public boolean getAllowUniversalAccessFromFileURLs() { return all; } public void setAllowUniversalAccessFromFileURLs(boolean b) { all = b; }
        public boolean getJavaScriptCanOpenWindowsAutomatically() { return open; } public void setJavaScriptCanOpenWindowsAutomatically(boolean b) { open = b; }
        public boolean supportMultipleWindows() { return many; } public void setSupportMultipleWindows(boolean b) { many = b; }
        public boolean getLoadsImagesAutomatically() { return images; } public void setLoadsImagesAutomatically(boolean b) { images = b; }
        public boolean getBlockNetworkImage() { return noimg; } public void setBlockNetworkImage(boolean b) { noimg = b; }
        public boolean getBlockNetworkLoads() { return noload; } public void setBlockNetworkLoads(boolean b) { noload = b; }
        public boolean getMediaPlaybackRequiresUserGesture() { return hand; } public void setMediaPlaybackRequiresUserGesture(boolean b) { hand = b; }
        public boolean getSaveFormData() { return form; } public void setSaveFormData(boolean b) { form = b; }
        public boolean getOffscreenPreRaster() { return off; } public void setOffscreenPreRaster(boolean b) { off = b; }
        public int getCacheMode() { return cache; } public void setCacheMode(int m) { cache = m; }
        public int getMixedContentMode() { return mixed; } public void setMixedContentMode(int m) { mixed = m; }
        public int getTextZoom() { return zoom; } public void setTextZoom(int z) { zoom = z; page.fonts(); }
        public int getDefaultFontSize() { return font; } public void setDefaultFontSize(int f) { font = f; page.fonts(); }
        public int getDefaultFixedFontSize() { return fixed; } public void setDefaultFixedFontSize(int f) { fixed = f; page.fonts(); }
        public int getMinimumFontSize() { return least; } public void setMinimumFontSize(int f) { least = f; }
        public int getMinimumLogicalFontSize() { return least; }
        public String getDefaultTextEncodingName() { return "UTF-8"; }
        public String getStandardFontFamily() { return "sans-serif"; } public String getSansSerifFontFamily() { return "sans-serif"; } public String getSerifFontFamily() { return "serif"; } public String getFixedFontFamily() { return "monospace"; } public String getCursiveFontFamily() { return "cursive"; } public String getFantasyFontFamily() { return "fantasy"; }
        public WebSettings.LayoutAlgorithm getLayoutAlgorithm() { return WebSettings.LayoutAlgorithm.NARROW_COLUMNS; }
        public WebSettings.PluginState getPluginState() { return WebSettings.PluginState.OFF; }
        public WebSettings.RenderPriority getRenderPriority() { return null; }
        public WebSettings.ZoomDensity getDefaultZoom() { return WebSettings.ZoomDensity.MEDIUM; }
    }
}
