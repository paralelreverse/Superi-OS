package tinydroid;

import android.graphics.Bitmap;
import android.net.*;
import android.net.nsd.INsdManager;
import android.net.nsd.NsdManager;
import android.net.wifi.*;
import android.os.*;
import android.telephony.*;
import com.android.internal.util.AsyncChannel;
import java.util.*;

/** The parts of a phone that reach out: Wi-Fi, the SIM card, how much went over the network, who else is there. */
final class Radio {
    /** As in core/src/fw/bits.rs. The computer is the router. */
    static final String IP = "10.0.2.16", GATE = "10.0.2.2";
    private static int number(String ip) { int n = 0, k = 0; for (String s : ip.split("\\.")) n |= Integer.parseInt(s) << 8 * k++; return n; }
    /** Who the computer asks for names, with commas between them. Sockets of apps are sockets of the computer, so they reach them too. */
    private static native String servers();
    static List<java.net.InetAddress> names() {
        ArrayList<java.net.InetAddress> l = new ArrayList<>();
        for (String s : servers().split(",")) if (!s.isEmpty()) l.add(InetAddresses.parseNumericAddress(s));
        return l;
    }
    static LinkProperties link() {
        LinkProperties l = new LinkProperties();
        l.setInterfaceName("wlan0");
        if (!Misc.online()) return l;
        l.addLinkAddress(new LinkAddress(IP + "/24"));
        l.addRoute(new RouteInfo(new IpPrefix(IP + "/24"), null, "wlan0"));
        l.addRoute(new RouteInfo(new IpPrefix("0.0.0.0/0"), InetAddresses.parseNumericAddress(GATE), "wlan0"));
        l.setDnsServers(names());
        return l;
    }

    public abstract static class Wifi extends IWifiManager.Stub {
        public int getWifiEnabledState() { return WifiManager.WIFI_STATE_ENABLED; }
        /** A good connection that has no name: Android tells it only to apps that may know the place. */
        public WifiInfo getConnectionInfo(String pkg, String feat) {
            WifiInfo i = new WifiInfo();
            if (!Misc.online()) return i;
            i.setBSSID(WifiInfo.DEFAULT_MAC_ADDRESS); i.setInetAddress(InetAddresses.parseNumericAddress(IP)); i.setSupplicantState(SupplicantState.COMPLETED);
            i.setRssi(-50); i.setFrequency(5180); i.setWifiStandard(ScanResult.WIFI_STANDARD_11AC);
            i.setLinkSpeed(433); i.setTxLinkSpeedMbps(433); i.setRxLinkSpeedMbps(433); i.setMaxSupportedTxLinkSpeedMbps(433); i.setMaxSupportedRxLinkSpeedMbps(433);
            return i;
        }
        public int calculateSignalLevel(int rssi) { int n = 0; for (int x : new int[] { -88, -77, -66, -55 }) if (rssi >= x) n++; return n; }
        public DhcpInfo getDhcpInfo() {
            DhcpInfo d = new DhcpInfo();
            if (!Misc.online()) return d;
            d.ipAddress = number(IP); d.gateway = d.serverAddress = number(GATE); d.netmask = number("255.255.255.0"); d.leaseDuration = 86400;
            for (java.net.InetAddress a : names()) if (a instanceof java.net.Inet4Address) { if (d.dns1 == 0) d.dns1 = number(a.getHostAddress()); else if (d.dns2 == 0) d.dns2 = number(a.getHostAddress()); }
            return d;
        }
        public boolean is5GHzBandSupported() { return true; }
        /** Nobody can connect to this device. */
        public int startLocalOnlyHotspot(ILocalOnlyHotspotCallback cb, String pkg, String feat, SoftApConfiguration c) { return WifiManager.LocalOnlyHotspotCallback.ERROR_GENERIC; }
    }

    /** The SIM card of the option --sim: a country, and neither number nor operator. */
    public abstract static class Card extends com.android.internal.telephony.ISub.Stub {
        static boolean in() { return "READY".equals(SystemProperties.get("gsm.sim.state")); }
        private static int id() { return in() ? 1 : SubscriptionManager.INVALID_SUBSCRIPTION_ID; }
        private static List<SubscriptionInfo> all(String pkg) {
            ArrayList<SubscriptionInfo> l = new ArrayList<>();
            if (!in() || Pm.get().perm(android.Manifest.permission.READ_PHONE_STATE, pkg) != 0) return l;
            String n = SystemProperties.get("gsm.sim.operator.numeric"), who = SystemProperties.get("gsm.sim.operator.alpha");
            l.add(new SubscriptionInfo(1, "", 0, who, who, SubscriptionManager.NAME_SOURCE_CARRIER, 0xFF00796B, "", 0, Bitmap.createBitmap(48, 48, Bitmap.Config.ALPHA_8), n.substring(0, 3), n.substring(3), SystemProperties.get("gsm.sim.operator.iso-country"), false, null, ""));
            return l;
        }
        public int getSimStateForSlotIndex(int s) { return s != 0 ? TelephonyManager.SIM_STATE_UNKNOWN : in() ? TelephonyManager.SIM_STATE_LOADED : TelephonyManager.SIM_STATE_ABSENT; }
        public int getDefaultSubId() { return id(); }
        public int getDefaultDataSubId() { return id(); }
        public int getDefaultSmsSubId() { return id(); }
        public int getDefaultVoiceSubId() { return id(); }
        public int getActiveDataSubscriptionId() { return id(); }
        public int getPreferredDataSubscriptionId() { return SubscriptionManager.DEFAULT_SUBSCRIPTION_ID; }
        public int getEnabledSubscriptionId(int slot) { return slot == 0 ? id() : SubscriptionManager.INVALID_SUBSCRIPTION_ID; }
        public int getSlotIndex(int sub) { return in() && sub == 1 ? 0 : SubscriptionManager.INVALID_SIM_SLOT_INDEX; }
        /** There is one phone, whether or not there is a card in it. */
        public int getPhoneId(int sub) { return 0; }
        public int[] getSubId(int slot) { return slot == 0 && in() ? new int[] { 1 } : null; }
        public int[] getActiveSubIdList(boolean seen) { return in() ? new int[] { 1 } : new int[0]; }
        public boolean isActiveSubId(int sub, String pkg, String feat) { return in() && sub == 1; }
        public boolean isSubscriptionEnabled(int sub) { return in() && sub == 1; }
        public int getActiveSubInfoCount(String pkg, String feat) { return all(pkg).size(); }
        public int getActiveSubInfoCountMax() { return 1; }
        public int getAllSubInfoCount(String pkg, String feat) { return all(pkg).size(); }
        public List<SubscriptionInfo> getActiveSubscriptionInfoList(String pkg, String feat) { return all(pkg); }
        public List<SubscriptionInfo> getAllSubInfoList(String pkg, String feat) { return all(pkg); }
        public SubscriptionInfo getActiveSubscriptionInfo(int sub, String pkg, String feat) { for (SubscriptionInfo i : all(pkg)) if (i.getSubscriptionId() == sub) return i; return null; }
        public SubscriptionInfo getActiveSubscriptionInfoForSimSlotIndex(int slot, String pkg, String feat) { for (SubscriptionInfo i : all(pkg)) if (i.getSimSlotIndex() == slot) return i; return null; }
    }

    /** What this app has sent and received since it started. */
    public abstract static class Traffic extends INetworkStatsService.Stub {
        /** Bytes received, packets received, bytes sent, packets sent */
        private static long of(int type) { return type < 0 || type > 3 ? TrafficStats.UNSUPPORTED : Sys.traffic()[type]; }
        public long getTotalStats(int type) { return of(type); }
        public long getUidStats(int uid, int type) { return uid == Pm.UID ? of(type) : TrafficStats.UNSUPPORTED; }
        public long getIfaceStats(String iface, int type) { return "wlan0".equals(iface) ? of(type) : 0; }
        public INetworkStatsSession openSession() { return Sys.implement(Look.class); }
        public INetworkStatsSession openSessionForUsageStats(int flags, String pkg) { return openSession(); }
        public DataUsageRequest registerUsageCallback(String pkg, DataUsageRequest r, Messenger m, IBinder b) { return new DataUsageRequest(1, r.template, r.thresholdInBytes); }

        abstract static class Look extends INetworkStatsSession.Stub {
            private static NetworkStats stats(NetworkTemplate t, long from, long to) {
                NetworkStats s = new NetworkStats(to - from, 1);
                long[] n = Sys.traffic();
                int rule = t == null ? 0 : t.getMatchRule();
                if (rule == NetworkTemplate.MATCH_WIFI || rule == NetworkTemplate.MATCH_WIFI_WILDCARD)
                    s.insertEntry(new NetworkStats.Entry(null, Pm.UID, NetworkStats.SET_DEFAULT, NetworkStats.TAG_NONE, n[0], n[1], n[2], n[3], 0));
                return s;
            }
            private static NetworkStatsHistory history(NetworkTemplate t, long from, long to) {
                NetworkStatsHistory h = new NetworkStatsHistory(android.text.format.DateUtils.HOUR_IN_MILLIS);
                NetworkStats s = stats(t, from, to);
                if (s.size() > 0 && to > from) h.recordData(Math.max(from, to - 3600000), to, s.getValues(0, null));
                return h;
            }
            public NetworkStats getDeviceSummaryForNetwork(NetworkTemplate t, long from, long to) { return stats(t, from, to); }
            public NetworkStats getSummaryForNetwork(NetworkTemplate t, long from, long to) { return stats(t, from, to); }
            public NetworkStats getSummaryForAllUid(NetworkTemplate t, long from, long to, boolean tags) { return stats(t, from, to); }
            public NetworkStatsHistory getHistoryForNetwork(NetworkTemplate t, int fields) { long now = System.currentTimeMillis(); return history(t, now - 3600000, now); }
            public NetworkStatsHistory getHistoryForUid(NetworkTemplate t, int uid, int set, int tag, int fields) { long now = System.currentTimeMillis(); return history(uid == Pm.UID ? t : null, now - 3600000, now); }
            public NetworkStatsHistory getHistoryIntervalForUid(NetworkTemplate t, int uid, int set, int tag, int fields, long from, long to) { return history(uid == Pm.UID ? t : null, from, Math.min(to, System.currentTimeMillis())); }
            public int[] getRelevantUids() { return new int[] { Pm.UID }; }
        }
    }

    /** Services in the same network: an app may announce its own and look for others, and finds none. */
    public abstract static class Near extends INsdManager.Stub {
        /** Answers right here: who asks waits for the answer, maybe on the only thread there is. */
        private static class Desk extends IMessenger.Stub {
            public void send(Message q) {
                Message r = Message.obtain();
                r.arg2 = q.arg2; r.obj = q.obj;
                switch (q.what) {
                    case AsyncChannel.CMD_CHANNEL_FULL_CONNECTION: r.what = AsyncChannel.CMD_CHANNEL_FULLY_CONNECTED; break;
                    case NsdManager.DISCOVER_SERVICES: r.what = NsdManager.DISCOVER_SERVICES_STARTED; break;
                    case NsdManager.STOP_DISCOVERY: r.what = NsdManager.STOP_DISCOVERY_SUCCEEDED; break;
                    case NsdManager.REGISTER_SERVICE: r.what = NsdManager.REGISTER_SERVICE_SUCCEEDED; break;
                    case NsdManager.UNREGISTER_SERVICE: r.what = NsdManager.UNREGISTER_SERVICE_SUCCEEDED; break;
                    case NsdManager.RESOLVE_SERVICE: r.what = NsdManager.RESOLVE_SERVICE_FAILED; r.arg1 = NsdManager.FAILURE_INTERNAL_ERROR; break;
                    default: return;
                }
                try { if (q.replyTo != null) q.replyTo.send(r); } catch (RemoteException e) { }
            }
        }
        private final Messenger m = new Messenger(new Desk());
        public Messenger getMessenger() { return m; }
    }

    /** The network cannot be shared from here. */
    public abstract static class Tether extends ITetheringConnector.Stub {
        public void registerTetheringEventCallback(ITetheringEventCallback c, String pkg) throws RemoteException {
            String[] none = new String[0];
            TetheringCallbackStartedParcel p = new TetheringCallbackStartedParcel();
            p.tetheredClients = new ArrayList<>();
            p.config = new TetheringConfigurationParcel(); p.config.subId = -1;
            p.config.tetherableUsbRegexs = p.config.tetherableWifiRegexs = p.config.tetherableBluetoothRegexs = p.config.legacyDhcpRanges = p.config.defaultIPv4DNS = p.config.provisioningApp = none; p.config.preferredUpstreamIfaceTypes = new int[0];
            p.states = new TetherStatesParcel(); p.states.availableList = p.states.tetheredList = p.states.localOnlyList = p.states.erroredIfaceList = none; p.states.lastErrorList = new int[0];
            c.onCallbackStarted(p);
        }
        private static void no(IIntResultListener l) throws RemoteException { l.onResult(TetheringManager.TETHER_ERROR_UNSUPPORTED); }
        public void isTetheringSupported(String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void tether(String i, String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void untether(String i, String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void setUsbTethering(boolean on, String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void startTethering(TetheringRequestParcel r, String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void stopTethering(int type, String pkg, IIntResultListener l) throws RemoteException { no(l); }
        public void stopAllTethering(String pkg, IIntResultListener l) throws RemoteException { no(l); }
    }
}
