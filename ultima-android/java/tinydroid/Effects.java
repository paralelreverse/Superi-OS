// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.filterfw.core.*;
import android.graphics.Bitmap;
import android.opengl.*;
import android.util.Log;
import android.view.Surface;
import java.nio.*;
import java.util.*;

/**
 * What libfilterfw does for android.media.effect and the filters below it: frames that are textures, and shaders that draw one into another. The natives of
 * android.filterfw.core come here (core/src/fw/gl.rs), each with its object in front. What is kept for an object goes with it.
 */
final class Effects {
    private Effects() {}
    private static final class Env { boolean own; EGLDisplay d; EGLContext c; EGLSurface base, now; EGLConfig conf; final ArrayList<EGLSurface> more = new ArrayList<>(); }
    /** `kind`: the target of the texture. `mine`: the texture is made here, so it goes with the frame; `buf` likewise. */
    private static final class Tex { int kind = GLES20.GL_TEXTURE_2D, tex, fbo, w, h, x, y, vw, vh; boolean mine, buf, off, filled; }
    private static final class Attr { float[] v; int vbo, type = GLES20.GL_FLOAT, n, stride, at; boolean norm; }
    private static final class Prog {
        String vertex, fragment; int p, mode = GLES20.GL_TRIANGLE_STRIP, count = 4, src = GLES20.GL_SRC_ALPHA, dst = GLES20.GL_ONE_MINUS_SRC_ALPHA; boolean clear, blend; float[] back = { 0, 0, 0 };
        float[] from = { 0, 0, 1, 0, 0, 1, 1, 1 }, to = { -1, -1, 1, -1, -1, 1, 1, 1 }; final HashMap<String, Attr> attrs = new HashMap<>();
    }
    private static final Map<Object, Object> all = Collections.synchronizedMap(new WeakHashMap<>());
    private static final String VERTEX = "attribute vec4 a_position;\nattribute vec2 a_texcoord;\nvarying vec2 v_texcoord;\nvoid main() {\n  gl_Position = a_position;\n  v_texcoord = a_texcoord;\n}\n";
    private static final String SAME = "precision mediump float;\nuniform sampler2D tex_sampler_0;\nvarying vec2 v_texcoord;\nvoid main() {\n  gl_FragColor = texture2D(tex_sampler_0, v_texcoord);\n}\n";
    private static int ids;

    /** The Java object knows by its number that there is something behind it */
    private static void number(Object o, Class<?> c, String field) { try { java.lang.reflect.Field f = c.getDeclaredField(field); f.setAccessible(true); f.setInt(o, ++ids & 0x7fffffff); } catch (ReflectiveOperationException e) { throw new IllegalStateException(e); } }
    /** What OpenGL has to say about the last calls; also that there is nothing to say */
    private static boolean fine(String what) { int e = GLES20.glGetError(); if (e == 0) return true; Log.e("filterfw", what + ": GL error 0x" + Integer.toHexString(e)); while (GLES20.glGetError() != 0); return false; }
    private static ByteBuffer room(int n) { return ByteBuffer.allocateDirect(n).order(ByteOrder.nativeOrder()); }

    // ---- GLEnvironment ----
    static boolean nativeAllocate(GLEnvironment o) { all.put(o, new Env()); number(o, GLEnvironment.class, "glEnvId"); return true; }
    private static Env env(GLEnvironment o) { return (Env) all.get(o); }
    static boolean nativeDeallocate(GLEnvironment o) {
        Env e = (Env) all.remove(o);
        if (e == null) return false;
        if (e.own && e.c != null) { for (EGLSurface s : e.more) if (s != null) EGL14.eglDestroySurface(e.d, s); EGL14.eglDestroySurface(e.d, e.base); EGL14.eglDestroyContext(e.d, e.c); }
        return true;
    }
    static boolean nativeInitWithCurrentContext(GLEnvironment o) {
        Env e = env(o);
        e.d = EGL14.eglGetCurrentDisplay(); e.c = EGL14.eglGetCurrentContext(); e.base = e.now = EGL14.eglGetCurrentSurface(EGL14.EGL_DRAW);
        return !EGL14.EGL_NO_CONTEXT.equals(e.c);
    }
    static boolean nativeInitWithNewContext(GLEnvironment o) {
        Env e = env(o);
        int[] v = new int[2];
        e.d = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        EGL14.eglInitialize(e.d, v, 0, v, 1);
        EGLConfig[] c = new EGLConfig[1];
        if (!EGL14.eglChooseConfig(e.d, new int[] { EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT | EGL14.EGL_WINDOW_BIT, EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_NONE }, 0, c, 0, 1, v, 0) || v[0] < 1) return false;
        e.conf = c[0];
        e.base = e.now = EGL14.eglCreatePbufferSurface(e.d, e.conf, new int[] { EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE }, 0);
        e.c = EGL14.eglCreateContext(e.d, e.conf, EGL14.EGL_NO_CONTEXT, new int[] { EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE }, 0);
        return e.own = !EGL14.EGL_NO_CONTEXT.equals(e.c);
    }
    static boolean nativeIsAnyContextActive() { return !EGL14.EGL_NO_CONTEXT.equals(EGL14.eglGetCurrentContext()); }
    static boolean nativeIsContextActive(GLEnvironment o) { Env e = env(o); return e != null && e.c != null && e.c.equals(EGL14.eglGetCurrentContext()); }
    static boolean nativeIsActive(GLEnvironment o) { return nativeIsContextActive(o) && env(o).now.equals(EGL14.eglGetCurrentSurface(EGL14.EGL_DRAW)); }
    static boolean nativeActivate(GLEnvironment o) { Env e = env(o); return nativeIsActive(o) || EGL14.eglMakeCurrent(e.d, e.now, e.now, e.c); }
    static boolean nativeDeactivate(GLEnvironment o) { return EGL14.eglMakeCurrent(env(o).d, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT); }
    static boolean nativeSwapBuffers(GLEnvironment o) { Env e = env(o); GLES20.glFlush(); return e.now.equals(e.base) || EGL14.eglSwapBuffers(e.d, e.now); }
    static int nativeAddSurface(GLEnvironment o, Surface s) {
        Env e = env(o);
        if (s == null || e.conf == null) return -1;
        EGLSurface w = EGL14.eglCreateWindowSurface(e.d, e.conf, s, new int[] { EGL14.EGL_NONE }, 0);
        if (w == null || EGL14.EGL_NO_SURFACE.equals(w)) return -1;
        e.more.add(w);
        return e.more.size();
    }
    static int nativeAddSurfaceWidthHeight(GLEnvironment o, Surface s, int w, int h) { return nativeAddSurface(o, s); }
    static boolean nativeActivateSurfaceId(GLEnvironment o, int id) { Env e = env(o); EGLSurface s = id == 0 ? e.base : id > 0 && id <= e.more.size() ? e.more.get(id - 1) : null; if (s == null) return false; e.now = s; return nativeActivate(o); }
    static boolean nativeRemoveSurfaceId(GLEnvironment o, int id) {
        Env e = env(o);
        if (id < 1 || id > e.more.size() || e.more.get(id - 1) == null) return false;
        EGLSurface s = e.more.set(id - 1, null);
        if (s.equals(e.now)) { e.now = e.base; nativeActivate(o); }
        return EGL14.eglDestroySurface(e.d, s);
    }
    static boolean nativeSetSurfaceTimestamp(GLEnvironment o, long t) { Env e = env(o); return EGLExt.eglPresentationTimeANDROID(e.d, e.now, t); }

    // ---- GLFrame ----
    private static Tex tex(GLFrame o) { return (Tex) all.get(o); }
    private static Tex frame(GLFrame o, int w, int h) { Tex t = new Tex(); t.w = t.vw = w; t.h = t.vh = h; all.put(o, t); number(o, GLFrame.class, "glFrameId"); return t; }
    private static boolean params(Tex t) {
        GLES20.glBindTexture(t.kind, t.tex);
        GLES20.glTexParameteri(t.kind, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR); GLES20.glTexParameteri(t.kind, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR);
        GLES20.glTexParameteri(t.kind, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE); GLES20.glTexParameteri(t.kind, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE);
        return fine("texture parameters");
    }
    private static void create(Tex t) { int[] n = new int[1]; GLES20.glGenTextures(1, n, 0); t.tex = n[0]; t.mine = true; params(t); }
    static boolean nativeAllocate(GLFrame o, GLEnvironment e, int w, int h) { Tex t = frame(o, w, h); create(t); return fill(t, null); }
    static boolean nativeAllocateExternal(GLFrame o, GLEnvironment e) { Tex t = frame(o, 0, 0); t.kind = GLES11Ext.GL_TEXTURE_EXTERNAL_OES; create(t); return fine("texture"); }
    static boolean nativeAllocateWithTexture(GLFrame o, GLEnvironment e, int tex, int w, int h) { frame(o, w, h).tex = tex; return true; }
    static boolean nativeAllocateWithFbo(GLFrame o, GLEnvironment e, int fbo, int w, int h) { frame(o, w, h).fbo = fbo; return true; }
    static boolean nativeDeallocate(GLFrame o) {
        Tex t = (Tex) all.remove(o);
        if (t == null) return false;
        // without a context there is nothing left to give back
        if (nativeIsAnyContextActive()) { if (t.buf) GLES20.glDeleteFramebuffers(1, new int[] { t.fbo }, 0); if (t.mine) GLES20.glDeleteTextures(1, new int[] { t.tex }, 0); }
        return true;
    }
    private static boolean fill(Tex t, ByteBuffer b) { GLES20.glBindTexture(t.kind, t.tex); GLES20.glTexImage2D(t.kind, 0, GLES20.GL_RGBA, t.w, t.h, 0, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, b); return fine("texture"); }
    private static boolean attach(Tex t, int tex) { GLES20.glFramebufferTexture2D(GLES20.GL_FRAMEBUFFER, GLES20.GL_COLOR_ATTACHMENT0, t.kind, tex, 0); return fine("framebuffer"); }
    /** From here on everything is drawn into it, or read from it */
    private static boolean focus(Tex t) {
        if (t.kind != GLES20.GL_TEXTURE_2D) return false;
        boolean fresh = t.fbo == 0 && t.tex != 0;
        if (fresh) { int[] n = new int[1]; GLES20.glGenFramebuffers(1, n, 0); t.fbo = n[0]; t.buf = true; }
        GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, t.fbo);
        if ((fresh || t.off) && !attach(t, t.tex)) return false;
        t.off = false;
        GLES20.glViewport(t.x, t.y, t.vw, t.vh);
        return fine("framebuffer") && GLES20.glCheckFramebufferStatus(GLES20.GL_FRAMEBUFFER) == GLES20.GL_FRAMEBUFFER_COMPLETE;
    }
    static boolean nativeFocus(GLFrame o) { return focus(tex(o)); }
    static boolean nativeDetachTexFromFbo(GLFrame o) { Tex t = tex(o); if (t.fbo == 0 || t.off) return true; GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, t.fbo); t.off = true; return attach(t, 0); }
    static boolean nativeReattachTexToFbo(GLFrame o) { Tex t = tex(o); if (!t.off) return true; GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, t.fbo); t.off = false; return attach(t, t.tex); }
    static boolean nativeResetParams(GLFrame o) { Tex t = tex(o); return t.tex == 0 || params(t); }
    static boolean setNativeTextureParam(GLFrame o, int k, int v) { Tex t = tex(o); GLES20.glBindTexture(t.kind, t.tex); GLES20.glTexParameteri(t.kind, k, v); return fine("texture parameter"); }
    static boolean generateNativeMipMap(GLFrame o) { Tex t = tex(o); GLES20.glBindTexture(t.kind, t.tex); GLES20.glTexParameteri(t.kind, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR_MIPMAP_NEAREST); GLES20.glGenerateMipmap(t.kind); return fine("mipmap"); }
    static boolean setNativeViewport(GLFrame o, int x, int y, int w, int h) { Tex t = tex(o); t.x = x; t.y = y; t.vw = w; t.vh = h; return true; }
    static int getNativeTextureId(GLFrame o) { Tex t = tex(o); return t == null ? -1 : t.tex; }
    static int getNativeFboId(GLFrame o) { Tex t = tex(o); return t == null ? -1 : t.fbo; }
    private static ByteBuffer read(Tex t) { ByteBuffer b = room(t.w * t.h * 4); if (!focus(t)) return b; GLES20.glReadPixels(0, 0, t.w, t.h, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, b); fine("read"); b.rewind(); return b; }
    private static boolean write(Tex t, ByteBuffer b) { b.rewind(); return b.capacity() == t.w * t.h * 4 && fill(t, b); }
    static byte[] getNativeData(GLFrame o) { ByteBuffer b = read(tex(o)); byte[] r = new byte[b.capacity()]; b.get(r); return r; }
    static int[] getNativeInts(GLFrame o) { IntBuffer b = read(tex(o)).asIntBuffer(); int[] r = new int[b.capacity()]; b.get(r); return r; }
    static float[] getNativeFloats(GLFrame o) { FloatBuffer b = read(tex(o)).asFloatBuffer(); float[] r = new float[b.capacity()]; b.get(r); return r; }
    static boolean getNativeBitmap(GLFrame o, Bitmap m) { m.copyPixelsFromBuffer(read(tex(o))); return true; }
    static boolean setNativeData(GLFrame o, byte[] d, int off, int n) { return write(tex(o), (ByteBuffer) room(n).put(d, off, n)); }
    static boolean setNativeInts(GLFrame o, int[] d) { ByteBuffer b = room(d.length * 4); b.asIntBuffer().put(d); return write(tex(o), b); }
    static boolean setNativeFloats(GLFrame o, float[] d) { ByteBuffer b = room(d.length * 4); b.asFloatBuffer().put(d); return write(tex(o), b); }
    static boolean setNativeBitmap(GLFrame o, Bitmap m, int n) { ByteBuffer b = room(n); m.copyPixelsToBuffer(b); return write(tex(o), b); }
    static boolean nativeCopyFromNative(GLFrame o, NativeFrame f) { ByteBuffer b = mem(f); return b != null && write(tex(o), b); }
    static boolean nativeCopyFromGL(GLFrame o, GLFrame f) { Prog p = new Prog(); p.vertex = VERTEX; p.fragment = SAME; if (!link(p)) return false; boolean k = draw(p, new Tex[] { tex(f) }, tex(o)); GLES20.glDeleteProgram(p.p); return k; }

    // ---- ShaderProgram ----
    private static Prog prog(ShaderProgram o) { return (Prog) all.get(o); }
    static boolean allocate(ShaderProgram o, GLEnvironment e, String vertex, String fragment) { Prog p = new Prog(); p.vertex = vertex == null ? VERTEX : vertex; p.fragment = fragment; all.put(o, p); number(o, ShaderProgram.class, "shaderProgramId"); return true; }
    static ShaderProgram nativeCreateIdentity(GLEnvironment e) {
        try {
            java.lang.reflect.Constructor<ShaderProgram> c = ShaderProgram.class.getDeclaredConstructor(); c.setAccessible(true);
            ShaderProgram o = c.newInstance();
            java.lang.reflect.Field f = ShaderProgram.class.getDeclaredField("mGLEnvironment"); f.setAccessible(true); f.set(o, e);
            allocate(o, e, null, SAME);
            return compileAndLink(o) ? o : null;
        } catch (ReflectiveOperationException x) { throw new IllegalStateException(x); }
    }
    static boolean deallocate(ShaderProgram o) { Prog p = (Prog) all.remove(o); if (p == null) return false; if (p.p != 0 && nativeIsAnyContextActive()) GLES20.glDeleteProgram(p.p); return true; }
    private static int shader(int kind, String text) {
        int s = GLES20.glCreateShader(kind); int[] k = new int[1];
        GLES20.glShaderSource(s, text); GLES20.glCompileShader(s); GLES20.glGetShaderiv(s, GLES20.GL_COMPILE_STATUS, k, 0);
        if (k[0] != 0) return s;
        Log.e("filterfw", "shader: " + GLES20.glGetShaderInfoLog(s) + "\n" + text); GLES20.glDeleteShader(s);
        return 0;
    }
    private static boolean link(Prog p) {
        int v = shader(GLES20.GL_VERTEX_SHADER, p.vertex), f = v == 0 ? 0 : shader(GLES20.GL_FRAGMENT_SHADER, p.fragment);
        if (f == 0) return false;
        p.p = GLES20.glCreateProgram(); int[] k = new int[1];
        GLES20.glAttachShader(p.p, v); GLES20.glAttachShader(p.p, f); GLES20.glLinkProgram(p.p); GLES20.glGetProgramiv(p.p, GLES20.GL_LINK_STATUS, k, 0);
        GLES20.glDeleteShader(v); GLES20.glDeleteShader(f);
        if (k[0] != 0) return true;
        Log.e("filterfw", "program: " + GLES20.glGetProgramInfoLog(p.p)); GLES20.glDeleteProgram(p.p); p.p = 0;
        return false;
    }
    static boolean compileAndLink(ShaderProgram o) { Prog p = prog(o); return p.p == 0 && link(p); }
    static boolean setSourceRegion(ShaderProgram o, float a, float b, float c, float d, float e, float f, float g, float h) { prog(o).from = new float[] { a, b, c, d, e, f, g, h }; return true; }
    /** Where it draws: 0 to 1 is the whole frame, OpenGL has -1 to 1 for that */
    static boolean setTargetRegion(ShaderProgram o, float a, float b, float c, float d, float e, float f, float g, float h) { float[] v = { a, b, c, d, e, f, g, h }; for (int i = 0; i < 8; i++) v[i] = v[i] * 2 - 1; prog(o).to = v; return true; }
    static boolean setShaderClearsOutput(ShaderProgram o, boolean v) { prog(o).clear = v; return true; }
    static boolean setShaderClearColor(ShaderProgram o, float r, float g, float b) { prog(o).back = new float[] { r, g, b }; return true; }
    static boolean setShaderBlendEnabled(ShaderProgram o, boolean v) { prog(o).blend = v; return true; }
    static boolean setShaderBlendFunc(ShaderProgram o, int s, int d) { prog(o).src = s; prog(o).dst = d; return true; }
    static boolean setShaderDrawMode(ShaderProgram o, int m) { prog(o).mode = m; return true; }
    static boolean setShaderVertexCount(ShaderProgram o, int n) { prog(o).count = n; return true; }
    /** Tiles only cut the same picture into parts for slow graphics chips */
    static boolean setShaderTileCounts(ShaderProgram o, int x, int y) { return true; }
    static boolean setShaderAttributeValues(ShaderProgram o, String name, float[] v, int n) { Attr a = new Attr(); a.v = v.clone(); a.n = n; prog(o).attrs.put(name, a); return true; }
    static boolean setShaderAttributeVertexFrame(ShaderProgram o, String name, VertexFrame f, int type, int n, int stride, int at, boolean norm) {
        Integer vbo = (Integer) all.get(f);
        if (vbo == null) return false;
        Attr a = new Attr(); a.vbo = vbo; a.type = type; a.n = n; a.stride = stride; a.at = at; a.norm = norm; prog(o).attrs.put(name, a);
        return true;
    }
    /** Type and length of a variable of the program; null: it has none of that name */
    private static int[] kind(Prog p, String name) {
        int[] n = new int[1], z = new int[1], t = new int[1];
        GLES20.glGetProgramiv(p.p, GLES20.GL_ACTIVE_UNIFORMS, n, 0);
        for (int i = 0; i < n[0]; i++) { String s = GLES20.glGetActiveUniform(p.p, i, z, 0, t, 0); if (s.equals(name) || s.equals(name + "[0]")) return new int[] { t[0], z[0] }; }
        return null;
    }
    /** How many numbers one of that type has; below 0: whole ones */
    private static int width(int t) {
        switch (t) {
            case GLES20.GL_FLOAT: return 1; case GLES20.GL_FLOAT_VEC2: return 2; case GLES20.GL_FLOAT_VEC3: return 3; case GLES20.GL_FLOAT_VEC4: case GLES20.GL_FLOAT_MAT2: return 4; case GLES20.GL_FLOAT_MAT3: return 9; case GLES20.GL_FLOAT_MAT4: return 16;
            case GLES20.GL_INT_VEC2: case GLES20.GL_BOOL_VEC2: return -2; case GLES20.GL_INT_VEC3: case GLES20.GL_BOOL_VEC3: return -3; case GLES20.GL_INT_VEC4: case GLES20.GL_BOOL_VEC4: return -4; default: return -1;
        }
    }
    static boolean setUniformValue(ShaderProgram o, String name, Object v) {
        Prog p = prog(o);
        int at = GLES20.glGetUniformLocation(p.p, name); int[] k = kind(p, name);
        if (at < 0 || k == null) return false;
        GLES20.glUseProgram(p.p);
        int w = width(k[0]);
        if (v instanceof Integer || v instanceof int[]) {
            int[] i = v instanceof int[] ? (int[]) v : new int[] { (Integer) v };
            if (w > 0 || i.length % w != 0) return false;
            int n = i.length / -w;
            if (w == -1) GLES20.glUniform1iv(at, n, i, 0); else if (w == -2) GLES20.glUniform2iv(at, n, i, 0); else if (w == -3) GLES20.glUniform3iv(at, n, i, 0); else GLES20.glUniform4iv(at, n, i, 0);
        } else if (v instanceof Float || v instanceof float[]) {
            float[] f = v instanceof float[] ? (float[]) v : new float[] { (Float) v };
            if (w < 0 || f.length % w != 0) return false;
            int n = f.length / w;
            switch (k[0]) {
                case GLES20.GL_FLOAT: GLES20.glUniform1fv(at, n, f, 0); break; case GLES20.GL_FLOAT_VEC2: GLES20.glUniform2fv(at, n, f, 0); break; case GLES20.GL_FLOAT_VEC3: GLES20.glUniform3fv(at, n, f, 0); break; case GLES20.GL_FLOAT_VEC4: GLES20.glUniform4fv(at, n, f, 0); break;
                case GLES20.GL_FLOAT_MAT2: GLES20.glUniformMatrix2fv(at, n, false, f, 0); break; case GLES20.GL_FLOAT_MAT3: GLES20.glUniformMatrix3fv(at, n, false, f, 0); break; default: GLES20.glUniformMatrix4fv(at, n, false, f, 0);
            }
        } else return false;
        return fine("uniform " + name);
    }
    static Object getUniformValue(ShaderProgram o, String name) {
        Prog p = prog(o);
        int at = GLES20.glGetUniformLocation(p.p, name); int[] k = kind(p, name);
        if (at < 0 || k == null) return null;
        int w = width(k[0]);
        if (w < 0) { int[] v = new int[-w]; GLES20.glGetUniformiv(p.p, at, v, 0); return v; }
        float[] v = new float[w]; GLES20.glGetUniformfv(p.p, at, v, 0);
        return v;
    }
    private static boolean ready(Prog p) {
        GLES20.glUseProgram(p.p);
        if (p.clear) { GLES20.glClearColor(p.back[0], p.back[1], p.back[2], 1); GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT); }
        if (p.blend) { GLES20.glEnable(GLES20.GL_BLEND); GLES20.glBlendFunc(p.src, p.dst); } else GLES20.glDisable(GLES20.GL_BLEND);
        return fine("shader");
    }
    static boolean beginShaderDrawing(ShaderProgram o) { return ready(prog(o)); }
    private static int bind(Prog p, String name, Attr a) {
        int at = GLES20.glGetAttribLocation(p.p, name);
        if (at < 0) return at;
        GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, a.vbo);
        GLES20.glEnableVertexAttribArray(at);
        if (a.v == null) GLES20.glVertexAttribPointer(at, a.n, a.type, a.norm, a.stride, a.at);
        else { ByteBuffer b = room(a.v.length * 4); b.asFloatBuffer().put(a.v); GLES20.glVertexAttribPointer(at, a.n, a.type, a.norm, a.stride, b); }
        return at;
    }
    private static Attr two(float[] v) { Attr a = new Attr(); a.v = v; a.n = 2; return a; }
    private static boolean draw(Prog p, Tex[] in, Tex out) {
        // a texture of the app that is drawn into may be nothing but a number yet: without a picture, and without a filter that does without smaller ones
        if (p.p == 0 || out == null || !out.mine && !out.filled && out.tex != 0 && !(out.filled = params(out) && fill(out, null)) || !focus(out) || !ready(p)) return false;
        for (int i = 0; i < in.length; i++) {
            if (in[i] == null) return false;
            GLES20.glActiveTexture(GLES20.GL_TEXTURE0 + i); GLES20.glBindTexture(in[i].kind, in[i].tex);
            int at = GLES20.glGetUniformLocation(p.p, "tex_sampler_" + i);
            if (at >= 0) GLES20.glUniform1i(at, i);
        }
        GLES20.glActiveTexture(GLES20.GL_TEXTURE0);
        ArrayList<Integer> used = new ArrayList<>();
        if (!p.attrs.containsKey("a_position")) used.add(bind(p, "a_position", two(p.to)));
        if (!p.attrs.containsKey("a_texcoord")) used.add(bind(p, "a_texcoord", two(p.from)));
        for (Map.Entry<String, Attr> a : p.attrs.entrySet()) used.add(bind(p, a.getKey(), a.getValue()));
        GLES20.glDrawArrays(p.mode, 0, p.count);
        for (int at : used) if (at >= 0) GLES20.glDisableVertexAttribArray(at);
        GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, 0);
        return fine("drawing");
    }
    static boolean shaderProcess(ShaderProgram o, GLFrame[] in, GLFrame out) { Tex[] t = new Tex[in.length]; for (int i = 0; i < t.length; i++) t[i] = tex(in[i]); return draw(prog(o), t, tex(out)); }

    // ---- VertexFrame ----
    static boolean nativeAllocate(VertexFrame o, int size) { int[] n = new int[1]; GLES20.glGenBuffers(1, n, 0); GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, n[0]); GLES20.glBufferData(GLES20.GL_ARRAY_BUFFER, size, null, GLES20.GL_STATIC_DRAW); GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, 0); all.put(o, n[0]); number(o, VertexFrame.class, "vertexFrameId"); return fine("vertices"); }
    static boolean nativeDeallocate(VertexFrame o) { Integer n = (Integer) all.remove(o); if (n == null) return false; if (nativeIsAnyContextActive()) GLES20.glDeleteBuffers(1, new int[] { n }, 0); return true; }
    static int getNativeVboId(VertexFrame o) { Integer n = (Integer) all.get(o); return n == null ? -1 : n; }
    private static boolean vertices(VertexFrame o, ByteBuffer b) { b.rewind(); GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, getNativeVboId(o)); GLES20.glBufferSubData(GLES20.GL_ARRAY_BUFFER, 0, b.capacity(), b); GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, 0); return fine("vertices"); }
    static boolean setNativeData(VertexFrame o, byte[] d, int off, int n) { return vertices(o, (ByteBuffer) room(n).put(d, off, n)); }
    static boolean setNativeInts(VertexFrame o, int[] d) { ByteBuffer b = room(d.length * 4); b.asIntBuffer().put(d); return vertices(o, b); }
    static boolean setNativeFloats(VertexFrame o, float[] d) { ByteBuffer b = room(d.length * 4); b.asFloatBuffer().put(d); return vertices(o, b); }

    // ---- NativeFrame ----
    private static ByteBuffer mem(NativeFrame o) { ByteBuffer b = (ByteBuffer) all.get(o); if (b != null) b.clear(); return b; }
    static int nativeFloatSize() { return 4; }
    static int nativeIntSize() { return 4; }
    static boolean nativeAllocate(NativeFrame o, int n) { all.put(o, room(n)); number(o, NativeFrame.class, "nativeFrameId"); return true; }
    static boolean nativeDeallocate(NativeFrame o) { return all.remove(o) != null; }
    static int getNativeCapacity(NativeFrame o) { ByteBuffer b = mem(o); return b == null ? 0 : b.capacity(); }
    static byte[] getNativeData(NativeFrame o, int n) { byte[] r = new byte[n]; mem(o).get(r); return r; }
    static int[] getNativeInts(NativeFrame o, int n) { int[] r = new int[n / 4]; mem(o).asIntBuffer().get(r); return r; }
    static float[] getNativeFloats(NativeFrame o, int n) { float[] r = new float[n / 4]; mem(o).asFloatBuffer().get(r); return r; }
    static boolean setNativeData(NativeFrame o, byte[] d, int off, int n) { ByteBuffer b = mem(o); if (n > b.capacity()) return false; b.put(d, off, n); return true; }
    static boolean setNativeInts(NativeFrame o, int[] d) { ByteBuffer b = mem(o); if (d.length * 4 > b.capacity()) return false; b.asIntBuffer().put(d); return true; }
    static boolean setNativeFloats(NativeFrame o, float[] d) { ByteBuffer b = mem(o); if (d.length * 4 > b.capacity()) return false; b.asFloatBuffer().put(d); return true; }
    /** One byte for a pixel is its brightness, three are its colours, four the alpha as well */
    static boolean setNativeBitmap(NativeFrame o, Bitmap m, int size, int per) {
        ByteBuffer to = mem(o), from = room(size); m.copyPixelsToBuffer(from); from.rewind();
        for (int i = 0; i < size / 4; i++) {
            int r = from.get() & 255, g = from.get() & 255, b = from.get() & 255; byte a = from.get();
            if (per == 1) to.put((byte) ((r + g + b) / 3)); else { to.put((byte) r).put((byte) g).put((byte) b); if (per == 4) to.put(a); }
        }
        return per == 1 || per == 3 || per == 4;
    }
    static boolean getNativeBitmap(NativeFrame o, Bitmap m, int size, int per) {
        ByteBuffer from = mem(o), to = room(size);
        if (per != 1 && per != 3 && per != 4) return false;
        for (int i = 0; i < size / 4; i++) { byte r = from.get(), g = per == 1 ? r : from.get(), b = per == 1 ? r : from.get(); to.put(r).put(g).put(b).put(per == 4 ? from.get() : (byte) 255); }
        to.rewind(); m.copyPixelsFromBuffer(to);
        return true;
    }
    static boolean nativeCopyFromNative(NativeFrame o, NativeFrame f) { ByteBuffer to = mem(o), from = mem(f); if (from == null || from.capacity() > to.capacity()) return false; to.put(from); return true; }
    static boolean nativeCopyFromGL(NativeFrame o, GLFrame f) { ByteBuffer to = mem(o), from = read(tex(f)); if (from.capacity() > to.capacity()) return false; to.put(from); return true; }
}
