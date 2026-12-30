package com.android.internal.util;

/** Android had this once, without meaning it for apps. ACRA, which many older apps report their crashes with, uses it all the same. */
@Deprecated
public interface Predicate<T> {
    boolean apply(T t);
}
