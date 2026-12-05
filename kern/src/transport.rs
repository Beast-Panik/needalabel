//! Verbindungswege zum Drucker: Bluetooth-SPP (RFCOMM) unter Linux (BlueZ-Sockets) und unter
//! Windows (Winsock mit AF_BTH).

use std::io;
use std::time::Duration;

/// Gemeinsame Schnittstelle aller Wege (SPP, später USB, LAN …).
pub trait Verbindung: Send {
    fn senden(&mut self, daten: &[u8]) -> io::Result<()>;
    /// Wartet höchstens `warten` auf Daten und liefert, was da ist (leer bei Zeitablauf).
    fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>>;
    /// Wartet höchstens `hoechstens`, bis alles Gesendete das Gerät verlassen hat (für Drucker
    /// ohne Rückmeldung, bevor die Verbindung abgebaut wird).
    fn ausstehend_abwarten(&mut self, _hoechstens: Duration) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use linux::Spp;

#[cfg(windows)]
pub use windows::Spp;

/// "12:34:56:78:9A:BC" → die sechs Bytes in Schreibreihenfolge
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn mac_bytes(mac: &str) -> io::Result<[u8; 6]> {
    let teile: Vec<u8> = mac
        .trim()
        .split(':')
        .map(|t| u8::from_str_radix(t, 16))
        .collect::<Result<_, _>>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "ungültige Bluetooth-Adresse"))?;
    teile.try_into().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "ungültige Bluetooth-Adresse"))
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    const BTPROTO_RFCOMM: libc::c_int = 3;
    const SOL_BLUETOOTH: libc::c_int = 274;
    const BT_SECURITY: libc::c_int = 4;
    const BT_SECURITY_LOW: u8 = 1;

    #[repr(C)]
    struct SockaddrRc {
        rc_family: libc::sa_family_t,
        rc_bdaddr: [u8; 6],
        rc_channel: u8,
    }

    #[repr(C)]
    struct BtSecurity {
        level: u8,
        key_size: u8,
    }

    /// Klassische Bluetooth-Verbindung über RFCOMM (Serial Port Profile).
    pub struct Spp {
        fd: OwnedFd,
    }

    /// "12:34:56:78:9A:BC" → bdaddr_t (Bytes in umgekehrter Reihenfolge)
    fn adresse(mac: &str) -> io::Result<[u8; 6]> {
        let mut a = mac_bytes(mac)?;
        a.reverse();
        Ok(a)
    }

    impl Spp {
        /// Verbindet mit Sicherheitsstufe „low“ (BlueZ koppelt bei Bedarf vorübergehend, „Just Works“).
        pub fn verbinden(mac: &str, kanal: u8) -> io::Result<Spp> {
            let bdaddr = adresse(mac)?;
            // SAFETY: einfache Systemaufrufe mit gültigen Zeigern und Längen
            unsafe {
                let roh = libc::socket(libc::AF_BLUETOOTH, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, BTPROTO_RFCOMM);
                if roh < 0 {
                    return Err(io::Error::last_os_error());
                }
                let fd = OwnedFd::from_raw_fd(roh);
                let sicherheit = BtSecurity { level: BT_SECURITY_LOW, key_size: 0 };
                if libc::setsockopt(
                    roh,
                    SOL_BLUETOOTH,
                    BT_SECURITY,
                    &sicherheit as *const _ as *const libc::c_void,
                    std::mem::size_of::<BtSecurity>() as libc::socklen_t,
                ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                let ziel = SockaddrRc {
                    rc_family: libc::AF_BLUETOOTH as libc::sa_family_t,
                    rc_bdaddr: bdaddr,
                    rc_channel: kanal,
                };
                if libc::connect(
                    roh,
                    &ziel as *const _ as *const libc::sockaddr,
                    std::mem::size_of::<SockaddrRc>() as libc::socklen_t,
                ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(Spp { fd })
            }
        }
    }

    impl Verbindung for Spp {
        fn senden(&mut self, mut daten: &[u8]) -> io::Result<()> {
            while !daten.is_empty() {
                // SAFETY: Zeiger und Länge stammen aus einem gültigen Slice
                let n = unsafe {
                    libc::write(self.fd.as_raw_fd(), daten.as_ptr() as *const libc::c_void, daten.len())
                };
                if n < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(e);
                }
                daten = &daten[n as usize..];
            }
            Ok(())
        }

        fn ausstehend_abwarten(&mut self, hoechstens: Duration) -> io::Result<()> {
            let fd = self.fd.as_raw_fd();
            let mut puffer: libc::c_int = 0;
            let mut laenge = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            // SAFETY: gültiger Socket, Zeiger auf eine c_int samt ihrer Länge
            if unsafe {
                libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_SNDBUF, &mut puffer as *mut _ as *mut libc::c_void, &mut laenge)
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            let ende = std::time::Instant::now() + hoechstens;
            loop {
                // Bluetooth-Sockets melden bei TIOCOUTQ den freien Platz im Sendepuffer
                // (sk_sndbuf − belegt), nicht den belegten: leer ist er, wenn alles frei ist.
                let mut frei: libc::c_int = 0;
                // SAFETY: gültiger Socket, Zeiger auf eine c_int
                if unsafe { libc::ioctl(fd, libc::TIOCOUTQ, &mut frei) } < 0 {
                    return Err(io::Error::last_os_error());
                }
                if frei >= puffer || std::time::Instant::now() >= ende {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // Was RFCOMM schon an L2CAP gereicht hat, braucht noch einen Moment durch die Luft
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        }

        fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
            let mut pfd = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let ms = warten.as_millis().min(i32::MAX as u128) as libc::c_int;
            // SAFETY: ein gültiges pollfd
            let r = unsafe { libc::poll(&mut pfd, 1, ms) };
            if r < 0 {
                return Err(io::Error::last_os_error());
            }
            if r == 0 {
                return Ok(Vec::new());
            }
            let mut puffer = vec![0u8; 4096];
            // SAFETY: Puffer ist groß genug
            let n = unsafe {
                libc::read(self.fd.as_raw_fd(), puffer.as_mut_ptr() as *mut libc::c_void, puffer.len())
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Drucker hat die Verbindung beendet"));
            }
            puffer.truncate(n as usize);
            Ok(puffer)
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn adresse_umgedreht() {
            assert_eq!(
                super::adresse("12:34:56:78:9A:BC").unwrap(),
                [0xBC, 0x9A, 0x78, 0x56, 0x34, 0x12]
            );
            assert!(super::adresse("12:34:56").is_err());
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::time::Instant;
    use windows_sys::Win32::Devices::Bluetooth::{AF_BTH, BTHPROTO_RFCOMM, SOCKADDR_BTH};
    use windows_sys::Win32::Networking::WinSock::{
        closesocket, connect, getsockopt, recv, send, setsockopt, socket, WSAGetLastError, WSAPoll, WSAStartup,
        INVALID_SOCKET, LINGER, POLLRDNORM, SOCKADDR, SOCKET, SOCKET_ERROR, SOCK_STREAM, SOL_SOCKET,
        SO_LINGER, SO_SNDBUF, WSADATA, WSAPOLLFD,
    };

    /// Klassische Bluetooth-Verbindung über RFCOMM (Serial Port Profile) mit Winsock.
    pub struct Spp {
        s: SOCKET,
        /// seit dem letzten Abwarten gesendet (Windows nennt den Füllstand des Sendepuffers nicht)
        ausstehend: usize,
    }

    /// "12:34:56:78:9A:BC" → 0x123456789ABC (BTH_ADDR)
    fn adresse(mac: &str) -> io::Result<u64> {
        Ok(mac_bytes(mac)?.iter().fold(0u64, |a, b| (a << 8) | u64::from(*b)))
    }

    fn letzter_fehler() -> io::Error {
        // SAFETY: liest nur den Fehlerstand des Fadens
        io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
    }

    /// Winsock einmal je Prozess anmelden (std macht das erst bei eigenen Sockets)
    fn winsock() -> io::Result<()> {
        static START: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        let r = *START.get_or_init(|| {
            // SAFETY: gültiger Zeiger auf WSADATA
            unsafe {
                let mut d: WSADATA = std::mem::zeroed();
                WSAStartup(0x0202, &mut d)
            }
        });
        if r == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(r))
        }
    }

    impl Spp {
        /// Verbindet ohne Kopplung mit dem RFCOMM-Kanal; verlangt der Drucker eine Kopplung,
        /// muss er vorher in den Bluetooth-Einstellungen von Windows gekoppelt werden.
        pub fn verbinden(mac: &str, kanal: u8) -> io::Result<Spp> {
            let adresse = adresse(mac)?;
            winsock()?;
            // SAFETY: Winsock-Aufrufe mit gültigen Zeigern und Längen; der Socket wird von Drop geschlossen
            unsafe {
                let s = socket(i32::from(AF_BTH), SOCK_STREAM, BTHPROTO_RFCOMM as i32);
                if s == INVALID_SOCKET {
                    return Err(letzter_fehler());
                }
                let spp = Spp { s, ausstehend: 0 };
                let ziel = SOCKADDR_BTH { addressFamily: AF_BTH, btAddr: adresse, port: u32::from(kanal), ..Default::default() };
                if connect(s, &ziel as *const _ as *const SOCKADDR, size_of::<SOCKADDR_BTH>() as i32) == SOCKET_ERROR {
                    return Err(letzter_fehler());
                }
                // Beim Schließen höchstens 5 s warten, bis Gesendetes draußen ist
                let l = LINGER { l_onoff: 1, l_linger: 5 };
                setsockopt(s, SOL_SOCKET, SO_LINGER, &l as *const _ as *const u8, size_of::<LINGER>() as i32);
                Ok(spp)
            }
        }
    }

    impl Drop for Spp {
        fn drop(&mut self) {
            // SAFETY: eigener, noch offener Socket
            unsafe { closesocket(self.s) };
        }
    }

    impl Verbindung for Spp {
        fn senden(&mut self, mut daten: &[u8]) -> io::Result<()> {
            while !daten.is_empty() {
                let n = daten.len().min(1 << 16) as i32;
                // SAFETY: Zeiger und Länge stammen aus einem gültigen Slice
                let r = unsafe { send(self.s, daten.as_ptr(), n, 0) };
                if r == SOCKET_ERROR {
                    return Err(letzter_fehler());
                }
                daten = &daten[r as usize..];
                self.ausstehend += r as usize;
            }
            Ok(())
        }

        fn ausstehend_abwarten(&mut self, hoechstens: Duration) -> io::Result<()> {
            // Windows nennt den Füllstand des Sendepuffers nicht: send kehrt zurück, sobald die
            // Daten im Puffer liegen. Darum höchstens den Pufferinhalt bei vorsichtigen 10 kB/s
            // abwarten, dazu wie unter Linux 500 ms für den Weg durch die Luft.
            let mut puffer: i32 = 0;
            let mut laenge = size_of::<i32>() as i32;
            // SAFETY: gültiger Socket, Zeiger auf eine i32 samt ihrer Länge
            let ok = unsafe { getsockopt(self.s, SOL_SOCKET, SO_SNDBUF, &mut puffer as *mut _ as *mut u8, &mut laenge) };
            let puffer = if ok == SOCKET_ERROR || puffer <= 0 { 64 * 1024 } else { puffer as usize };
            let im_puffer = self.ausstehend.min(puffer);
            self.ausstehend = 0;
            let dauer = Duration::from_millis(500 + im_puffer as u64 / 10);
            let ende = Instant::now() + dauer.min(hoechstens);
            std::thread::sleep(ende.saturating_duration_since(Instant::now()));
            Ok(())
        }

        fn lesen(&mut self, warten: Duration) -> io::Result<Vec<u8>> {
            let mut p = WSAPOLLFD { fd: self.s, events: POLLRDNORM, revents: 0 };
            let ms = warten.as_millis().min(i32::MAX as u128) as i32;
            // SAFETY: ein gültiges WSAPOLLFD
            let r = unsafe { WSAPoll(&mut p, 1, ms) };
            if r == SOCKET_ERROR {
                return Err(letzter_fehler());
            }
            if r == 0 {
                return Ok(Vec::new());
            }
            let mut puffer = vec![0u8; 4096];
            // SAFETY: Puffer ist groß genug
            let n = unsafe { recv(self.s, puffer.as_mut_ptr(), puffer.len() as i32, 0) };
            if n == SOCKET_ERROR {
                return Err(letzter_fehler());
            }
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Drucker hat die Verbindung beendet"));
            }
            puffer.truncate(n as usize);
            Ok(puffer)
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn adresse_als_zahl() {
            assert_eq!(super::adresse("12:34:56:78:9A:BC").unwrap(), 0x1234_5678_9ABC);
            assert!(super::adresse("43:54").is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_in_bytes() {
        assert_eq!(super::mac_bytes("12:34:56:78:9A:BC").unwrap(), [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
        assert!(super::mac_bytes("12:34:56").is_err());
        assert!(super::mac_bytes("zz:34:56:78:9A:BC").is_err());
    }
}
