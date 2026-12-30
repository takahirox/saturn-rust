package org.saturnrust.player;

import android.app.NativeActivity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.system.Os;
import java.util.ArrayList;

/**
 * The activity the player's library runs in, in a process of its own.
 *
 * Started by {@link LauncherActivity} it opens the BIOS and the disc a
 * person chose and leaves the player's arguments, with the open descriptors
 * in place of file names, in the environment variable the library reads
 * (native/src/android.rs). Started without them, as over adb for a
 * measurement, it adds nothing and the library reads args.txt.
 *
 * The process ends with the activity: a run starts in a new one, and the
 * memory of the last is given back at once.
 */
public final class PlayerActivity extends NativeActivity {
    static final String BIOS = "org.saturnrust.player.BIOS";
    static final String DISC = "org.saturnrust.player.DISC";
    /** The save file, in the external files directory beside the report. */
    static final String SAVE = "console.sav";

    private final ArrayList<ParcelFileDescriptor> files = new ArrayList<>();

    @Override
    protected void onCreate(Bundle state) {
        Intent intent = getIntent();
        String bios = intent.getStringExtra(BIOS), disc = intent.getStringExtra(DISC);
        if (bios != null && disc != null) {
            String arguments;
            try {
                arguments = "fd:" + open(bios) + " fd:" + open(disc) + " --save " + SAVE;
            } catch (Exception error) {
                // Words the library refuses, so that its report carries the reason.
                arguments = "--cannot-open \"" + String.valueOf(error.getMessage()).replace('"', '\'') + "\"";
            }
            try {
                // Before the library is loaded, which super.onCreate does.
                Os.setenv("SATURN_ARGUMENTS", arguments, true);
            } catch (Exception error) {
                throw new IllegalStateException(error);
            }
        }
        super.onCreate(state);
    }

    private int open(String uri) throws Exception {
        ParcelFileDescriptor file = getContentResolver().openFileDescriptor(Uri.parse(uri), "r");
        if (file == null) {
            throw new java.io.FileNotFoundException(uri);
        }
        files.add(file);
        return file.getFd();
    }

    @Override
    protected void onDestroy() {
        // Returns when the library's thread has ended and its report is written.
        super.onDestroy();
        for (ParcelFileDescriptor file : files) {
            try {
                file.close();
            } catch (java.io.IOException ignored) {
            }
        }
        System.exit(0);
    }
}
