package org.doctoratenext.bridge;

import android.content.Context;
import java.io.File;
import java.io.IOException;

/** Explicit bootstrap for an application-owned Android loader. */
public final class Bridge {
    public static final int DEFAULT_PORT = 18791;
    private static boolean loaded;

    private Bridge() {}

    public static void start(Context context) {
        start(context, DEFAULT_PORT);
    }

    /** Loading and accepting startup are distinct from IL2CPP/Lua readiness. */
    public static synchronized void start(Context context, int port) {
        if (context == null) throw new IllegalArgumentException("Application context is required");
        if (port < 1024 || port > 65535) throw new IllegalArgumentException("Invalid bridge port");
        Context application = context.getApplicationContext();
        if (application == null) application = context;
        File files = application.getFilesDir();
        if (files == null) throw new IllegalStateException("Application files directory is unavailable");
        if (!loaded) {
            System.loadLibrary("dobby");
            System.loadLibrary("il2cpp_bridge");
            loaded = true;
        }
        try {
            String error = nativeStart(files.getCanonicalPath(), port);
            if (error != null) throw new IllegalStateException(error);
        } catch (IOException error) {
            throw new IllegalStateException("Cannot resolve application files directory", error);
        }
    }

    private static native String nativeStart(String filesDirectory, int port);
}
