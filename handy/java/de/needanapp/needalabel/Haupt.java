package de.needanapp.needalabel;

import android.app.NativeActivity;
import android.content.Intent;

/**
 * Startklasse von needalabel: die NativeActivity der Rust-Oberfläche, ergänzt um die
 * Rückgabe der System-Dateiauswahl (Öffnen und Speichern, siehe {@link Dateien}).
 */
public class Haupt extends NativeActivity {
    @Override
    protected void onActivityResult(int auftrag, int ergebnis, Intent daten) {
        super.onActivityResult(auftrag, ergebnis, daten);
        Dateien.zurueck(this, auftrag, ergebnis, daten);
    }
}
