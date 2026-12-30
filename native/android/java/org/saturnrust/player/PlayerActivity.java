package org.saturnrust.player;

import android.app.NativeActivity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.UriPermission;
import android.database.Cursor;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.system.Os;
import android.util.Log;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.webkit.ConsoleMessage;
import android.webkit.JavascriptInterface;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.PopupWindow;
import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

/**
 * The player as a person uses it.
 *
 * The picture is the window of the native activity, drawn by the player's
 * library (native/src/android.rs). Over it lies a page with the browser
 * player's controls (native/android/assets, with web/style.css), in a web
 * view that is see-through where the picture is. The page asks this
 * activity for the BIOS and the disc, which a person chooses with the
 * system's document picker, and passes everything else to the library as
 * lines through a pipe; the library's events come back through another.
 *
 * The files stay open here and the library reads them by their descriptors.
 * The process ends with the activity, which gives its memory back at once.
 */
public final class PlayerActivity extends NativeActivity {
    private static final String TAG = "saturn";
    /** Where the page is loaded from: the package's assets, nothing else. */
    private static final String ORIGIN = "https://player.invalid/";
    private static final String BIOS = "bios", DISC = "disc";
    private static final int PICK_BIOS = 1, PICK_DISC = 2;
    private static final long BIOS_LENGTH = 512 * 1024;
    /** What the page may pass to the library; files are named here only. */
    private static final List<String> COMMANDS =
            Arrays.asList("start", "stop", "cover", "pause", "buttons", "volume", "view", "cartridge");

    /** Lines to the library. */
    private OutputStream commands;
    private SharedPreferences choices;
    private PopupWindow popup;
    private WebView page;
    /** Opens what is chosen, one file after the other in the order asked for. */
    private final ExecutorService opener = Executors.newSingleThreadExecutor();
    /** Every file opened for the library: a descriptor it may still read is not closed. */
    private final ArrayList<ParcelFileDescriptor> files = new ArrayList<>();
    /** For the page: the names of what is chosen and what went wrong. */
    private final Object told = new Object();
    private String biosName, discName, problem;
    /** The window's covered edges: as the system gave them, and in the page's units. */
    private WindowInsets covered;
    private volatile String insets = "0 0 0 0";

    @Override
    protected void onCreate(Bundle state) {
        final InputStream events;
        try {
            ParcelFileDescriptor[] down = ParcelFileDescriptor.createPipe();
            ParcelFileDescriptor[] up = ParcelFileDescriptor.createPipe();
            commands = new ParcelFileDescriptor.AutoCloseOutputStream(down[1]);
            events = new ParcelFileDescriptor.AutoCloseInputStream(up[0]);
            // Before the library is loaded, which super.onCreate does. The
            // two ends named here are the library's from now on.
            Os.setenv("SATURN_CONTROL", down[0].detachFd() + "," + up[1].detachFd(), true);
        } catch (Exception error) {
            throw new IllegalStateException(error);
        }
        super.onCreate(state);
        choices = getSharedPreferences("player", MODE_PRIVATE);
        Thread reader = new Thread("events") {
            @Override
            public void run() {
                try (BufferedReader lines =
                        new BufferedReader(new InputStreamReader(events, StandardCharsets.UTF_8))) {
                    for (String line = lines.readLine(); line != null; line = lines.readLine()) {
                        tell(line);
                    }
                } catch (IOException error) {
                    Log.w(TAG, "events: " + error);
                }
            }
        };
        reader.setDaemon(true);
        reader.start();
        // What was chosen the last time. A provider may take its time.
        opener.execute(new Runnable() {
            @Override
            public void run() {
                for (String kind : new String[] {BIOS, DISC}) {
                    String uri = choices.getString(kind, null);
                    if (uri != null) {
                        take(kind, Uri.parse(uri), false);
                    }
                }
            }
        });
        final View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override
            public WindowInsets onApplyWindowInsets(View view, WindowInsets insets) {
                // The view's own record of them is not yet this one.
                covered = insets;
                measure();
                return view.onApplyWindowInsets(insets);
            }
        });
        // A popup needs the window's token, which is there once it is attached.
        decor.post(new Runnable() {
            @Override
            public void run() {
                if (!isFinishing() && !isDestroyed()) {
                    overlay(decor);
                }
            }
        });
    }

    /** Lay the page over the window. Keys stay the window's: they reach the library. */
    private void overlay(View decor) {
        try {
            page = new WebView(this);
        } catch (RuntimeException error) {
            // The system's web view is missing or being updated.
            Log.e(TAG, "no web view: " + error);
            android.widget.Toast.makeText(this, "Android System WebView is needed.", android.widget.Toast.LENGTH_LONG)
                    .show();
            finish();
            return;
        }
        page.setBackgroundColor(0);
        page.setOverScrollMode(View.OVER_SCROLL_NEVER);
        page.setVerticalScrollBarEnabled(false);
        page.setHorizontalScrollBarEnabled(false);
        WebSettings settings = page.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setSupportZoom(false);
        settings.setTextZoom(100);
        page.addJavascriptInterface(new Bridge(), "host");
        page.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                return asset(request.getUrl());
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                // The page goes nowhere else.
                return true;
            }
        });
        page.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onConsoleMessage(ConsoleMessage message) {
                // The page's errors, beside the library's lines in the log.
                Log.w(TAG, "page: " + message.message() + " (" + message.sourceId() + ":" + message.lineNumber() + ")");
                return true;
            }
        });
        popup = new PopupWindow(page, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        popup.setFocusable(false);
        popup.setClippingEnabled(false);
        popup.setBackgroundDrawable(null);
        popup.setAnimationStyle(0);
        popup.showAtLocation(decor, Gravity.NO_GRAVITY, 0, 0);
        measure();
        page.loadUrl(ORIGIN + "player.html");
    }

    /** The package's asset of that address, or nothing: the page loads nothing from elsewhere. */
    private WebResourceResponse asset(Uri url) {
        String address = url.toString();
        String name = address.startsWith(ORIGIN) ? address.substring(ORIGIN.length()) : "";
        String type = name.endsWith(".html") ? "text/html"
                : name.endsWith(".css") ? "text/css"
                : name.endsWith(".js") ? "text/javascript" : null;
        if (type != null && name.indexOf('/') < 0 && name.indexOf('?') < 0) {
            try {
                return new WebResourceResponse(type, "utf-8", getAssets().open(name));
            } catch (IOException missing) {
                Log.w(TAG, "no asset " + name);
            }
        }
        return new WebResourceResponse("text/plain", "utf-8", 404, "Not Found",
                new java.util.HashMap<String, String>(), new ByteArrayInputStream(new byte[0]));
    }

    /**
     * Which edges of the window the system's bars and the camera's cutout
     * cover. The page lies on the whole window: its edges are the window's.
     * Main thread.
     */
    private void measure() {
        WindowInsets root = covered != null ? covered : getWindow().getDecorView().getRootWindowInsets();
        if (root == null) {
            return;
        }
        Insets bars = root.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
        float density = getResources().getDisplayMetrics().density;
        String measured = String.format(Locale.ROOT, "%.2f %.2f %.2f %.2f",
                bars.top / density, bars.right / density, bars.bottom / density, bars.left / density);
        if (!measured.equals(insets)) {
            insets = measured;
            tell("insets");
        }
    }

    /** Pass an event to the page, in the order of the calls. Any thread. */
    private void tell(final String event) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                // The page reads the media, the last problem and the insets
                // itself when its script starts; of the library's events
                // before that, only a `problem` would be news, and is lost.
                if (page != null) {
                    page.evaluateJavascript("window.hostEvent&&hostEvent(" + JSONObject.quote(event) + ")", null);
                }
            }
        });
    }

    /** Pass a line to the library. Any thread. */
    private void send(String line) {
        synchronized (commands) {
            try {
                commands.write((line + "\n").getBytes(StandardCharsets.UTF_8));
                commands.flush();
            } catch (IOException error) {
                Log.w(TAG, "commands: " + error);
            }
        }
    }

    /** What the page calls, on a thread of the web view's. */
    private final class Bridge {
        @JavascriptInterface
        public void command(String line) {
            String[] words = line.trim().split(" +");
            if (!COMMANDS.contains(words[0])) {
                return;
            }
            send(line.replace('\n', ' '));
        }

        @JavascriptInterface
        public void choose(final String kind) {
            if (!BIOS.equals(kind) && !DISC.equals(kind)) {
                return;
            }
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    intent.setType("*/*");
                    // A file that is on the device: a download is not waited for.
                    intent.putExtra(Intent.EXTRA_LOCAL_ONLY, true);
                    try {
                        startActivityForResult(intent, BIOS.equals(kind) ? PICK_BIOS : PICK_DISC);
                    } catch (RuntimeException error) {
                        fail("This device has nothing to choose a file with.");
                    }
                }
            });
        }

        @JavascriptInterface
        public void clear(String kind) {
            if (!BIOS.equals(kind) && !DISC.equals(kind)) {
                return;
            }
            String uri = choices.getString(kind, null);
            choices.edit().remove(kind).apply();
            if (uri != null) {
                release(uri);
            }
            synchronized (told) {
                if (BIOS.equals(kind)) {
                    biosName = null;
                } else {
                    discName = null;
                }
            }
            // The page hears of it before the library's answer can come.
            tell("chosen " + kind);
            send(kind);
        }

        /** The names of the BIOS and the disc, and once what went wrong, as JSON. */
        @JavascriptInterface
        public String media() {
            JSONObject all = new JSONObject();
            try {
                synchronized (told) {
                    all.put(BIOS, biosName == null ? JSONObject.NULL : biosName);
                    all.put(DISC, discName == null ? JSONObject.NULL : discName);
                    all.put("problem", problem == null ? JSONObject.NULL : problem);
                    problem = null;
                }
            } catch (org.json.JSONException impossible) {
                throw new IllegalStateException(impossible);
            }
            return all.toString();
        }

        /** The window's covered edges in the page's units: top, right, bottom, left. */
        @JavascriptInterface
        public String insets() {
            return insets;
        }

        /** What the page asked to have kept, as it gave it; empty if nothing. */
        @JavascriptInterface
        public String settings() {
            return choices.getString("page", "");
        }

        @JavascriptInterface
        public void keep(String settings) {
            if (settings != null && settings.length() <= 4096) {
                choices.edit().putString("page", settings).apply();
            }
        }

        @JavascriptInterface
        public void leave() {
            runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    finish();
                }
            });
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if ((request != PICK_BIOS && request != PICK_DISC) || result != RESULT_OK || data == null
                || data.getData() == null) {
            return;
        }
        final String kind = request == PICK_BIOS ? BIOS : DISC;
        final Uri uri = data.getData();
        // After what onCreate restores, if this activity was made anew
        // under the picker.
        opener.execute(new Runnable() {
            @Override
            public void run() {
                take(kind, uri, true);
            }
        });
    }

    /**
     * Open what was chosen and name it to the library. `fresh` is a choice
     * made now, kept for the next start of the program; otherwise it is the
     * kept one. On the opener's thread: a provider may take its time, and
     * two choices are taken in the order they were made.
     */
    private void take(String kind, Uri uri, boolean fresh) {
        if (!"content".equals(uri.getScheme())) {
            return;
        }
        String name = name(uri);
        ParcelFileDescriptor file;
        try {
            file = getContentResolver().openFileDescriptor(uri, "r");
            if (file == null) {
                throw new FileNotFoundException(name);
            }
        } catch (Exception error) {
            Log.w(TAG, "cannot open " + kind + ": " + error);
            if (!fresh) {
                // Moved, deleted, or the permission is gone.
                forget(kind, uri);
            }
            fail("Cannot open " + name + ". Choose it again.");
            return;
        }
        // A provider that does not say the length leaves the check to the library.
        long length = file.getStatSize();
        if (BIOS.equals(kind) && length >= 0 && length != BIOS_LENGTH) {
            try {
                file.close();
            } catch (IOException ignored) {
            }
            if (!fresh) {
                forget(kind, uri);
            }
            fail(name + " is not a Saturn BIOS: it has " + length + " bytes, not 524,288.");
            return;
        }
        if (fresh) {
            String before = choices.getString(kind, null);
            boolean kept = true;
            try {
                getContentResolver().takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (SecurityException refused) {
                kept = false;
            }
            choices.edit().putString(kind, uri.toString()).apply();
            if (before != null && !before.equals(uri.toString())) {
                release(before);
            }
            if (!kept) {
                fail(name + " will have to be chosen again the next time: its provider does not keep the permission.");
            }
        }
        synchronized (told) {
            files.add(file);
            if (BIOS.equals(kind)) {
                biosName = name;
            } else {
                discName = name;
            }
        }
        // The page hears of it before the library's answer can come.
        tell((fresh ? "chosen " : "media ") + kind);
        send(kind + " fd:" + file.getFd());
    }

    /** Drop a kept choice that cannot be used, with its permission. */
    private void forget(String kind, Uri uri) {
        if (uri.toString().equals(choices.getString(kind, null))) {
            choices.edit().remove(kind).apply();
        }
        release(uri.toString());
    }

    /** Tell the page what went wrong. Any thread. */
    private void fail(String text) {
        synchronized (told) {
            problem = text;
        }
        tell("media");
    }

    /** Give back the kept permission for a document that neither choice uses any more. */
    private void release(String uri) {
        if (uri.equals(choices.getString(BIOS, null)) || uri.equals(choices.getString(DISC, null))) {
            return;
        }
        for (UriPermission kept : getContentResolver().getPersistedUriPermissions()) {
            if (kept.getUri().toString().equals(uri)) {
                try {
                    getContentResolver()
                            .releasePersistableUriPermission(kept.getUri(), Intent.FLAG_GRANT_READ_URI_PERMISSION);
                } catch (SecurityException ignored) {
                }
            }
        }
    }

    /** The name a person knows the document by. */
    private String name(Uri uri) {
        try (Cursor cursor = getContentResolver()
                .query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                return cursor.getString(0);
            }
        } catch (RuntimeException ignored) {
        }
        return "The chosen file";
    }

    @Override
    protected void onDestroy() {
        if (popup != null) {
            popup.dismiss();
        }
        if (page != null) {
            page.destroy();
            page = null;
        }
        opener.shutdownNow();
        send("quit");
        // Returns when the library's thread has ended and the save file is written.
        super.onDestroy();
        try {
            commands.close();
        } catch (IOException ignored) {
        }
        synchronized (told) {
            for (ParcelFileDescriptor file : files) {
                try {
                    file.close();
                } catch (IOException ignored) {
                }
            }
        }
        System.exit(0);
    }
}
