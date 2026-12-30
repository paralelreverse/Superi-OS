// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.net.*;
import android.os.*;
import com.android.internal.net.VpnConfig;
import java.io.*;

/**
 * VpnService: who may make a network of its own was asked for that once (Ask), and gets one. Only one app runs at a time, and what an app for VPN sends to its server does not go
 * through its own network. So nothing ever comes out of it, and what the app puts in reaches nobody.
 */
final class Vpn {
    private static final File FILE = new File("/data/system/vpn");
    static final String ASK = "com.android.vpndialogs.ConfirmDialog";
    static final Network N = new Network(101);
    private static VpnConfig now;
    /** The app that somebody has said yes to: there is one at most, as on a phone */
    static String holder() { try { return FILE.exists() ? Apps.read(FILE).trim() : null; } catch (IOException e) { return null; } }
    static boolean held() { return Pm.get().app != null && Pm.get().app.packageName.equals(holder()); }
    static void give(String pkg) { Apps.write(FILE, pkg.getBytes()); }
    /** The end for the app; blocking or not */
    private static native FileDescriptor open(boolean blocking);
    /** Does anybody still have such an end? Many apps hand it to native code, which closes it. */
    private static native boolean there();

    static synchronized ParcelFileDescriptor establish(VpnConfig c) {
        if (!held() || c == null) return null;
        if (c.addresses == null || c.addresses.isEmpty()) throw new IllegalArgumentException("Cannot set address");
        c.interfaze = "tun0"; c.user = Pm.get().app.packageName; c.startTime = SystemClock.elapsedRealtime();
        now = c;
        return new ParcelFileDescriptor(open(c.blocking));
    }
    /** What is there now: it is over when the app has closed its end */
    static synchronized VpnConfig config() { if (now != null && !there()) now = null; return now; }
    static LinkProperties link() {
        LinkProperties p = new LinkProperties(); VpnConfig c = config();
        if (c == null) return p;
        p.setInterfaceName(c.interfaze); p.setMtu(c.mtu);
        for (LinkAddress a : c.addresses) p.addLinkAddress(a);
        if (c.routes != null) for (RouteInfo r : c.routes) p.addRoute(new RouteInfo(r.getDestination(), r.getGateway(), c.interfaze, r.getType()));
        if (c.dnsServers != null) for (String s : c.dnsServers) p.addDnsServer(InetAddresses.parseNumericAddress(s));
        return p;
    }
    static NetworkCapabilities caps() { NetworkCapabilities c = Misc.Net.caps(); c.addTransportType(NetworkCapabilities.TRANSPORT_VPN); c.removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN); return c; }
}
