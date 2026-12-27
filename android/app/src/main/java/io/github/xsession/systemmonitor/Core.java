package io.github.xsession.systemmonitor;

/** The Rust core. The method names are matched by src/android.rs. */
final class Core {
    static {
        System.loadLibrary("system_monitor");
    }

    private Core() {}

    /** Start the server once and return its port, or 0 if it failed. Blocks. */
    static native int start(String folder, String token);

    /** Hand over readings as a JSON array. */
    static native void push(String json);
}
