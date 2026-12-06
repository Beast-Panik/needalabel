package de.needanapp.needalabel;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothSocket;
import android.content.Context;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.reflect.Method;
import java.util.Arrays;
import java.util.UUID;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;

/**
 * Klassische Bluetooth-Verbindung (RFCOMM, Serial Port Profile) zu einem Drucker, ohne
 * Koppeln. Ein eigener Faden liest alles Ankommende in eine Warteschlange, damit Rust mit
 * Zeitgrenze lesen kann.
 */
public final class BtSpp {
    private static final UUID SPP = UUID.fromString("00001101-0000-1000-8000-00805F9B34FB");

    private final BluetoothSocket sock;
    private final InputStream ein;
    private final OutputStream aus;
    private final LinkedBlockingQueue<byte[]> eingang = new LinkedBlockingQueue<>();
    private volatile IOException fehler;
    private long gesendet;

    private BtSpp(BluetoothSocket s) throws IOException {
        sock = s;
        ein = s.getInputStream();
        aus = s.getOutputStream();
        Thread t = new Thread(this::lesefaden, "bt-spp-lesen");
        t.setDaemon(true);
        t.start();
    }

    public static BtSpp verbinden(Context ctx, String mac, int kanal) throws IOException {
        BluetoothAdapter a = Bruecke.adapter(ctx);
        if (!Bruecke.darfVerbinden(ctx)) {
            throw new IOException("needalabel darf Bluetooth nicht nutzen – bitte „Geräte in der Nähe“ erlauben");
        }
        try {
            a.cancelDiscovery();
        } catch (SecurityException e) {
            // ohne Suchrecht läuft auch keine Suche
        }
        BluetoothDevice d;
        try {
            d = a.getRemoteDevice(mac.trim().toUpperCase());
        } catch (IllegalArgumentException e) {
            throw new IOException("ungültige Bluetooth-Adresse " + mac);
        }
        IOException erster;
        // 1. über den SPP-Dienst des Druckers (Kanal per SDP)
        try {
            BluetoothSocket s = d.createInsecureRfcommSocketToServiceRecord(SPP);
            s.connect();
            return new BtSpp(s);
        } catch (SecurityException e) {
            throw new IOException("Bluetooth-Berechtigung fehlt");
        } catch (IOException e) {
            erster = e;
        }
        // 2. direkt auf dem bekannten Kanal, wie unter Linux und Windows
        if (kanal > 0) {
            try {
                Method m = d.getClass().getMethod("createInsecureRfcommSocket", int.class);
                BluetoothSocket s = (BluetoothSocket) m.invoke(d, kanal);
                s.connect();
                return new BtSpp(s);
            } catch (Exception e) {
                // gemeldet wird der erste Fehler
            }
        }
        throw new IOException("Drucker aus, außer Reichweite oder schon mit einem anderen Gerät verbunden ("
                + erster.getMessage() + ")");
    }

    private void lesefaden() {
        byte[] puffer = new byte[4096];
        try {
            while (true) {
                int n = ein.read(puffer);
                if (n < 0) {
                    break;
                }
                if (n > 0) {
                    eingang.add(Arrays.copyOf(puffer, n));
                }
            }
            fehler = new IOException("Verbindung getrennt");
        } catch (IOException e) {
            fehler = e;
        }
    }

    public void senden(byte[] daten) throws IOException {
        aus.write(daten);
        aus.flush();
        gesendet += daten.length;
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
            IOException f = fehler;
            if (f != null) {
                throw new IOException("Lesen vom Drucker: " + f.getMessage());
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

    /**
     * Android meldet nicht, wann der Sendepuffer leer ist. Darum grob nach der gesendeten Menge
     * warten (etwa 20 KB/s), bevor die Verbindung abgebaut wird.
     */
    public void abwarten(int hoechstensMs) {
        long ms = Math.min(hoechstensMs, 300 + gesendet / 20);
        gesendet = 0;
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            // weiter
        }
    }

    public void schliessen() {
        try {
            sock.close();
        } catch (IOException e) {
            // schon zu
        }
    }
}
