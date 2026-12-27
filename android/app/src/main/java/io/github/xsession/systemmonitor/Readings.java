package io.github.xsession.systemmonitor;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.TrafficStats;
import android.os.BatteryManager;
import android.os.Build;
import android.os.PowerManager;
import android.os.StatFs;
import android.os.SystemClock;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Values Android only gives to apps through its Java APIs. */
final class Readings {
    /** Android rejects thermal headroom requests that come more often. */
    private static final long HEADROOM_EVERY_MS = 10_000;

    private final Context context;
    private long lastHeadroomAt = -HEADROOM_EVERY_MS;
    private float headroom = Float.NaN;
    private long lastTrafficAt;
    private long lastDown;
    private long lastUp;

    Readings(Context context) {
        this.context = context.getApplicationContext();
    }

    String collect() throws JSONException {
        JSONArray out = new JSONArray();
        battery(out);
        thermal(out);
        storage(out);
        network(out);
        return out.toString();
    }

    private static void add(JSONArray out, String id, String device, String name, String category, String kind, double value)
            throws JSONException {
        if (Double.isNaN(value) || Double.isInfinite(value)) return;
        out.put(new JSONObject().put("id", id).put("device", device).put("name", name)
                .put("category", category).put("kind", kind).put("value", value));
    }

    private void battery(JSONArray out) throws JSONException {
        Intent state = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (state == null) return;
        int level = state.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
        int scale = state.getIntExtra(BatteryManager.EXTRA_SCALE, 100);
        if (level >= 0 && scale > 0) add(out, "battery/0/charge", "Battery", "Charge", "battery", "level", 100.0 * level / scale);
        int tenths = state.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Integer.MIN_VALUE);
        if (tenths != Integer.MIN_VALUE) {
            add(out, "battery/0/temperature", "Battery", "Temperature", "battery", "temperature", tenths / 10.0);
        }
        int millivolts = state.getIntExtra(BatteryManager.EXTRA_VOLTAGE, 0);
        if (millivolts > 0) add(out, "battery/0/voltage", "Battery", "Voltage", "battery", "voltage", millivolts / 1000.0);
        int microamps = context.getSystemService(BatteryManager.class).getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW);
        if (microamps != Integer.MIN_VALUE && microamps != 0) {
            add(out, "battery/0/current", "Battery", "Current", "battery", "current", microamps / 1e6);
            if (millivolts > 0) {
                add(out, "battery/0/rate", "Battery", "Power", "battery", "power", Math.abs(microamps / 1e6 * millivolts / 1000.0));
            }
        }
    }

    private void thermal(JSONArray out) throws JSONException {
        PowerManager power = context.getSystemService(PowerManager.class);
        // 0 is none; 3 (severe) and above visibly slows the device.
        add(out, "thermal/status", "Thermal state", "Throttling level (0 to 6)", "board", "count", power.getCurrentThermalStatus());
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return;
        long now = SystemClock.elapsedRealtime();
        if (now - lastHeadroomAt >= HEADROOM_EVERY_MS) {
            lastHeadroomAt = now;
            headroom = power.getThermalHeadroom(0);
        }
        // 100 % is where severe throttling starts.
        add(out, "thermal/headroom", "Thermal state", "Heat, relative to severe throttling", "board", "level", headroom * 100.0);
    }

    private void storage(JSONArray out) throws JSONException {
        StatFs data = new StatFs(context.getFilesDir().getPath());
        double total = data.getTotalBytes();
        double free = data.getAvailableBytes();
        if (total <= 0) return;
        add(out, "storage/used-percent", "Internal storage", "Space in use", "storage", "level", (total - free) / total * 100);
        add(out, "storage/free", "Internal storage", "Free", "storage", "data", free);
    }

    private void network(JSONArray out) throws JSONException {
        long down = TrafficStats.getTotalRxBytes();
        long up = TrafficStats.getTotalTxBytes();
        if (down == TrafficStats.UNSUPPORTED || up == TrafficStats.UNSUPPORTED) return;
        long now = SystemClock.elapsedRealtime();
        if (lastTrafficAt > 0 && now > lastTrafficAt) {
            double seconds = (now - lastTrafficAt) / 1000.0;
            add(out, "net/all/down", "Network", "Download", "network", "throughput", Math.max(0, down - lastDown) / seconds);
            add(out, "net/all/up", "Network", "Upload", "network", "throughput", Math.max(0, up - lastUp) / seconds);
        }
        lastTrafficAt = now;
        lastDown = down;
        lastUp = up;
    }
}
