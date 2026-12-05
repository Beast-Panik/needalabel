//! Windows-Gegenstück zu CUPS und `/dev/usb/lp*`:
//! Druckerwarteschlangen über die Windows-Druckwarteschlange (winspool, Datentyp RAW – der Auftrag
//! geht unverändert an den Drucker, wie `lp -o raw`) und USB-Drucker direkt über usbprint.sys.

use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Devices::Properties::DEVPKEY_Device_BusReportedDeviceDesc;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_INVALID_DATATYPE};
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, EndDocPrinter, EndPagePrinter, EnumPrintersW, GetJobW, GetPrinterW, OpenPrinterW, StartDocPrinterW,
    StartPagePrinter, WritePrinter, DOC_INFO_1W, GUID_DEVINTERFACE_USBPRINT, JOB_INFO_1W, JOB_STATUS_COMPLETE,
    JOB_STATUS_DELETED, JOB_STATUS_PRINTED, PRINTER_ATTRIBUTE_WORK_OFFLINE, PRINTER_ENUM_CONNECTIONS,
    PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_2W, PRINTER_INFO_4W, PRINTER_STATUS_DOOR_OPEN,
    PRINTER_STATUS_ERROR, PRINTER_STATUS_NOT_AVAILABLE, PRINTER_STATUS_OFFLINE, PRINTER_STATUS_PAPER_JAM,
    PRINTER_STATUS_PAPER_OUT, PRINTER_STATUS_PAPER_PROBLEM, PRINTER_STATUS_PAUSED, PRINTER_STATUS_USER_INTERVENTION,
};

use crate::anschluss::{nicht, ok, Pruefung};

/// Nullterminierte UTF-16-Zeichenkette für die Windows-Aufrufe
fn breit(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Nullterminierte UTF-16-Zeichenkette lesen
///
/// # Safety
/// `p` ist null oder zeigt auf eine nullterminierte UTF-16-Zeichenkette.
unsafe fn lesen(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Puffer mit 8-Byte-Ausrichtung für die Strukturen, die Windows hineinschreibt
fn puffer(bytes: u32) -> Vec<u64> {
    vec![0u64; (bytes as usize).div_ceil(8).max(1)]
}

// ---------------------------------------------------------------- Druckerwarteschlangen

/// Geöffneter Drucker der Windows-Druckwarteschlange, wird beim Verlassen geschlossen
struct Drucker(PRINTER_HANDLE);

impl Drucker {
    fn oeffnen(name: &str) -> Option<Drucker> {
        let n = breit(name);
        let mut h = PRINTER_HANDLE::default();
        // SAFETY: gültige Zeichenkette und Zeiger auf den Griff; ohne Voreinstellungen
        (unsafe { OpenPrinterW(n.as_ptr(), &mut h, null()) } != 0).then_some(Drucker(h))
    }

    /// Zustand, Merkmale, Anschluss und Zahl der wartenden Aufträge
    fn angaben(&self) -> Option<(u32, u32, String, u32)> {
        let mut noetig = 0u32;
        // SAFETY: erst die nötige Größe erfragen, dann in einen ausreichend großen Puffer lesen
        unsafe {
            GetPrinterW(self.0, 2, null_mut(), 0, &mut noetig);
            if noetig == 0 {
                return None;
            }
            let mut p = puffer(noetig);
            if GetPrinterW(self.0, 2, p.as_mut_ptr() as *mut u8, noetig, &mut noetig) == 0 {
                return None;
            }
            let i = &*(p.as_ptr() as *const PRINTER_INFO_2W);
            Some((i.Status, i.Attributes, lesen(i.pPortName), i.cJobs))
        }
    }
}

impl Drop for Drucker {
    fn drop(&mut self) {
        // SAFETY: Griff stammt aus OpenPrinterW
        unsafe { ClosePrinter(self.0) };
    }
}

/// Alle Drucker der Windows-Druckwarteschlange (lokal und verbunden), sortiert
pub fn warteschlangen() -> Vec<String> {
    let art = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut noetig, mut anzahl) = (0u32, 0u32);
    // SAFETY: erst die nötige Größe erfragen, dann in einen ausreichend großen Puffer lesen
    let mut namen: Vec<String> = unsafe {
        EnumPrintersW(art, null(), 4, null_mut(), 0, &mut noetig, &mut anzahl);
        if noetig == 0 {
            return Vec::new();
        }
        let mut p = puffer(noetig);
        if EnumPrintersW(art, null(), 4, p.as_mut_ptr() as *mut u8, noetig, &mut noetig, &mut anzahl) == 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(p.as_ptr() as *const PRINTER_INFO_4W, anzahl as usize)
            .iter()
            .map(|i| lesen(i.pPrinterName))
            .filter(|n| !n.is_empty())
            .collect()
    };
    namen.sort_by_key(|n| n.to_lowercase());
    namen
}

/// Was die Zustandsbits sagen (None: nichts, was das Drucken aufhält)
fn zustand_text(status: u32, merkmale: u32) -> Option<&'static str> {
    if merkmale & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0 {
        return Some("ist auf „Drucker offline verwenden“ gestellt");
    }
    [
        (PRINTER_STATUS_PAUSED, "ist angehalten"),
        (PRINTER_STATUS_OFFLINE, "ist offline – aus oder nicht angeschlossen"),
        (PRINTER_STATUS_NOT_AVAILABLE, "ist nicht erreichbar – aus oder nicht angeschlossen"),
        (PRINTER_STATUS_DOOR_OPEN, "meldet: Deckel offen"),
        (PRINTER_STATUS_PAPER_OUT, "meldet: kein Papier"),
        (PRINTER_STATUS_PAPER_JAM, "meldet: Papierstau"),
        (PRINTER_STATUS_PAPER_PROBLEM, "meldet ein Papierproblem"),
        (PRINTER_STATUS_USER_INTERVENTION, "wartet auf einen Eingriff am Gerät"),
        (PRINTER_STATUS_ERROR, "meldet einen Fehler"),
    ]
    .into_iter()
    .find(|(bit, _)| status & bit != 0)
    .map(|(_, t)| t)
}

pub fn pruefen(q: &str) -> Pruefung {
    let Some(d) = Drucker::oeffnen(q) else {
        return nicht(format!("Drucker „{q}“ gibt es in Windows nicht"));
    };
    let Some((status, merkmale, port, auftraege)) = d.angaben() else {
        return nicht(format!("Drucker „{q}“ antwortet nicht"));
    };
    if let Some(t) = zustand_text(status, merkmale) {
        return nicht(format!("Drucker „{q}“ {t}"));
    }
    let wartend = match auftraege {
        0 => String::new(),
        1 => " · 1 Auftrag wartet".into(),
        n => format!(" · {n} Aufträge warten"),
    };
    let ort = if port.is_empty() { String::new() } else { format!(" an {port}") };
    ok(format!("Drucker bereit{ort}{wartend}"))
}

/// Übergibt den Auftrag als Rohdaten (RAW) an die Windows-Druckwarteschlange und liefert die
/// Auftragsnummer.
pub fn senden(q: &str, auftrag: &[u8]) -> Result<String, String> {
    let d = Drucker::oeffnen(q).ok_or_else(|| format!("Drucker „{q}“ gibt es in Windows nicht"))?;
    let mut name = breit("Labelstudio");
    let mut datentyp = breit("RAW");
    let info = DOC_INFO_1W { pDocName: name.as_mut_ptr(), pOutputFile: null_mut(), pDatatype: datentyp.as_mut_ptr() };
    // SAFETY: gültiger Griff, Zeichenketten leben bis zum Ende der Funktion
    unsafe {
        let nummer = StartDocPrinterW(d.0, 1, &info);
        if nummer == 0 {
            return Err(if GetLastError() == ERROR_INVALID_DATATYPE {
                format!(
                    "Der Treiber von „{q}“ nimmt keine Rohdaten an – den Drucker in Windows mit dem Treiber \
                     „Generic / Text Only“ einrichten"
                )
            } else {
                format!("Windows-Druck: {}", std::io::Error::last_os_error())
            });
        }
        let fehler = |was: &str| format!("Windows-Druck ({was}): {}", std::io::Error::last_os_error());
        if StartPagePrinter(d.0) == 0 {
            let f = fehler("Seite");
            EndDocPrinter(d.0);
            return Err(f);
        }
        let mut rest = auftrag;
        while !rest.is_empty() {
            let mut geschrieben = 0u32;
            let n = rest.len().min(1 << 20) as u32;
            if WritePrinter(d.0, rest.as_ptr().cast(), n, &mut geschrieben) == 0 || geschrieben == 0 {
                let f = fehler("Schreiben");
                EndPagePrinter(d.0);
                EndDocPrinter(d.0);
                return Err(f);
            }
            rest = &rest[geschrieben as usize..];
        }
        EndPagePrinter(d.0);
        if EndDocPrinter(d.0) == 0 {
            return Err(fehler("Abschluss"));
        }
        Ok(nummer.to_string())
    }
}

/// Ist der Auftrag noch in der Warteschlange? Windows entfernt fertige Aufträge.
pub fn auftrag_offen(q: &str, nummer: &str) -> bool {
    let (Some(d), Ok(id)) = (Drucker::oeffnen(q), nummer.parse::<u32>()) else { return false };
    let mut noetig = 0u32;
    // SAFETY: erst die nötige Größe erfragen, dann in einen ausreichend großen Puffer lesen
    unsafe {
        GetJobW(d.0, id, 1, null_mut(), 0, &mut noetig);
        if noetig == 0 {
            return false;
        }
        let mut p = puffer(noetig);
        if GetJobW(d.0, id, 1, p.as_mut_ptr() as *mut u8, noetig, &mut noetig) == 0 {
            return false;
        }
        let j = &*(p.as_ptr() as *const JOB_INFO_1W);
        j.Status & (JOB_STATUS_COMPLETE | JOB_STATUS_PRINTED | JOB_STATUS_DELETED) == 0
    }
}

// ---------------------------------------------------------------- USB direkt (usbprint.sys)

/// Geräteliste von SetupAPI, wird beim Verlassen freigegeben
struct Geraeteliste(HDEVINFO);

impl Drop for Geraeteliste {
    fn drop(&mut self) {
        // SAFETY: Griff stammt aus SetupDiGetClassDevsW
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

/// Zeichenkette aus einer Geräteeigenschaft (vom Gerät gemeldeter Name)
///
/// # Safety
/// `liste` und `info` gehören zusammen und sind gültig.
unsafe fn geraetename(liste: HDEVINFO, info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut p = [0u16; 256];
    let bytes = (p.len() * 2) as u32;
    let mut typ = 0u32;
    if SetupDiGetDevicePropertyW(
        liste,
        info,
        &DEVPKEY_Device_BusReportedDeviceDesc,
        &mut typ,
        p.as_mut_ptr() as *mut u8,
        bytes,
        null_mut(),
        0,
    ) != 0
    {
        let n = lesen(p.as_ptr());
        if !n.trim().is_empty() {
            return Some(n.trim().to_string());
        }
    }
    for merkmal in [SPDRP_FRIENDLYNAME, SPDRP_DEVICEDESC] {
        p.fill(0);
        if SetupDiGetDeviceRegistryPropertyW(liste, info, merkmal, null_mut(), p.as_mut_ptr() as *mut u8, bytes, null_mut())
            != 0
        {
            let n = lesen(p.as_ptr());
            if !n.trim().is_empty() {
                return Some(n.trim().to_string());
            }
        }
    }
    None
}

/// „vid_28e9&pid_02a5“ aus dem Gerätepfad → „28e9:02a5“
fn usb_kennung(pfad: &str) -> Option<String> {
    let k = pfad.to_ascii_lowercase();
    let wert = |schluessel: &str| {
        let ab = k.find(schluessel)? + schluessel.len();
        k.get(ab..ab + 4).map(str::to_string)
    };
    Some(format!("{}:{}", wert("vid_")?, wert("pid_")?))
}

/// Angeschlossene USB-Drucker: (Gerätepfad, Anzeige wie „S1 (USB 28e9:02a5)“)
pub fn usb_geraete() -> Vec<(String, String)> {
    let mut liste = Vec::new();
    let klasse: GUID = GUID_DEVINTERFACE_USBPRINT;
    // SAFETY: SetupAPI-Aufrufe mit gültigen Strukturen; die Pufferlänge kommt von Windows selbst
    unsafe {
        let h = SetupDiGetClassDevsW(&klasse, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if h == -1 {
            return liste;
        }
        let geraete = Geraeteliste(h);
        for i in 0.. {
            let mut d = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(geraete.0, null(), &klasse, i, &mut d) == 0 {
                break;
            }
            let mut noetig = 0u32;
            SetupDiGetDeviceInterfaceDetailW(geraete.0, &d, null_mut(), 0, &mut noetig, null_mut());
            if noetig == 0 {
                continue;
            }
            let mut p = puffer(noetig);
            let detail = p.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiGetDeviceInterfaceDetailW(geraete.0, &d, detail, noetig, null_mut(), &mut info) == 0 {
                continue;
            }
            let pfad = lesen(std::ptr::addr_of!((*detail).DevicePath) as *const u16);
            let name = geraetename(geraete.0, &info).unwrap_or_else(|| "USB-Drucker".into());
            let anzeige = match usb_kennung(&pfad) {
                Some(k) => format!("{name} (USB {k})"),
                None => name,
            };
            liste.push((pfad, anzeige));
        }
    }
    liste.sort_by(|a, b| a.1.cmp(&b.1));
    liste
}

pub fn usb_pruefen(pfad: &str) -> Pruefung {
    let pfad = pfad.trim();
    if pfad.is_empty() {
        return nicht("kein USB-Drucker gewählt");
    }
    match usb_geraete().into_iter().find(|(p, _)| p.eq_ignore_ascii_case(pfad)) {
        Some((_, name)) => ok(format!("{name} angeschlossen")),
        None => nicht("USB-Drucker nicht gefunden – aus oder nicht angeschlossen"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kennung_aus_dem_geraetepfad() {
        let p = r"\\?\usb#vid_28E9&pid_02A5#0000000000AB#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}";
        assert_eq!(usb_kennung(p).as_deref(), Some("28e9:02a5"));
        assert_eq!(usb_kennung(r"\\?\irgendwas"), None);
    }

    #[test]
    fn zustandsbits() {
        assert_eq!(zustand_text(0, 0), None);
        assert_eq!(zustand_text(PRINTER_STATUS_PAPER_OUT, 0), Some("meldet: kein Papier"));
        assert!(zustand_text(0, PRINTER_ATTRIBUTE_WORK_OFFLINE).unwrap().contains("offline"));
    }
}
