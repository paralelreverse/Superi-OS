package org.chromium.support_lib_glue;

import java.lang.reflect.InvocationHandler;

/** The library androidx.webkit looks for a class with this name in the WebView of the device. What it gets is made in tinydroid.WebGlue. */
public final class SupportLibReflectionUtil {
    public static InvocationHandler createWebViewProviderFactory() { return tinydroid.WebGlue.factory(); }
}
