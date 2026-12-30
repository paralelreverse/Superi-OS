package tinydroid;

import com.google.android.gles_jni.EGLImpl;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import javax.microedition.khronos.egl.EGL10;
import javax.microedition.khronos.egl.EGLConfig;
import javax.microedition.khronos.egl.EGLContext;
import javax.microedition.khronos.egl.EGLDisplay;
import javax.microedition.khronos.egl.EGLSurface;

/** The older EGL interface, which GLSurfaceView uses: other objects, the same functions as in Egl. */
public final class Egl10 {
    private static EGLConfig[] configs;
    private static Field ctx, surf, conf;
    private static synchronized EGLConfig config(int id) {
        if (configs == null) configs = new EGLConfig[32];
        if (configs[id] == null) try { Constructor<?> k = Class.forName("com.google.android.gles_jni.EGLConfigImpl").getDeclaredConstructor(long.class); k.setAccessible(true); configs[id] = (EGLConfig) k.newInstance((long) id); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
        return configs[id];
    }
    private static long id(Object o, Field f) { try { return o == null ? 0 : f.getLong(o); } catch (IllegalAccessException e) { throw new RuntimeException(e); } }
    private static Field field(String c, String n) { /* (not initialised by this: another thread may be at it, and wait for the class that asks here) */ try { Field f = Class.forName("com.google.android.gles_jni." + c, false, null).getDeclaredField(n); f.setAccessible(true); return f; } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
    static void _nativeClassInit() { ctx = field("EGLContextImpl", "mEGLContext"); surf = field("EGLSurfaceImpl", "mEGLSurface"); conf = field("EGLConfigImpl", "mEGLConfig"); }
    private static boolean give(int[] ids, EGLConfig[] c, int n, int[] num) {
        int k = ids.length;
        if (c != null) { k = Math.min(k, n); for (int i = 0; i < k; i++) c[i] = config(ids[i]); }
        if (num != null) num[0] = k;
        return true;
    }
    static int getInitCount(EGLDisplay d) { return 1; }
    static int eglGetError(EGLImpl e) { return Egl.error(); }
    static long _eglGetDisplay(EGLImpl e, Object id) { return 1; }
    static boolean eglInitialize(EGLImpl e, EGLDisplay d, int[] v) { if (v != null && v.length > 1) { v[0] = 1; v[1] = 4; } return true; }
    static boolean eglTerminate(EGLImpl e, EGLDisplay d) { return true; }
    static String eglQueryString(EGLImpl e, EGLDisplay d, int name) { return Egl.eglQueryString(null, name); }
    static boolean eglChooseConfig(EGLImpl e, EGLDisplay d, int[] want, EGLConfig[] c, int n, int[] num) { return give(Egl.choose(want, 0), c, n, num); }
    static boolean eglGetConfigs(EGLImpl e, EGLDisplay d, EGLConfig[] c, int n, int[] num) { return give(Egl.choose(null, 0), c, n, num); }
    static boolean eglGetConfigAttrib(EGLImpl e, EGLDisplay d, EGLConfig c, int a, int[] v) { int x = Egl.config((int) id(c, conf), a); if (x == Egl.NONE) return false; v[0] = x; return true; }
    static long _eglCreateContext(EGLImpl e, EGLDisplay d, EGLConfig c, EGLContext share, int[] a) { return Egl.context(id(share, ctx), Egl.size(a, 0, 0x3098, 1)); }
    static boolean eglDestroyContext(EGLImpl e, EGLDisplay d, EGLContext c) { return Egl.destroyContext(id(c, ctx)); }
    static long _eglCreateWindowSurface(EGLImpl e, EGLDisplay d, EGLConfig c, Object w, int[] a) { return Egl.window((int) id(c, conf), w); }
    static long _eglCreateWindowSurfaceTexture(EGLImpl e, EGLDisplay d, EGLConfig c, Object w, int[] a) { return Egl.window((int) id(c, conf), w); }
    static long _eglCreatePbufferSurface(EGLImpl e, EGLDisplay d, EGLConfig c, int[] a) { return Egl.pbuffer((int) id(c, conf), Egl.size(a, 0, EGL10.EGL_WIDTH, 1), Egl.size(a, 0, EGL10.EGL_HEIGHT, 1)); }
    static void _eglCreatePixmapSurface(EGLImpl e, EGLSurface s, EGLDisplay d, EGLConfig c, Object p, int[] a) { Egl.fail(EGL10.EGL_BAD_MATCH); }
    static boolean eglCopyBuffers(EGLImpl e, EGLDisplay d, EGLSurface s, Object p) { Egl.fail(EGL10.EGL_BAD_MATCH); return false; }
    static boolean eglDestroySurface(EGLImpl e, EGLDisplay d, EGLSurface s) { return Egl.destroySurface(id(s, surf)); }
    static boolean eglMakeCurrent(EGLImpl e, EGLDisplay d, EGLSurface draw, EGLSurface read, EGLContext c) { return Egl.make(id(draw, surf), id(read, surf), id(c, ctx)); }
    static boolean eglSwapBuffers(EGLImpl e, EGLDisplay d, EGLSurface s) { return Egl.swap(id(s, surf)); }
    static long _eglGetCurrentContext(EGLImpl e) { return Egl.current(0); }
    static long _eglGetCurrentDisplay(EGLImpl e) { return Egl.current(0) == 0 ? 0 : 1; }
    static long _eglGetCurrentSurface(EGLImpl e, int which) { return Egl.current(which == EGL10.EGL_READ ? 2 : 1); }
    static boolean eglQueryContext(EGLImpl e, EGLDisplay d, EGLContext c, int a, int[] v) { int x = Egl.version(id(c, ctx)); if (x == 0) { Egl.fail(EGL10.EGL_BAD_CONTEXT); return false; } v[0] = a == 0x3098 ? x : 1; return true; }
    static boolean eglQuerySurface(EGLImpl e, EGLDisplay d, EGLSurface s, int a, int[] v) { int x = Egl.query(id(s, surf), a); if (x == Egl.NONE) return false; v[0] = x; return true; }
    static boolean eglReleaseThread(EGLImpl e) { return Egl.make(0, 0, 0); }
    static boolean eglWaitGL(EGLImpl e) { return true; }
    static boolean eglWaitNative(EGLImpl e, int w, Object b) { return true; }
}
