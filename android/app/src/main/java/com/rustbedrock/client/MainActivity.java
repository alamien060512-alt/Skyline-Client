package com.rustbedrock.client;

import android.Manifest;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.util.Log;
import android.view.View;
import android.widget.Toast;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

/** Java half of src/platform/android.rs: intents, pickers and system bars. */
public final class MainActivity extends NativeActivity {
    private static final String TAG = "RustBedrock";
    private static final int PICK = 1;
    private static final int SAVE = 2;
    private static final String STATE_SAVE = "pendingSave";

    static {
        // NativeActivity loads the library too, but only this makes nativeOpen resolvable.
        System.loadLibrary("rustbedrock");
    }

    private String pendingSave;

    /** Receives a minecraft:// or rustbedrock:// URI, or the path of a copied file. */
    private static native void nativeOpen(String what);

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state == null) {
            clear(incoming());
            handle(getIntent());
        } else {
            pendingSave = state.getString(STATE_SAVE);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handle(intent);
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putString(STATE_SAVE, pendingSave);
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    private void handle(Intent intent) {
        if (intent == null) {
            return;
        }
        Uri uri = intent.getData();
        if (uri != null && ("minecraft".equalsIgnoreCase(uri.getScheme()) || "rustbedrock".equalsIgnoreCase(uri.getScheme()))) {
            nativeOpen(uri.toString());
            return;
        }
        // Launchers such as Flarial may pass the desktop flags as extras.
        String server = intent.getStringExtra("server");
        if (server != null) {
            Uri.Builder b = new Uri.Builder().scheme("rustbedrock").authority("connect").appendQueryParameter("serverUrl", server);
            int port = intent.getIntExtra("port", 0);
            String text = port > 0 ? String.valueOf(port) : intent.getStringExtra("port");
            if (text != null) {
                b.appendQueryParameter("serverPort", text);
            }
            nativeOpen(b.build().toString());
        }
    }

    // ---- called from Rust ----------------------------------------------------------------------

    public void openUrl(String url) {
        start(new Intent(Intent.ACTION_VIEW, Uri.parse(url)), 0);
    }

    public void showMessage(String text) {
        runOnUiThread(() -> Toast.makeText(this, text, Toast.LENGTH_LONG).show());
    }

    public void pickFiles() {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        start(i, PICK);
    }

    public void saveAs(String path, String name) {
        runOnUiThread(() -> {
            pendingSave = path;
            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("application/octet-stream").putExtra(Intent.EXTRA_TITLE, name);
            start(i, SAVE);
        });
    }

    public void requestStorage() {
        if (Build.VERSION.SDK_INT >= 30) {
            start(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:" + getPackageName())), 0);
        } else {
            runOnUiThread(() -> requestPermissions(
                    new String[] {Manifest.permission.READ_EXTERNAL_STORAGE, Manifest.permission.WRITE_EXTERNAL_STORAGE}, 0));
        }
    }

    private void start(Intent intent, int request) {
        runOnUiThread(() -> {
            try {
                if (request == 0) {
                    startActivity(intent);
                } else {
                    startActivityForResult(intent, request);
                }
            } catch (ActivityNotFoundException e) {
                Log.w(TAG, "no app for " + intent.getAction(), e);
                Toast.makeText(this, "No app on this device can do that", Toast.LENGTH_LONG).show();
            }
        });
    }

    // ---- results -------------------------------------------------------------------------------

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        String source = pendingSave;
        if (request == SAVE) {
            pendingSave = null;
        }
        if (result != RESULT_OK || data == null) {
            return;
        }
        if (request == PICK) {
            List<Uri> uris = new ArrayList<>();
            ClipData clip = data.getClipData();
            if (clip != null) {
                for (int i = 0; i < clip.getItemCount(); i++) {
                    uris.add(clip.getItemAt(i).getUri());
                }
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
            new Thread(() -> uris.forEach(this::importFile)).start();
        } else if (request == SAVE && source != null && data.getData() != null) {
            Uri target = data.getData();
            new Thread(() -> {
                try (InputStream in = new FileInputStream(source); OutputStream out = getContentResolver().openOutputStream(target, "wt")) {
                    if (out == null) {
                        throw new IOException("no output stream");
                    }
                    copy(in, out);
                    showMessage("Saved");
                } catch (IOException | SecurityException e) {
                    Log.e(TAG, "save", e);
                    showMessage("Could not save: " + e.getMessage());
                }
            }).start();
        }
    }

    private File incoming() {
        return new File(getCacheDir(), "incoming");
    }

    /** Copies picked content into private storage because native code needs a real path. */
    private void importFile(Uri uri) {
        if (!ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            return;
        }
        // Only the last path segment is used, so a provider cannot choose the folder.
        String name = new File(displayName(uri)).getName();
        File dir = new File(incoming(), UUID.randomUUID().toString());
        if (name.isEmpty() || name.equals(".") || name.equals("..") || !dir.mkdirs()) {
            return;
        }
        File out = new File(dir, name);
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream o = new FileOutputStream(out)) {
            if (in == null) {
                throw new IOException("no input stream");
            }
            copy(in, o);
        } catch (IOException | SecurityException e) {
            Log.e(TAG, "import", e);
            showMessage("Could not read " + name);
            return;
        }
        nativeOpen(out.getAbsolutePath());
    }

    private String displayName(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) {
                return c.getString(0);
            }
        }
        String last = uri.getLastPathSegment();
        return last == null ? "file" : last;
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        byte[] buffer = new byte[1 << 16];
        for (int n; (n = in.read(buffer)) > 0; ) {
            out.write(buffer, 0, n);
        }
    }

    private static void clear(File f) {
        File[] children = f.listFiles();
        if (children != null) {
            for (File c : children) {
                clear(c);
            }
        }
        f.delete();
    }
}
