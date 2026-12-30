package org.saturnrust.player;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Locale;
import org.json.JSONObject;

/**
 * What a person sees first: the BIOS and the disc are chosen with the
 * system's file picker and the player is started with them. The choices are
 * kept, with the permission to read the files, until others are made.
 * Nothing is copied: the player reads the files where they are.
 */
public final class LauncherActivity extends Activity {
    private static final int PICK_BIOS = 1, PICK_DISC = 2, PLAY = 3;
    private static final String[] KEYS = {null, "bios", "disc"};
    /** A Saturn BIOS image is 512 KiB. */
    private static final long BIOS_LENGTH = 512 * 1024;

    private SharedPreferences preferences;
    private final TextView[] names = new TextView[3];
    private TextView message;
    private Button start;
    private boolean japanese;

    private String text(String english, String inJapanese) {
        return japanese ? inJapanese : english;
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        preferences = getSharedPreferences("launcher", MODE_PRIVATE);
        japanese = Locale.getDefault().getLanguage().equals("ja");
        float density = getResources().getDisplayMetrics().density;
        int gap = Math.round(16 * density);

        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(gap, gap, gap, gap);

        // The title is the theme's bar.
        TextView about = new TextView(this);
        about.setText(text(
                "Choose your own BIOS file and a disc image (CHD or ISO). Nothing is included.",
                "お手持ちのBIOSファイルとディスクイメージ（CHDまたはISO）を選んでください。どちらも付属していません。"));
        about.setPadding(0, 0, 0, gap);
        column.addView(about);

        row(column, PICK_BIOS, "BIOS", gap);
        row(column, PICK_DISC, text("Disc", "ディスク"), gap);

        start = new Button(this);
        start.setText(text("Start", "開始"));
        // No lambdas: the platform's library has not what javac needs for them.
        start.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                play();
            }
        });
        column.addView(start);

        TextView help = new TextView(this);
        help.setText(text(
                "Back ends the game and returns here. The console's save data is kept.",
                "「戻る」でゲームを終了してこの画面に戻ります。本体のセーブデータは保存されます。"));
        help.setPadding(0, gap, 0, 0);
        column.addView(help);

        message = new TextView(this);
        message.setPadding(0, gap, 0, 0);
        message.setTextIsSelectable(true);
        column.addView(message);

        ScrollView scroll = new ScrollView(this);
        // Clear of the system's bars; the column keeps its own padding.
        scroll.setFitsSystemWindows(true);
        scroll.addView(column);
        setContentView(scroll);
        refresh();
    }

    private void row(LinearLayout column, final int which, String label, int gap) {
        TextView heading = new TextView(this);
        heading.setText(label);
        heading.setTextSize(18);
        column.addView(heading);

        LinearLayout line = new LinearLayout(this);
        line.setOrientation(LinearLayout.HORIZONTAL);
        line.setGravity(Gravity.CENTER_VERTICAL);
        line.setPadding(0, 0, 0, gap);
        TextView name = new TextView(this);
        names[which] = name;
        line.addView(name, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        Button choose = new Button(this);
        choose.setText(text("Choose", "選ぶ"));
        choose.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.setType("*/*");
                startActivityForResult(intent, which);
            }
        });
        line.addView(choose);
        column.addView(line);
    }

    private void refresh() {
        boolean both = true;
        for (int which = PICK_BIOS; which <= PICK_DISC; which++) {
            String name = preferences.getString(KEYS[which] + ".name", null);
            names[which].setText(name != null ? name : text("Not chosen", "未選択"));
            both &= preferences.getString(KEYS[which], null) != null;
        }
        start.setEnabled(both);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PLAY) {
            report();
            return;
        }
        if (result != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        if (request == PICK_BIOS) {
            // Said here: the player would say it only after it has read the disc.
            long length = length(uri);
            if (length >= 0 && length != BIOS_LENGTH) {
                message.setText(name(uri) + "\n" + text(
                        "This is not a Saturn BIOS image: one is 512 KB.",
                        "これはサターンのBIOSではありません（BIOSは512KBです）。"));
                return;
            }
        }
        String key = KEYS[request], before = preferences.getString(key, null);
        try {
            getContentResolver().takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } catch (SecurityException error) {
            // A provider that grants for this session only: usable until the program ends.
        }
        String other = preferences.getString(KEYS[PICK_BIOS + PICK_DISC - request], null);
        if (before != null && !before.equals(uri.toString()) && !before.equals(other)) {
            try {
                getContentResolver().releasePersistableUriPermission(
                        Uri.parse(before), Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (SecurityException error) {
                // It was not kept.
            }
        }
        preferences.edit().putString(key, uri.toString()).putString(key + ".name", name(uri)).apply();
        message.setText("");
        refresh();
    }

    private String name(Uri uri) {
        try (Cursor cursor = getContentResolver().query(
                uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                return cursor.getString(0);
            }
        } catch (Exception error) {
            // A provider without names.
        }
        return String.valueOf(uri.getLastPathSegment());
    }

    /** A file's length, or -1 where its provider does not tell. */
    private long length(Uri uri) {
        try (android.os.ParcelFileDescriptor file = getContentResolver().openFileDescriptor(uri, "r")) {
            return file == null ? -1 : file.getStatSize();
        } catch (Exception error) {
            return -1;
        }
    }

    private void play() {
        String bios = preferences.getString(KEYS[PICK_BIOS], null);
        String disc = preferences.getString(KEYS[PICK_DISC], null);
        // A file that has gone, or whose permission has, is said here and not in the player.
        for (int which = PICK_BIOS; which <= PICK_DISC; which++) {
            String uri = which == PICK_BIOS ? bios : disc;
            try {
                getContentResolver().openFileDescriptor(Uri.parse(uri), "r").close();
            } catch (Exception error) {
                message.setText(text("Cannot open ", "開けません: ")
                        + preferences.getString(KEYS[which] + ".name", "") + "\n"
                        + text("Choose it again.", "もう一度選んでください。"));
                return;
            }
        }
        message.setText("");
        Intent intent = new Intent(this, PlayerActivity.class);
        intent.putExtra(PlayerActivity.BIOS, bios);
        intent.putExtra(PlayerActivity.DISC, disc);
        startActivityForResult(intent, PLAY);
    }

    /** What the last run left: its failure, if it failed. */
    private void report() {
        File directory = getExternalFilesDir(null);
        if (directory == null) {
            return;
        }
        try {
            byte[] bytes = Files.readAllBytes(new File(directory, "report.json").toPath());
            String error = new JSONObject(new String(bytes, StandardCharsets.UTF_8)).optString("error", "");
            message.setText(error.isEmpty() ? "" : text("The game stopped: ", "ゲームが停止しました: ") + error);
        } catch (Exception error) {
            message.setText("");
        }
    }
}
