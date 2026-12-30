package tinydroid;

import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLObjectHandle;
import android.opengl.EGLSurface;
import android.opengl.EGLSync;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;

/**
 * EGL14. The work is done in core/src/fw/gl.rs, where native code comes in, too; here are the objects that Java has for it.
 */
public final class Egl {
    static final int NONE = Integer.MIN_VALUE;
    private static EGLConfig[] configs;
    private static EGLDisplay display;

    // error of this thread; fail(e) sets it
    static native int error();
    static native void fail(int e);
    /** Numbers of the configurations that have what is wanted, the best one first */
    static native int[] choose(int[] want, int off);
    // natives are found by their name alone, so no other method may have one of these names
    /** NONE: there is no such attribute */
    static native int config(int id, int attribute);
    static native long context(long share, int version);
    static native boolean destroyContext(long c);
    static native long window(int config, Object surface);
    static native long pbuffer(int config, int w, int h);
    static native boolean destroySurface(long s);
    static native boolean make(long draw, long read, long context);
    static native boolean swap(long s);
    /** The moment that belongs to the next picture (nanoseconds) */
    static native boolean moment(long s, long t);
    static native int query(long s, int attribute);
    static native boolean attrib(long s, int attribute, int value);
    /** 0 context, 1 where it draws, 2 where it reads */
    static native long current(int what);
    static native int version(long c);

    private static <T extends EGLObjectHandle> T wrap(Class<T> c, long h) {
        try { Constructor<T> k = c.getDeclaredConstructor(long.class); k.setAccessible(true); return k.newInstance(h); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    private static void set(String f, Object v) { try { Field x = EGL14.class.getField(f); x.setAccessible(true); x.set(null, v); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
    static void _nativeClassInit() {
        set("EGL_NO_CONTEXT", wrap(EGLContext.class, 0)); set("EGL_NO_DISPLAY", wrap(EGLDisplay.class, 0)); set("EGL_NO_SURFACE", wrap(EGLSurface.class, 0));
        display = wrap(EGLDisplay.class, 1);
    }
    private static synchronized EGLConfig numbered(int id) {
        if (configs == null) configs = new EGLConfig[32];
        if (configs[id] == null) configs[id] = wrap(EGLConfig.class, id);
        return configs[id];
    }
    private static long id(EGLObjectHandle h) { return h == null ? 0 : h.getNativeHandle(); }
    static int size(int[] a, int off, int key, int none) { for (int i = off; a != null && i + 1 < a.length && a[i] != EGL14.EGL_NONE; i += 2) if (a[i] == key) return a[i + 1]; return none; }
    private static boolean give(int[] ids, EGLConfig[] c, int off, int n, int[] num, int noff) {
        int k = ids.length;
        if (c != null) { k = Math.min(k, n); for (int i = 0; i < k; i++) c[off + i] = numbered(ids[i]); }
        if (num != null) num[noff] = k;
        return true;
    }

    static int eglGetError() { return error(); }
    static EGLDisplay eglGetDisplay(int id) { return id == 0 ? display : EGL14.EGL_NO_DISPLAY; }
    static EGLDisplay eglGetDisplay(long id) { return id == 0 ? display : EGL14.EGL_NO_DISPLAY; }
    static boolean eglInitialize(EGLDisplay d, int[] major, int i, int[] minor, int j) { if (major != null) major[i] = 1; if (minor != null) minor[j] = 4; return true; }
    static boolean eglTerminate(EGLDisplay d) { return true; }
    static String eglQueryString(EGLDisplay d, int name) { return name == EGL14.EGL_VENDOR ? "Tinydroid" : name == EGL14.EGL_VERSION ? "1.4 Tinydroid" : name == EGL14.EGL_CLIENT_APIS ? "OpenGL_ES" : name == EGL14.EGL_EXTENSIONS ? "EGL_KHR_image_base EGL_KHR_gl_texture_2D_image EGL_KHR_fence_sync EGL_KHR_surfaceless_context EGL_KHR_create_context EGL_ANDROID_presentation_time EGL_ANDROID_recordable" : null; }
    static boolean eglGetConfigs(EGLDisplay d, EGLConfig[] c, int off, int n, int[] num, int noff) { return give(choose(null, 0), c, off, n, num, noff); }
    static boolean eglChooseConfig(EGLDisplay d, int[] want, int off, EGLConfig[] c, int coff, int n, int[] num, int noff) { return give(choose(want, off), c, coff, n, num, noff); }
    static boolean eglGetConfigAttrib(EGLDisplay d, EGLConfig c, int a, int[] v, int off) { int x = config((int) id(c), a); if (x == NONE) return false; v[off] = x; return true; }
    static EGLSurface _eglCreateWindowSurface(EGLDisplay d, EGLConfig c, Object w, int[] a, int off) { long s = window((int) id(c), w); return s == 0 ? EGL14.EGL_NO_SURFACE : wrap(EGLSurface.class, s); }
    static EGLSurface _eglCreateWindowSurfaceTexture(EGLDisplay d, EGLConfig c, Object w, int[] a, int off) { return _eglCreateWindowSurface(d, c, w, a, off); }
    static EGLSurface eglCreatePbufferSurface(EGLDisplay d, EGLConfig c, int[] a, int off) { long s = pbuffer((int) id(c), size(a, off, EGL14.EGL_WIDTH, 1), size(a, off, EGL14.EGL_HEIGHT, 1)); return s == 0 ? EGL14.EGL_NO_SURFACE : wrap(EGLSurface.class, s); }
    static boolean eglDestroySurface(EGLDisplay d, EGLSurface s) { return destroySurface(id(s)); }
    static boolean eglQuerySurface(EGLDisplay d, EGLSurface s, int a, int[] v, int off) { int x = query(id(s), a); if (x == NONE) return false; v[off] = x; return true; }
    static boolean eglSurfaceAttrib(EGLDisplay d, EGLSurface s, int a, int v) { return attrib(id(s), a, v); }
    static boolean eglBindAPI(int api) { if (api != EGL14.EGL_OPENGL_ES_API) fail(EGL14.EGL_BAD_PARAMETER); return api == EGL14.EGL_OPENGL_ES_API; }
    static int eglQueryAPI() { return EGL14.EGL_OPENGL_ES_API; }
    static boolean eglWaitClient() { return true; }
    static boolean eglWaitGL() { return true; }
    static boolean eglWaitNative(int e) { return true; }
    static boolean eglReleaseThread() { return make(0, 0, 0); }
    static boolean eglSwapInterval(EGLDisplay d, int i) { return true; }
    static boolean eglSwapBuffers(EGLDisplay d, EGLSurface s) { return swap(id(s)); }
    static EGLContext eglCreateContext(EGLDisplay d, EGLConfig c, EGLContext share, int[] a, int off) { long x = context(id(share), size(a, off, EGL14.EGL_CONTEXT_CLIENT_VERSION, 1)); return x == 0 ? EGL14.EGL_NO_CONTEXT : wrap(EGLContext.class, x); }
    static boolean eglDestroyContext(EGLDisplay d, EGLContext c) { return destroyContext(id(c)); }
    static boolean eglMakeCurrent(EGLDisplay d, EGLSurface draw, EGLSurface read, EGLContext c) { return make(id(draw), id(read), id(c)); }
    static EGLContext eglGetCurrentContext() { long c = current(0); return c == 0 ? EGL14.EGL_NO_CONTEXT : wrap(EGLContext.class, c); }
    static EGLSurface eglGetCurrentSurface(int which) { long s = current(which == EGL14.EGL_READ ? 2 : 1); return s == 0 ? EGL14.EGL_NO_SURFACE : wrap(EGLSurface.class, s); }
    static EGLDisplay eglGetCurrentDisplay() { return current(0) == 0 ? EGL14.EGL_NO_DISPLAY : display; }
    static boolean eglQueryContext(EGLDisplay d, EGLContext c, int a, int[] v, int off) { int x = version(id(c)); if (x == 0) { fail(EGL14.EGL_BAD_CONTEXT); return false; } v[off] = a == EGL14.EGL_CONTEXT_CLIENT_VERSION ? x : a == EGL14.EGL_CONTEXT_CLIENT_TYPE ? EGL14.EGL_OPENGL_ES_API : 1; return true; }
    static boolean eglBindTexImage(EGLDisplay d, EGLSurface s, int b) { fail(EGL14.EGL_BAD_MATCH); return false; }
    static boolean eglReleaseTexImage(EGLDisplay d, EGLSurface s, int b) { fail(EGL14.EGL_BAD_MATCH); return false; }
    static boolean eglCopyBuffers(EGLDisplay d, EGLSurface s, int t) { fail(EGL14.EGL_BAD_MATCH); return false; }
    static boolean eglPresentationTimeANDROID(EGLDisplay d, EGLSurface s, long t) { return moment(id(s), t); }
    // EGL15
    static EGLDisplay eglGetPlatformDisplay(int platform, long id, long[] a, int off) { return eglGetDisplay(id); }
    static EGLSync eglCreateSync(EGLDisplay d, int type, long[] a, int off) { return wrap(EGLSync.class, 1); }
    static boolean eglDestroySync(EGLDisplay d, EGLSync s) { return true; }
    static boolean eglWaitSync(EGLDisplay d, EGLSync s, int flags) { return true; }
    /** What is asked for is drawn when somebody looks at it, so nobody has to wait: EGL_CONDITION_SATISFIED */
    static int eglClientWaitSync(EGLDisplay d, EGLSync s, int flags, long t) { return 0x30f6; }
}
