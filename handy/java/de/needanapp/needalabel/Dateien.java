package de.needanapp.needalabel;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import android.widget.Toast;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Dateien über die System-Dateiauswahl (Storage Access Framework). Öffnen kopiert die gewählte
 * Datei in den Zwischenspeicher der App, Speichern kopiert eine fertige Datei an die gewählte
 * Stelle. Die Rust-Seite fragt das Ergebnis mit {@link #ergebnis()} ab, bis es vorliegt.
 */
public final class Dateien {
    private Dateien() {
    }

    private static final int OEFFNEN = 7301;
    private static final int SPEICHERN = 7302;

    /** 0 kein Auftrag, 1 läuft, 2 fertig, 3 abgebrochen, 4 Fehler */
    private static int stand;
    private static String pfad = "";
    private static String name = "";
    private static String adresse = "";
    private static String fehler = "";
    /** Beim Speichern: die fertige Datei, die an die gewählte Stelle kommt */
    private static String quelle = "";

    private static synchronized void setzen(int s, String p, String n, String a, String f) {
        stand = s;
        pfad = p;
        name = n;
        adresse = a;
        fehler = f;
    }

    /**
     * Ergebnis abholen: {@code null}, solange die Auswahl läuft; sonst {Stand, Pfad, Name,
     * Adresse, Fehler} mit Stand "nichts", "fertig", "abbruch" oder "fehler". Danach ist der
     * Auftrag erledigt.
     */
    public static synchronized String[] ergebnis() {
        if (stand == 1) {
            return null;
        }
        String s = stand == 2 ? "fertig" : stand == 3 ? "abbruch" : stand == 4 ? "fehler" : "nichts";
        String[] r = new String[] {s, pfad, name, adresse, fehler};
        setzen(0, "", "", "", "");
        return r;
    }

    /** Datei wählen lassen; {@code arten} sind MIME-Typen wie "image/*" oder "application/pdf". */
    public static synchronized void oeffnen(final Activity a, final String[] arten) {
        setzen(1, "", "", "", "");
        a.runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType(arten.length == 1 ? arten[0] : "*/*");
            if (arten.length > 1) {
                i.putExtra(Intent.EXTRA_MIME_TYPES, arten);
            }
            starten(a, i, OEFFNEN);
        });
    }

    /** Die fertige Datei {@code datei} unter einem gewählten Namen und Ort ablegen lassen. */
    public static synchronized void speichern(final Activity a, final String datei, final String vorschlag, final String art) {
        setzen(1, "", "", "", "");
        quelle = datei;
        a.runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType(art);
            i.putExtra(Intent.EXTRA_TITLE, vorschlag);
            starten(a, i, SPEICHERN);
        });
    }

    private static void starten(Activity a, Intent i, int auftrag) {
        try {
            a.startActivityForResult(i, auftrag);
        } catch (ActivityNotFoundException e) {
            setzen(4, "", "", "", "Auf diesem Gerät gibt es keine Dateiauswahl.");
        } catch (RuntimeException e) {
            setzen(4, "", "", "", "Dateiauswahl lässt sich nicht öffnen: " + e.getMessage());
        }
    }

    /** Rückgabe der Dateiauswahl (aus {@link Haupt#onActivityResult}). */
    static void zurueck(final Activity a, final int auftrag, int ergebnis, final Intent daten) {
        if (auftrag != OEFFNEN && auftrag != SPEICHERN) {
            return;
        }
        final Uri u = daten == null ? null : daten.getData();
        if (ergebnis != Activity.RESULT_OK || u == null) {
            setzen(3, "", "", "", "");
            return;
        }
        final int rechte = daten.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        // Kopieren kann bei großen Dateien oder Cloud-Speichern dauern: nicht auf dem UI-Faden
        new Thread(() -> {
            try {
                try {
                    // Zum späteren Neu-Einlesen und Bearbeiten (Tabellen, Vorlagen) die Freigabe behalten
                    a.getContentResolver().takePersistableUriPermission(u, rechte);
                } catch (RuntimeException e) {
                    // nicht jeder Anbieter erlaubt das; dann gilt die Freigabe bis zum Neustart
                }
                if (auftrag == OEFFNEN) {
                    String n = anzeigename(a, u);
                    String p = holen(a, u.toString(), n);
                    setzen(2, p, n, u.toString(), "");
                } else {
                    try (InputStream ein = new FileInputStream(quelle); OutputStream aus = schreibstrom(a, u)) {
                        kopieren(ein, aus);
                    }
                    setzen(2, "", anzeigename(a, u), u.toString(), "");
                }
            } catch (IOException | RuntimeException e) {
                setzen(4, "", "", "", e.getMessage() == null ? e.toString() : e.getMessage());
            }
        }).start();
    }

    private static OutputStream schreibstrom(Activity a, Uri u) throws FileNotFoundException {
        try {
            // "wt" kürzt eine vorhandene Datei; nicht jeder Anbieter kennt den Modus
            return a.getContentResolver().openOutputStream(u, "wt");
        } catch (FileNotFoundException | IllegalArgumentException | UnsupportedOperationException e) {
            return a.getContentResolver().openOutputStream(u, "w");
        }
    }

    /**
     * Eine schon einmal gewählte Datei (content-Adresse) erneut in den Zwischenspeicher holen
     * (Tabelle neu einlesen); liefert den Pfad der Kopie.
     */
    public static String holen(Activity a, String adresse, String name) throws IOException {
        File ordner = new File(a.getCacheDir(), "dateien");
        if (!ordner.isDirectory() && !ordner.mkdirs()) {
            throw new IOException("Zwischenspeicher lässt sich nicht anlegen");
        }
        String sicher = name.replaceAll("[/\\\\:*?\"<>|\\p{Cntrl}]", "_").trim();
        if (sicher.isEmpty() || sicher.startsWith(".")) {
            sicher = "datei" + sicher;
        }
        File ziel = new File(ordner, sicher);
        try (InputStream ein = a.getContentResolver().openInputStream(Uri.parse(adresse));
             OutputStream aus = new FileOutputStream(ziel)) {
            if (ein == null) {
                throw new IOException("Datei lässt sich nicht lesen");
            }
            kopieren(ein, aus);
        } catch (SecurityException e) {
            throw new IOException("Kein Zugriff mehr auf „" + name + "“ – bitte neu wählen");
        }
        return ziel.getAbsolutePath();
    }

    private static void kopieren(InputStream ein, OutputStream aus) throws IOException {
        if (aus == null) {
            throw new IOException("Ziel lässt sich nicht schreiben");
        }
        byte[] puffer = new byte[65536];
        int n;
        while ((n = ein.read(puffer)) > 0) {
            aus.write(puffer, 0, n);
        }
    }

    private static String anzeigename(Activity a, Uri u) {
        try (Cursor c = a.getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) {
                return c.getString(0);
            }
        } catch (RuntimeException e) {
            // ohne Namen weiter
        }
        String s = u.getLastPathSegment();
        return s == null ? "Datei" : s.substring(s.lastIndexOf('/') + 1);
    }

    /** Datei mit einer anderen App ansehen oder bearbeiten (z. B. die Tabelle im Tabellenprogramm). */
    public static void anzeigen(final Activity a, final String adresse, final String art) {
        a.runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_VIEW);
            i.setDataAndType(Uri.parse(adresse), art);
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            try {
                try {
                    a.startActivity(i);
                } catch (SecurityException e) {
                    // nur Lesefreigabe: dann eben nur zum Ansehen
                    i.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    a.startActivity(i);
                }
            } catch (ActivityNotFoundException e) {
                Toast.makeText(a, "Keine App zum Öffnen dieser Datei gefunden.", Toast.LENGTH_LONG).show();
            } catch (RuntimeException e) {
                Toast.makeText(a, "Datei lässt sich nicht öffnen: " + e.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
    }
}
