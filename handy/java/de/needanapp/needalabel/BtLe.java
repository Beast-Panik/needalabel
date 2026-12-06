package de.needanapp.needalabel;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothGatt;
import android.bluetooth.BluetoothGattCallback;
import android.bluetooth.BluetoothGattCharacteristic;
import android.bluetooth.BluetoothGattDescriptor;
import android.bluetooth.BluetoothGattService;
import android.bluetooth.BluetoothProfile;
import android.bluetooth.BluetoothStatusCodes;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.os.Build;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.Collections;
import java.util.UUID;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.Semaphore;
import java.util.concurrent.TimeUnit;

/**
 * Bluetooth-LE-Verbindung (GATT) zu einem NIIMBOT-Drucker, ohne Koppeln. Der Drucker hat ein
 * Merkmal für beide Richtungen: Antworten kommen als Benachrichtigungen, Anfragen werden ohne
 * Antwort geschrieben. Android erlaubt je Verbindung nur einen GATT-Vorgang zur Zeit, darum
 * wartet jedes Schreiben auf die Bestätigung des vorigen.
 */
public final class BtLe {
    static final UUID DIENST = UUID.fromString("e7810a71-73ae-499d-8c15-faa9aef0c3f2");
    static final UUID MERKMAL = UUID.fromString("bef8d6c9-9c21-4c9e-b632-bd58c1009f9f");
    private static final UUID CCCD = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb");
    private static final String NORM_ENDUNG = "-0000-1000-8000-00805f9b34fb";

    private final LinkedBlockingQueue<byte[]> eingang = new LinkedBlockingQueue<>();
    private final Semaphore schreibfrei = new Semaphore(1);
    private final CountDownLatch verbunden = new CountDownLatch(1);
    private final CountDownLatch dienste = new CountDownLatch(1);
    private final CountDownLatch beschrieben = new CountDownLatch(1);
    private final CountDownLatch mtuDa = new CountDownLatch(1);
    private volatile boolean getrennt;
    private volatile int schreibStatus = BluetoothGatt.GATT_SUCCESS;
    private volatile int mtu = 23;
    private BluetoothGatt gatt;
    private BluetoothGattCharacteristic merkmal;

    private final BluetoothGattCallback rueckruf = new BluetoothGattCallback() {
        @Override
        public void onConnectionStateChange(BluetoothGatt g, int status, int neu) {
            if (neu == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
                verbunden.countDown();
            } else if (neu == BluetoothProfile.STATE_DISCONNECTED) {
                getrennt = true;
                // Wartende nicht hängen lassen
                verbunden.countDown();
                dienste.countDown();
                beschrieben.countDown();
                mtuDa.countDown();
                schreibfrei.release();
            }
        }

        @Override
        public void onServicesDiscovered(BluetoothGatt g, int status) {
            dienste.countDown();
        }

        @Override
        public void onDescriptorWrite(BluetoothGatt g, BluetoothGattDescriptor d, int status) {
            beschrieben.countDown();
        }

        @Override
        public void onMtuChanged(BluetoothGatt g, int neu, int status) {
            if (status == BluetoothGatt.GATT_SUCCESS) {
                mtu = neu;
            }
            mtuDa.countDown();
        }

        @Override
        public void onCharacteristicWrite(BluetoothGatt g, BluetoothGattCharacteristic c, int status) {
            schreibStatus = status;
            schreibfrei.release();
        }

        // ab Android 13
        @Override
        public void onCharacteristicChanged(BluetoothGatt g, BluetoothGattCharacteristic c, byte[] wert) {
            if (wert != null && wert.length > 0) {
                eingang.add(wert.clone());
            }
        }

        // bis Android 12
        @Override
        @SuppressWarnings("deprecation")
        public void onCharacteristicChanged(BluetoothGatt g, BluetoothGattCharacteristic c) {
            byte[] wert = c.getValue();
            if (wert != null && wert.length > 0) {
                eingang.add(wert.clone());
            }
        }
    };

    private BtLe() {
    }

    /** Drucker mit dieser Adresse suchen (höchstens {@code sucheMs}) und verbinden. */
    public static BtLe verbinden(Context ctx, String mac, int sucheMs) throws IOException {
        BluetoothAdapter a = Bruecke.adapter(ctx);
        if (!Bruecke.darfVerbinden(ctx)) {
            throw new IOException("needalabel darf Bluetooth nicht nutzen – bitte „Geräte in der Nähe“ erlauben");
        }
        String adresse = mac.trim().toUpperCase();
        if (!BluetoothAdapter.checkBluetoothAddress(adresse)) {
            throw new IOException("ungültige Bluetooth-Adresse " + mac);
        }
        try {
            a.cancelDiscovery();
        } catch (SecurityException e) {
            // ohne Suchrecht läuft auch keine Suche
        }
        // Erst kurz suchen: so kennt Android die Art der Adresse (öffentlich oder zufällig)
        BluetoothDevice d = finden(a, ctx, adresse, sucheMs);
        if (d == null) {
            d = a.getRemoteDevice(adresse);
        }
        BtLe b = new BtLe();
        try {
            b.oeffnen(ctx, d, adresse);
            return b;
        } catch (IOException | RuntimeException e) {
            b.schliessen();
            throw e instanceof SecurityException ? new IOException("Bluetooth-Berechtigung fehlt") : e instanceof IOException
                    ? (IOException) e : new IOException(e.toString());
        }
    }

    private static BluetoothDevice finden(BluetoothAdapter a, Context ctx, String adresse, int ms) {
        if (ms <= 0 || !Bruecke.darfSuchen(ctx)) {
            return null;
        }
        BluetoothLeScanner s = a.getBluetoothLeScanner();
        if (s == null) {
            return null;
        }
        final BluetoothDevice[] gefunden = new BluetoothDevice[1];
        final CountDownLatch da = new CountDownLatch(1);
        ScanCallback cb = new ScanCallback() {
            @Override
            public void onScanResult(int typ, ScanResult r) {
                gefunden[0] = r.getDevice();
                da.countDown();
            }
        };
        ScanFilter f = new ScanFilter.Builder().setDeviceAddress(adresse).build();
        ScanSettings st = new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build();
        try {
            s.startScan(Collections.singletonList(f), st, cb);
            da.await(ms, TimeUnit.MILLISECONDS);
        } catch (SecurityException | IllegalArgumentException | InterruptedException e) {
            // dann ohne Suche versuchen
        } finally {
            try {
                s.stopScan(cb);
            } catch (Exception e) {
                // egal
            }
        }
        return gefunden[0];
    }

    private void oeffnen(Context ctx, BluetoothDevice d, String adresse) throws IOException {
        gatt = d.connectGatt(ctx.getApplicationContext(), false, rueckruf, BluetoothDevice.TRANSPORT_LE);
        if (gatt == null) {
            throw new IOException("Bluetooth LE ließ sich nicht öffnen");
        }
        warten(verbunden, 20000, adresse + ": keine Antwort – ist der Drucker an und nicht mit der NIIMBOT-App verbunden?");
        if (getrennt) {
            throw new IOException("Verbindung zu " + adresse + " fehlgeschlagen");
        }
        // Größere Pakete aushandeln (Android 14 und neuer tut das ohnehin)
        if (gatt.requestMtu(247)) {
            try {
                mtuDa.await(3, TimeUnit.SECONDS);
            } catch (InterruptedException e) {
                // weiter mit 23
            }
        }
        if (!gatt.discoverServices()) {
            throw new IOException("Dienste des Druckers ließen sich nicht abfragen");
        }
        warten(dienste, 15000, "Der Drucker nennt seine Dienste nicht");
        merkmal = merkmalFinden(gatt);
        if (merkmal == null) {
            throw new IOException("Keine passende Bluetooth-Schnittstelle gefunden – ist das ein NIIMBOT-Drucker?");
        }
        if (!gatt.setCharacteristicNotification(merkmal, true)) {
            throw new IOException("Benachrichtigungen des Druckers ließen sich nicht einschalten");
        }
        BluetoothGattDescriptor cccd = merkmal.getDescriptor(CCCD);
        if (cccd != null) {
            boolean ok;
            byte[] an = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE;
            if (Build.VERSION.SDK_INT >= 33) {
                ok = gatt.writeDescriptor(cccd, an) == BluetoothStatusCodes.SUCCESS;
            } else {
                ok = alterDeskriptor(cccd, an);
            }
            if (ok) {
                warten(beschrieben, 5000, "Der Drucker bestätigt die Benachrichtigungen nicht");
            }
        }
        if (getrennt) {
            throw new IOException("Verbindung zu " + adresse + " gleich wieder getrennt");
        }
    }

    @SuppressWarnings("deprecation")
    private boolean alterDeskriptor(BluetoothGattDescriptor d, byte[] wert) {
        d.setValue(wert);
        return gatt.writeDescriptor(d);
    }

    /** Das Merkmal des Druckers; sonst das erste mit Benachrichtigung und Schreiben ohne Antwort. */
    private static BluetoothGattCharacteristic merkmalFinden(BluetoothGatt g) {
        BluetoothGattService s = g.getService(DIENST);
        if (s != null && s.getCharacteristic(MERKMAL) != null) {
            return s.getCharacteristic(MERKMAL);
        }
        for (BluetoothGattService d : g.getServices()) {
            if (d.getUuid().toString().endsWith(NORM_ENDUNG)) {
                continue;
            }
            for (BluetoothGattCharacteristic c : d.getCharacteristics()) {
                int p = c.getProperties();
                if ((p & BluetoothGattCharacteristic.PROPERTY_NOTIFY) != 0
                        && (p & BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE) != 0) {
                    return c;
                }
            }
        }
        return null;
    }

    private void warten(CountDownLatch l, int ms, String text) throws IOException {
        try {
            if (!l.await(ms, TimeUnit.MILLISECONDS)) {
                throw new IOException(text);
            }
        } catch (InterruptedException e) {
            throw new IOException(text);
        }
    }

    /** Größte Schreibmenge je Paket */
    public int schreibgroesse() {
        return Math.max(20, mtu - 3);
    }

    public void senden(byte[] daten) throws IOException {
        int n = schreibgroesse();
        for (int i = 0; i < daten.length; i += n) {
            byte[] stueck = java.util.Arrays.copyOfRange(daten, i, Math.min(daten.length, i + n));
            schreiben(stueck);
        }
    }

    private void schreiben(byte[] stueck) throws IOException {
        for (int versuch = 0; ; versuch++) {
            if (getrennt) {
                throw new IOException("Bluetooth-LE-Verbindung getrennt");
            }
            try {
                if (!schreibfrei.tryAcquire(5, TimeUnit.SECONDS)) {
                    throw new IOException("Der Drucker nimmt keine Daten an");
                }
            } catch (InterruptedException e) {
                throw new IOException("unterbrochen");
            }
            if (getrennt) {
                schreibfrei.release();
                throw new IOException("Bluetooth-LE-Verbindung getrennt");
            }
            boolean ok;
            try {
                ok = schreibenEinmal(stueck);
            } catch (SecurityException e) {
                schreibfrei.release();
                throw new IOException("Bluetooth-Berechtigung fehlt");
            }
            if (ok) {
                return;
            }
            // Stapel des Systems voll: kurz warten und noch einmal
            schreibfrei.release();
            if (versuch >= 50) {
                throw new IOException("Bluetooth ist ausgelastet, Schreiben zum Drucker scheitert");
            }
            try {
                Thread.sleep(10);
            } catch (InterruptedException e) {
                throw new IOException("unterbrochen");
            }
        }
    }

    @SuppressWarnings("deprecation")
    private boolean schreibenEinmal(byte[] stueck) {
        int art = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE;
        if (Build.VERSION.SDK_INT >= 33) {
            return gatt.writeCharacteristic(merkmal, stueck, art) == BluetoothStatusCodes.SUCCESS;
        }
        merkmal.setWriteType(art);
        merkmal.setValue(stueck);
        return gatt.writeCharacteristic(merkmal);
    }

    /** Wartet höchstens {@code ms} auf Daten; leer bei Zeitablauf. */
    public byte[] lesen(int ms) throws IOException {
        byte[] erst;
        try {
            erst = eingang.poll(Math.max(ms, 0), TimeUnit.MILLISECONDS);
        } catch (InterruptedException e) {
            erst = null;
        }
        if (erst == null) {
            if (getrennt) {
                throw new IOException("Bluetooth-LE-Verbindung getrennt");
            }
            return new byte[0];
        }
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        b.write(erst, 0, erst.length);
        byte[] mehr;
        while ((mehr = eingang.poll()) != null) {
            b.write(mehr, 0, mehr.length);
        }
        return b.toByteArray();
    }

    /** Wartet, bis das letzte Paket bestätigt ist. */
    public void abwarten(int hoechstensMs) {
        try {
            if (schreibfrei.tryAcquire(Math.max(hoechstensMs, 0), TimeUnit.MILLISECONDS)) {
                schreibfrei.release();
            }
        } catch (InterruptedException e) {
            // weiter
        }
    }

    public void schliessen() {
        BluetoothGatt g = gatt;
        if (g == null) {
            return;
        }
        try {
            g.disconnect();
            g.close();
        } catch (SecurityException e) {
            // ohne Recht keine Verbindung
        }
        getrennt = true;
        gatt = null;
    }
}
