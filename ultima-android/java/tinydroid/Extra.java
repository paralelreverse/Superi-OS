package tinydroid;

import android.app.SearchableInfo;
import android.content.*;
import android.content.pm.*;
import android.os.*;
import android.os.health.*;
import android.telephony.CarrierConfigManager;

/** More small services. */
final class Extra {
    /** Nobody counts what an app uses. The battery is not being charged, so nobody can say when it will be full. */
    public abstract static class Stats extends com.android.internal.app.IBatteryStats.Stub {
        public HealthStatsParceler takeUidSnapshot(int uid) { return new HealthStatsParceler(new HealthStatsWriter(UidHealthStats.CONSTANTS)); }
        public HealthStatsParceler[] takeUidSnapshots(int[] uids) { HealthStatsParceler[] r = new HealthStatsParceler[uids.length]; for (int i = 0; i < r.length; i++) r[i] = takeUidSnapshot(uids[i]); return r; }
        public long computeChargeTimeRemaining() { return -1; }
    }
    /** What an operator wants to have different: none does, so all is as Android begins with it. Apps look up single values at once, so there is always something to look in, if only an empty one. */
    public abstract static class Carrier extends com.android.internal.telephony.ICarrierConfigLoader.Stub {
        public PersistableBundle getConfigForSubId(int sub, String pkg) { return getConfigForSubIdWithFeature(sub, pkg, null); }
        public PersistableBundle getConfigForSubIdWithFeature(int sub, String pkg, String feat) { return Pm.get().perm(android.Manifest.permission.READ_PHONE_STATE, pkg) == 0 ? CarrierConfigManager.getDefaultConfig() : new PersistableBundle(); }
    }
    /**
     * Which activity takes what somebody types into a search box: the one that has the box, or the one that it, or the whole app, names for that. Without an answer Enter does nothing
     * there, and nothing is suggested.
     */
    public abstract static class Search extends android.app.ISearchManager.Stub {
        /** What an activity says about the searches that it takes. As on a phone its filter has to say so, too. */
        private static SearchableInfo of(ComponentName c) {
            for (String a : new String[] { Intent.ACTION_SEARCH, Intent.ACTION_WEB_SEARCH }) for (ResolveInfo r : Pm.get().activities(new Intent(a).setPackage(c.getPackageName()), null, PackageManager.GET_META_DATA))
                if (c.getClassName().equals(r.activityInfo.name)) return SearchableInfo.getActivityMetaData(Boot.thread.getSystemContext(), r.activityInfo, 0);
            return null;
        }
        private static String named(PackageItemInfo i) { return i.metaData == null ? null : i.metaData.getString("android.app.default_searchable"); }
        public SearchableInfo getSearchableInfo(ComponentName c) {
            SearchableInfo s = of(c);
            ActivityInfo a = s != null ? null : Pm.get().getActivityInfo(c, PackageManager.GET_META_DATA, 0);
            if (a == null) return s;
            String n = named(a), p = c.getPackageName();
            if (n == null) n = named(a.applicationInfo);
            return n == null || n.isEmpty() || n.equals("*") ? null : of(new ComponentName(p, n.startsWith(".") ? p + n : n));
        }
    }
}
