package tinydroid;

import java.util.HashMap;

/**
 * What we keep for the objects of a media class of the framework, by the number in their field mNativeContext. An app that forgets to
 * release one loses it with the collector, as on a phone: so nothing that is kept here may hold the object itself, and its finalizer
 * still finds what belongs to it (a WeakHashMap has forgotten that by then).
 */
final class Peers<T> {
    private static final sun.misc.Unsafe mem = sun.misc.Unsafe.getUnsafe();
    private static long last;
    private final HashMap<Long, T> all = new HashMap<>();
    private final long at;
    Peers(Class<?> c) { try { at = mem.objectFieldOffset(c.getDeclaredField("mNativeContext")); } catch (NoSuchFieldException e) { throw new RuntimeException(e); } }
    T get(Object o, String gone) { synchronized (all) { T t = all.get(mem.getLong(o, at)); if (t == null) throw new IllegalStateException(gone); return t; } }
    void put(Object o, T t) { synchronized (Peers.class) { last++; synchronized (all) { all.remove(mem.getLong(o, at)); all.put(last, t); mem.putLong(o, at, last); } } }
    T remove(Object o) { synchronized (all) { T t = all.remove(mem.getLong(o, at)); mem.putLong(o, at, 0); return t; } }
}
