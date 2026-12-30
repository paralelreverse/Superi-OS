package tinydroid;

import android.appwidget.*;
import android.content.*;
import android.content.pm.*;
import android.content.res.*;
import android.util.*;
import com.android.internal.R;
import com.android.internal.appwidget.IAppWidgetService;
import java.util.ArrayList;

/**
 * Widgets for the home screen. This one has no place for them, but apps look at their own: which ones there are and how large, to show them or to offer them. Nobody has put one
 * anywhere, so none of them has a number.
 */
public abstract class Widgets extends IAppWidgetService.Stub {
    public int[] getAppWidgetIds(ComponentName p) { return new int[0]; }
    public int[] getAppWidgetIdsForHost(String pkg, int host) { return new int[0]; }
    public ParceledListSlice getInstalledProvidersForProfile(int category, int profile, String pkg) {
        ArrayList<AppWidgetProviderInfo> l = new ArrayList<>(); PackageParser.Package me = Pm.get().app;
        if (me != null && (pkg == null || pkg.equals(me.packageName))) for (ResolveInfo r : Boot.thread.getApplication().getPackageManager().queryBroadcastReceivers(new Intent(AppWidgetManager.ACTION_APPWIDGET_UPDATE).setPackage(me.packageName), PackageManager.GET_META_DATA)) {
            AppWidgetProviderInfo i = read(r.activityInfo);
            if (i != null && (i.widgetCategory & category) != 0) l.add(i);
        }
        return new ParceledListSlice<>(l);
    }
    private static AppWidgetProviderInfo read(ActivityInfo a) {
        PackageManager pm = Boot.thread.getApplication().getPackageManager();
        try (XmlResourceParser p = a.loadXmlMetaData(pm, AppWidgetManager.META_DATA_APPWIDGET_PROVIDER)) {
            if (p == null) return null;
            for (int t = p.next(); t != XmlResourceParser.START_TAG; t = p.next()) if (t == XmlResourceParser.END_DOCUMENT) return null;
            if (!"appwidget-provider".equals(p.getName())) return null;
            AppWidgetProviderInfo i = new AppWidgetProviderInfo(); i.provider = new ComponentName(a.packageName, a.name); i.providerInfo = a;
            TypedArray s = pm.getResourcesForApplication(a.applicationInfo).obtainAttributes(Xml.asAttributeSet(p), R.styleable.AppWidgetProviderInfo);
            TypedValue v;
            // sizes stay as they are written: whoever asks gets them in the pixels of his screen
            i.minWidth = (v = s.peekValue(R.styleable.AppWidgetProviderInfo_minWidth)) == null ? 0 : v.data; i.minHeight = (v = s.peekValue(R.styleable.AppWidgetProviderInfo_minHeight)) == null ? 0 : v.data;
            i.minResizeWidth = (v = s.peekValue(R.styleable.AppWidgetProviderInfo_minResizeWidth)) == null ? i.minWidth : v.data; i.minResizeHeight = (v = s.peekValue(R.styleable.AppWidgetProviderInfo_minResizeHeight)) == null ? i.minHeight : v.data;
            i.updatePeriodMillis = s.getInt(R.styleable.AppWidgetProviderInfo_updatePeriodMillis, 0);
            i.initialLayout = s.getResourceId(R.styleable.AppWidgetProviderInfo_initialLayout, 0); i.initialKeyguardLayout = s.getResourceId(R.styleable.AppWidgetProviderInfo_initialKeyguardLayout, 0);
            String c = s.getString(R.styleable.AppWidgetProviderInfo_configure); if (c != null) i.configure = new ComponentName(a.packageName, c);
            i.label = a.loadLabel(pm).toString(); i.icon = a.getIconResource(); i.previewImage = s.getResourceId(R.styleable.AppWidgetProviderInfo_previewImage, 0);
            i.autoAdvanceViewId = s.getResourceId(R.styleable.AppWidgetProviderInfo_autoAdvanceViewId, -1); i.resizeMode = s.getInt(R.styleable.AppWidgetProviderInfo_resizeMode, 0);
            i.widgetCategory = s.getInt(R.styleable.AppWidgetProviderInfo_widgetCategory, AppWidgetProviderInfo.WIDGET_CATEGORY_HOME_SCREEN); i.widgetFeatures = s.getInt(R.styleable.AppWidgetProviderInfo_widgetFeatures, 0);
            s.recycle();
            return i;
        } catch (java.io.IOException | org.xmlpull.v1.XmlPullParserException | PackageManager.NameNotFoundException | RuntimeException e) { Log.w("tinydroid", "widget " + a.name, e); return null; }
    }
}
