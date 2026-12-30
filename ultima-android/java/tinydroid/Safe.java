// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.Context;
import android.security.net.config.*;
import java.lang.reflect.*;
import java.security.*;
import sun.security.jca.*;

/**
 * The network rules of an app come with a provider of their own, "AndroidNSSP", and a phone puts it in front of all others before the app runs. There zygote has the
 * others already; here all of them would be made for that at each start, a third of the Java work of a small app, and many never ask. So the provider waits: whoever
 * asks first, for a hash or a connection, finds it in its place.
 */
public class Safe {
    /** The app has rules; the list of providers is there */
    private static boolean rules, made;

    /** instead of NetworkSecurityConfigProvider.install */
    public static void install(Context c) {
        ApplicationConfig config = new ApplicationConfig(new ManifestConfigSource(c));
        ApplicationConfig.setDefaultInstance(config);
        boolean now;
        synchronized (Safe.class) { now = made; rules = true; }
        if (now) { int at = Security.insertProviderAt(new NetworkSecurityConfigProvider(), 1); if (at != 1) throw new RuntimeException("Failed to install provider as highest priority provider. Provider was installed at position " + at); }
        libcore.net.NetworkSecurityPolicy.setInstance(new ConfigNetworkSecurityPolicy(config));
    }

    /** instead of NetworkSecurityConfigProvider.handleNewApplication, which reads all rules of this one and of the one before, to say in the log if they differ. A process has one app here. */
    public static void handleNewApplication(Context c) { ApplicationConfig.setDefaultInstance(new ApplicationConfig(new ManifestConfigSource(c))); }

    /** The list of providers is made (`Keys.providers`): with that of the rules in front, if there are any. */
    static Object first(Object l) throws Exception {
        synchronized (Safe.class) { made = true; if (!rules) return l; }
        Field f = ProviderList.class.getDeclaredField("configs");
        f.setAccessible(true);
        Class<?> type = f.getType().getComponentType();
        Object old = f.get(l);
        int n = Array.getLength(old);
        Object v = Array.newInstance(type, n + 1);
        System.arraycopy(old, 0, v, 1, n);
        // (none of the others is made for this: that happens when the list comes to it)
        Constructor<?> one = type.getDeclaredConstructor(Provider.class);
        one.setAccessible(true);
        Array.set(v, 0, one.newInstance(new NetworkSecurityConfigProvider()));
        Constructor<ProviderList> with = ProviderList.class.getDeclaredConstructor(f.getType(), boolean.class);
        with.setAccessible(true);
        return with.newInstance(v, false);
    }
}
