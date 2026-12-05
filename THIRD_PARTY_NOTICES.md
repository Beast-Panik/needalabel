# Hinweise zu fremdem Code

## niimbluelib

Das NIIMBOT-Protokoll in `kern/src/niimbot.rs` (Rahmen, Befehlsnummern, Kodierung der
Bildzeilen, Druckablauf des B1, Aufbau der Antworten) und die Kennung des Bluetooth-Dienstes in
`kern/src/ble.rs` sind aus niimbluelib übernommen (https://github.com/MultiMote/niimbluelib),
über den Python-Nachbau niimdesk. Die Testdaten in den Tests von `kern/src/niimbot.rs` stammen
aus den Testaufzeichnungen von niimbluelib.

```
MIT License

Copyright (c) 2024 MultiMote

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## niimdesk

Die QR-Inhaltstypen in `kern/src/qrdaten.rs` sind aus niimdesk (`render/qrdata.py`) übernommen,
der NIIMBOT-Ablauf in `kern/src/niimbot.rs` folgt dessen Python-Fassung des Protokolls.

```
MIT License

Copyright (c) 2026 niimdesk contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## ptdesk

Das P-touch-Protokoll in `kern/src/ptouch.rs` (Rasterbefehle, Aufbau des 32-Byte-Status,
Fehlerbits, Band- und Farbtabellen, Bänder des PT-P300BT, Druckablauf mit Fertigmeldungen,
PackBits) und die Lage des Druckbilds auf dem Band sind aus ptdesk übernommen. ptdesk beruht auf
Brothers „Software Developer's Manual, Raster Command Reference PT-E550W/P750W/P710BT“, der von
stecman aufgezeichneten Befehlsfolge der offiziellen App
(https://gist.github.com/stecman/ee1fd9a8b1b6f0fdd170ee87ba2ddafd) und der Druckerbeschreibung
der App „P-touch Design&Print 2“. Brother und P-touch sind Marken der Brother Industries, Ltd.;
Labelstudio ist nicht mit Brother verbunden.

```
MIT License

Copyright (c) 2026 ptdesk contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Clabel S1

Für den Clabel S1 ist kein fremder Code übernommen: Labelstudio schickt ihm einfache
TSPL-Befehle (`SIZE`, `GAP`/`BLINE`, `DENSITY`, `BITMAP`, `PRINT`), welche er versteht, wurde am
Gerät ausprobiert. Das Steuerprotokoll für Zustand, Akku und Einstellungen (`kern/src/clabel.rs`)
ist aus Bluetooth-Mitschnitten des eigenen Geräts mit der Hersteller-App nachgebaut. Clabel ist eine Marke ihres Inhabers; Labelstudio ist nicht mit dem
Hersteller verbunden.

## webpki-roots (Stammzertifikate)

Für die verschlüsselte Abfrage der Rollenmaße bei der NIIMBOT-Cloud (`kern/src/rollen.rs`) bringt
der HTTP-Client `ureq` über `rustls` die Stammzertifikate aus dem Paket `webpki-roots` mit
(https://github.com/rustls/webpki-roots, Daten aus dem Mozilla-Zertifikatsprogramm). Sie stehen
unter folgender Lizenz:

```
# Community Data License Agreement - Permissive - Version 2.0

This is the Community Data License Agreement - Permissive, Version
2.0 (the "agreement"). Data Provider(s) and Data Recipient(s) agree
as follows:

## 1. Provision of the Data

1.1. A Data Recipient may use, modify, and share the Data made
available by Data Provider(s) under this agreement if that Data
Recipient follows the terms of this agreement.

1.2. This agreement does not impose any restriction on a Data
Recipient's use, modification, or sharing of any portions of the
Data that are in the public domain or that may be used, modified,
or shared under any other legal exception or limitation.

## 2. Conditions for Sharing Data

2.1. A Data Recipient may share Data, with or without modifications, so
long as the Data Recipient makes available the text of this agreement
with the shared Data.

## 3. No Restrictions on Results

3.1. This agreement does not impose any restriction or obligations
with respect to the use, modification, or sharing of Results.

## 4. No Warranty; Limitation of Liability

4.1. All Data Recipients receive the Data subject to the following
terms:

THE DATA IS PROVIDED ON AN "AS IS" BASIS, WITHOUT REPRESENTATIONS,
WARRANTIES OR CONDITIONS OF ANY KIND, EITHER EXPRESS OR IMPLIED
INCLUDING, WITHOUT LIMITATION, ANY WARRANTIES OR CONDITIONS OF TITLE,
NON-INFRINGEMENT, MERCHANTABILITY OR FITNESS FOR A PARTICULAR PURPOSE.

NO DATA PROVIDER SHALL HAVE ANY LIABILITY FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING
WITHOUT LIMITATION LOST PROFITS), HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE DATA OR RESULTS,
EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGES.

## 5. Definitions

5.1. "Data" means the material received by a Data Recipient under
this agreement.

5.2. "Data Provider" means any person who is the source of Data
provided under this agreement and in reliance on a Data Recipient's
agreement to its terms.

5.3. "Data Recipient" means any person who receives Data directly
or indirectly from a Data Provider and agrees to the terms of this
agreement.

5.4. "Results" means any outcome obtained by computational analysis
of Data, including for example machine learning models and models'
insights.
```

## DejaVu Sans

`kern/assets/schriften/DejaVuSans*.ttf`, Lizenz in `kern/assets/schriften/LIZENZ-DejaVu.txt`
(Bitstream-Vera-Lizenz, Änderungen von DejaVu gemeinfrei).
