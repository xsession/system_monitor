package io.github.xsession.systemmonitor;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.net.Uri;
import android.os.Bundle;
import android.os.Environment;
import android.provider.MediaStore;
import android.util.Base64;
import android.util.Log;
import android.webkit.JavascriptInterface;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import java.io.IOException;
import java.io.OutputStream;
import java.security.SecureRandom;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

/** Shows the dashboard served by the Rust core. */
public class MainActivity extends Activity {
    private static final String TAG = "SystemMonitor";
    /** Shared by all instances: the core starts once per process and keeps its first token. */
    private static final String TOKEN = newToken();

    private ScheduledExecutorService worker;
    private WebView web;

    private static String newToken() {
        byte[] bytes = new byte[24];
        new SecureRandom().nextBytes(bytes);
        return Base64.encodeToString(bytes, Base64.URL_SAFE | Base64.NO_PADDING | Base64.NO_WRAP);
    }

    @Override
    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @SuppressWarnings("deprecation") // The replacement insets API needs Android 11.
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        web = new WebView(this);
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setDomStorageEnabled(true);
        web.setWebChromeClient(new WebChromeClient());
        web.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return !"127.0.0.1".equals(request.getUrl().getHost());
            }
        });
        web.addJavascriptInterface(new Files(), "AndroidFiles");
        // A WebView ignores its own padding, so a frame keeps it clear of the system bars.
        FrameLayout frame = new FrameLayout(this);
        frame.addView(web);
        frame.setOnApplyWindowInsetsListener((view, insets) -> {
            view.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets;
        });
        setContentView(frame);

        worker = Executors.newSingleThreadScheduledExecutor();
        Readings readings = new Readings(this);
        worker.execute(() -> {
            push(readings); // So the first page already has them.
            int port = Core.start(getFilesDir().getPath(), TOKEN);
            runOnUiThread(() -> show(port));
        });
        worker.scheduleWithFixedDelay(() -> push(readings), 1, 1, TimeUnit.SECONDS);
    }

    private void show(int port) {
        if (isDestroyed()) return;
        if (port == 0) {
            TextView text = new TextView(this);
            text.setText(R.string.failed);
            text.setPadding(48, 96, 48, 48);
            setContentView(text);
        } else {
            web.loadUrl("http://127.0.0.1:" + port + "/#token=" + TOKEN);
        }
    }

    private static void push(Readings readings) {
        try {
            Core.push(readings.collect());
        } catch (Exception e) {
            // An exception would silently end the schedule.
            Log.w(TAG, "Could not read the device state", e);
        }
    }

    @Override
    protected void onDestroy() {
        worker.shutdownNow();
        web.destroy();
        super.onDestroy();
    }

    /** Saves exports, which a WebView cannot download by itself. */
    private final class Files {
        @JavascriptInterface
        public void save(String name, String type, String base64) {
            boolean ok = write(name.replaceAll("[^A-Za-z0-9._-]", "_"), type, Base64.decode(base64, Base64.DEFAULT));
            String text = ok ? getString(R.string.saved, name) : getString(R.string.not_saved);
            runOnUiThread(() -> Toast.makeText(MainActivity.this, text, Toast.LENGTH_LONG).show());
        }

        private boolean write(String name, String type, byte[] bytes) {
            ContentResolver resolver = getContentResolver();
            ContentValues values = new ContentValues();
            values.put(MediaStore.Downloads.DISPLAY_NAME, name);
            values.put(MediaStore.Downloads.MIME_TYPE, type.split(";")[0]);
            values.put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS);
            Uri uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values);
            if (uri == null) return false;
            try (OutputStream out = resolver.openOutputStream(uri)) {
                out.write(bytes);
                return true;
            } catch (IOException | NullPointerException e) {
                Log.w(TAG, "Could not save " + name, e);
                resolver.delete(uri, null, null);
                return false;
            }
        }
    }
}
