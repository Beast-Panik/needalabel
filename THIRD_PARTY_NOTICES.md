# Hinweise zu fremdem Code

needalabel selbst ist freie Software unter der GNU Affero General Public License 3.0 oder
(nach Wahl) einer späteren Fassung (`LICENSE`), © 2026 needanapp.de, ohne jede Gewährleistung.
Fremder Code und fremde Daten behalten ihre Lizenzen; die vollständigen Texte der Lizenzen, die
hier nur genannt sind, liegen im Ordner `lizenzen/`. Der Quellcode steht unter
https://github.com/Beast-Panik/needalabel.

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
needalabel ist nicht mit Brother verbunden.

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

Für den Clabel S1 ist kein fremder Code übernommen: needalabel schickt ihm einfache
TSPL-Befehle (`SIZE`, `GAP`/`BLINE`, `DENSITY`, `BITMAP`, `PRINT`), welche er versteht, wurde am
Gerät ausprobiert. Das Steuerprotokoll für Zustand, Akku und Einstellungen (`kern/src/clabel.rs`)
ist aus Bluetooth-Mitschnitten des eigenen Geräts mit der Hersteller-App nachgebaut. Clabel ist eine Marke ihres Inhabers; needalabel ist nicht mit dem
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

## SVG-Grafiken: resvg

Symbole und eingefügte SVG-Grafiken zeichnet `resvg`/`usvg` (Apache-2.0 OR MIT,
https://github.com/linebender/resvg); Text in SVG-Grafiken erscheint in DejaVu Sans.

## Slint

Die Oberfläche beruht auf Slint (https://slint.dev), das unter GPL-3.0-only, der Slint
Royalty-free License 2.0 oder der Slint Software License 3.0 steht. needalabel nutzt Slint unter
der GPL-3.0 (`lizenzen/GPL-3.0.txt`), die sich nach ihrem § 13 mit der AGPL-3.0 verbinden lässt.
Der Hinweis „Made with Slint“ bleibt in der Info der Apps.

## libdbus

Die Dienstprogramme des ioBroker-Adapters (`needalabel-dienst`, gebaut mit dem Merkmal
`dbus-eingebaut`) enthalten libdbus 1.14.4 (https://gitlab.freedesktop.org/dbus/dbus) aus den
Quellen, die das Paket `libdbus-sys` mitbringt. dbus steht nach Wahl unter der Academic Free
License 2.1 oder der GPL-2.0 oder einer späteren Fassung; needalabel nutzt es unter der GPL-3.0
(`lizenzen/GPL-3.0.txt`), die sich nach ihrem § 13 mit der AGPL-3.0 verbinden lässt. Die Apps
laden die libdbus des Systems erst beim Start.

## Symbolbibliothek

`kern/assets/symbole.bin` fasst freie Schwarz-Weiß-Symbole zusammen; gebaut wird sie mit
`symbole/bauen.py` aus den unten genannten, auf feste Stände gesetzten Quellen. Die Grafiken
sind dafür in einzeilige SVG-Dateien umgeschrieben und schwarz gefärbt, Namen und Suchwörter
sind ins Deutsche übertragen (`symbole/woerterbuch.tsv`, `symbole/openmoji-extras.tsv`). Wer die
Symbole weitergibt, gibt sie unter ihren jeweiligen Lizenzen weiter.

### Kennzeichnung

- **Eigene Zeichnungen** (Versandzeichen, Lebensmittelkontakt, Recyclingcodes, „frei von“-Fassungen
  der Allergene; `symbole/kennzeichnung/`): Teil von needalabel, AGPL-3.0-or-later. Die
  Recyclingnummern sind mit DejaVu Sans Bold gesetzt.
- **Allergen-Symbole** von Erudus (https://github.com/Erudus/erudus-icons):

```
The MIT License (MIT)

Copyright (c) 2016 Erudus Ltd (http://erudus.com/)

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

- **GHS-Gefahrenpiktogramme, AIGA-Piktogramme (DOT/AIGA Symbol Signs) und WEEE-Zeichen** aus
  Wikimedia Commons (https://commons.wikimedia.org), dort als gemeinfrei gekennzeichnet. Die
  GHS-Piktogramme sind schwarz statt rot umgefärbt; für Gefahrstoffkennzeichnung nach der
  CLP-Verordnung ist ein roter Rahmen vorgeschrieben.

### Allgemein: Material Symbols

Material Symbols von Google (https://github.com/google/material-design-icons), über die
Iconify-Sammlung (https://github.com/iconify/icon-sets), Apache License 2.0
(`lizenzen/Apache-2.0.txt`).

### Dinge: Material Design Icons

Material Design Icons der Pictogrammers (https://pictogrammers.com,
https://github.com/Templarian/MaterialDesign), ohne Marken- und Firmenlogos, Apache License 2.0
(`lizenzen/Apache-2.0.txt`).

### Medizin: Health Icons

Health Icons von Resolve to Save Lives (https://healthicons.org), gemeinfrei nach CC0 1.0
Universal (`lizenzen/CC0-1.0.txt`).

### Emoji: OpenMoji

All emojis designed by OpenMoji – the open-source emoji and icon project. License: CC BY-SA 4.0
(https://openmoji.org, Fassung 17.0.0, schwarz-weiße Grafiken; `lizenzen/CC-BY-SA-4.0.txt`).
Geändert: in einzeilige SVG umgeschrieben, ohne Hautfarben-Varianten und Länderflaggen, von den
OpenMoji-eigenen Zusatzzeichen nur allgemeine (keine Marken, Logos oder Personen), deutsche Namen
ergänzt. Die geänderten Grafiken stehen ebenfalls unter CC BY-SA 4.0.

Die deutschen Namen der Emoji stammen aus den Unicode-CLDR-Daten
(https://github.com/unicode-org/cldr-json):

```
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 2015-2024 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```
