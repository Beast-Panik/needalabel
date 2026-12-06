package de.needanapp.needalabel;

import android.app.Activity;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.widget.Toast;

import java.io.IOException;
import java.util.ArrayList;

/** Bluetooth-Berechtigungen und Gerätesuche für needalabel. */
public final class Bruecke {
    private Bruecke() {
    }

    static BluetoothAdapter adapter(Context c) throws IOException {
        BluetoothManager m = (BluetoothManager) c.getSystemService(Context.BLUETOOTH_SERVICE);
        BluetoothAdapter a = m == null ? null : m.getAdapter();
        if (a == null) {
            throw new IOException("Dieses Gerät hat kein Bluetooth");
        }
        if (!a.isEnabled()) {
            throw new IOException("Bluetooth ist ausgeschaltet");
        }
        return a;
    }

    private static boolean hat(Context c, String recht) {
        return c.checkSelfPermission(recht) == PackageManager.PERMISSION_GRANTED;
    }

    private static String[] rechte() {
        if (Build.VERSION.SDK_INT >= 31) {
            return new String[] {"android.permission.BLUETOOTH_CONNECT", "android.permission.BLUETOOTH_SCAN"};
        }
        return new String[] {"android.permission.ACCESS_FINE_LOCATION"};
    }

    public static boolean darfVerbinden(Context c) {
        return Build.VERSION.SDK_INT < 31 || hat(c, "android.permission.BLUETOOTH_CONNECT");
    }

    public static boolean darfSuchen(Context c) {
        if (Build.VERSION.SDK_INT >= 31) {
            return hat(c, "android.permission.BLUETOOTH_SCAN");
        }
        return hat(c, "android.permission.ACCESS_FINE_LOCATION");
    }

    /** Fragt fehlende Rechte beim Nutzer an (Systemdialog). */
    public static void anfragen(final Activity a) {
        final String[] r = rechte();
        boolean alle = true;
        for (String p : r) {
            if (!hat(a, p)) {
                alle = false;
            }
        }
        if (!alle) {
            a.runOnUiThread(() -> a.requestPermissions(r, 1));
        }
    }

    // ------------------------------------------------------------ Links

    /** Öffnet eine Web-Adresse im Browser (auf dem UI-Faden); Fehler zeigt ein Toast. */
    public static void oeffnen(final Activity a, final String adresse) {
        a.runOnUiThread(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(adresse));
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                a.startActivity(i);
            } catch (ActivityNotFoundException e) {
                Toast.makeText(a, "Kein Programm zum Öffnen von Links gefunden.", Toast.LENGTH_SHORT).show();
            } catch (RuntimeException e) {
                Toast.makeText(a, "Link lässt sich nicht öffnen: " + e.getMessage(), Toast.LENGTH_SHORT).show();
            }
        });
    }

    // ------------------------------------------------------------ Suche

    private static final ArrayList<String> gefunden = new ArrayList<>();
    private static volatile boolean laeuft;
    private static BroadcastReceiver empfaenger;

    private static BluetoothLeScanner leScanner;
    private static ScanCallback leRueckruf;
    private static final Handler haupt = new Handler(Looper.getMainLooper());
    private static final Runnable leEnde = Bruecke::leBeenden;

    /**
     * Startet die Suche; liefert "" oder einen Fehlertext. Mit {@code le} sucht sie nach
     * Bluetooth-LE-Druckern (NIIMBOT), sonst nach klassischen (SPP).
     */
    public static synchronized String sucheStarten(final Activity a, boolean le) {
        BluetoothAdapter ad;
        try {
            ad = adapter(a);
        } catch (IOException e) {
            return e.getMessage();
        }
        if (!darfSuchen(a) || !darfVerbinden(a)) {
            anfragen(a);
            return "Bitte erst „Geräte in der Nähe“ erlauben, dann noch einmal suchen.";
        }
        gefunden.clear();
        if (le) {
            return leStarten(ad);
        }
        leBeenden();
        try {
            for (BluetoothDevice d : ad.getBondedDevices()) {
                merken(d);
            }
        } catch (SecurityException e) {
            // ohne Recht keine gekoppelten Geräte
        }
        if (empfaenger == null) {
            empfaenger = new BroadcastReceiver() {
                @Override
                public void onReceive(Context c, Intent i) {
                    if (BluetoothDevice.ACTION_FOUND.equals(i.getAction())) {
                        BluetoothDevice d = i.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE);
                        if (d != null) {
                            merken(d);
                        }
                    } else if (BluetoothAdapter.ACTION_DISCOVERY_FINISHED.equals(i.getAction())) {
                        klassischFertig(c);
                    }
                }
            };
            IntentFilter f = new IntentFilter();
            f.addAction(BluetoothDevice.ACTION_FOUND);
            f.addAction(BluetoothAdapter.ACTION_DISCOVERY_FINISHED);
            Context app = a.getApplicationContext();
            if (Build.VERSION.SDK_INT >= 33) {
                app.registerReceiver(empfaenger, f, Context.RECEIVER_EXPORTED);
            } else {
                app.registerReceiver(empfaenger, f);
            }
        }
        try {
            ad.cancelDiscovery();
            laeuft = ad.startDiscovery();
        } catch (SecurityException e) {
            return "Bluetooth-Berechtigung fehlt";
        }
        return laeuft ? "" : "Die Bluetooth-Suche ließ sich nicht starten";
    }

    /**
     * Ende der klassischen Suche. Das Ende einer eben abgebrochenen Suche kommt erst nach dem
     * Start der neuen an, darum nur beenden, wenn wirklich nichts mehr sucht.
     */
    private static synchronized void klassischFertig(Context c) {
        if (leScanner != null) {
            return;
        }
        try {
            if (adapter(c).isDiscovering()) {
                return;
            }
        } catch (Exception e) {
            // ohne Adapter sucht auch nichts
        }
        laeuft = false;
    }

    /** Bluetooth-LE-Suche, endet nach zehn Sekunden von selbst */
    private static String leStarten(BluetoothAdapter ad) {
        leBeenden();
        BluetoothLeScanner s = ad.getBluetoothLeScanner();
        if (s == null) {
            return "Bluetooth LE ist nicht verfügbar";
        }
        ScanCallback cb = new ScanCallback() {
            @Override
            public void onScanResult(int typ, ScanResult r) {
                String name = r.getScanRecord() == null ? null : r.getScanRecord().getDeviceName();
                merken(r.getDevice(), name);
            }
        };
        try {
            s.startScan(null, new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build(), cb);
        } catch (SecurityException e) {
            return "Bluetooth-Berechtigung fehlt";
        }
        leScanner = s;
        leRueckruf = cb;
        laeuft = true;
        haupt.postDelayed(leEnde, 10000);
        return "";
    }

    private static synchronized void leBeenden() {
        haupt.removeCallbacks(leEnde);
        if (leScanner != null && leRueckruf != null) {
            try {
                leScanner.stopScan(leRueckruf);
            } catch (Exception e) {
                // Bluetooth schon aus
            }
        }
        leScanner = null;
        leRueckruf = null;
        laeuft = false;
    }

    private static void merken(BluetoothDevice d) {
        merken(d, null);
    }

    private static synchronized void merken(BluetoothDevice d, String bekannt) {
        String name = bekannt;
        if (name == null || name.isEmpty()) {
            try {
                name = d.getName();
            } catch (SecurityException e) {
                name = null;
            }
        }
        String adresse = d.getAddress();
        String eintrag = (name == null ? "" : name) + "\t" + adresse;
        for (int i = 0; i < gefunden.size(); i++) {
            if (gefunden.get(i).endsWith("\t" + adresse)) {
                if (name != null) {
                    gefunden.set(i, eintrag);
                }
                return;
            }
        }
        gefunden.add(eintrag);
    }

    /** Gefundene Geräte als „Name\tAdresse“. */
    public static synchronized String[] ergebnisse() {
        return gefunden.toArray(new String[0]);
    }

    public static boolean laeuft() {
        return laeuft;
    }

    public static void sucheBeenden(Context c) {
        leBeenden();
        try {
            adapter(c).cancelDiscovery();
        } catch (Exception e) {
            // egal
        }
        laeuft = false;
    }
}
