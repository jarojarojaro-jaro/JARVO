//! Proste zapytania HTTP dla lokalnych usług Jarva i publicznego pobierania (Hugging Face).

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use url::Url;

use jarvo_rdzen::fundament::siec;

#[derive(Debug)]
pub(crate) struct OdpowiedzHttp {
    pub kod: u16,
    pub tresc: Vec<u8>,
}

fn czas_limitu(timeout: f64) -> Duration {
    if timeout.is_finite() && timeout > 0.0 {
        Duration::try_from_secs_f64(timeout).unwrap_or(Duration::from_secs(60))
    } else {
        Duration::from_secs(60)
    }
}

/// Wykonuje zapytanie HTTP/HTTPS. Lokalne adresy (`127.0.0.1`, `localhost`) i `http://` idą przez zwykłe gniazdo
/// TCP (bez proxy), a publiczne HTTPS GET przez `jarvo_rdzen::fundament::siec::Klient` z kontrolą celu.
pub(crate) fn zapytaj(
    url: &str,
    metoda: &str,
    cialo: Option<&[u8]>,
    naglowki: &[(String, String)],
    timeout: f64,
    limit: usize,
) -> Result<OdpowiedzHttp, String> {
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    let host = parsed.host_str().ok_or_else(|| "adres bez hosta".to_owned())?;
    let lokalny = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if parsed.scheme() == "https" && !lokalny {
        if metoda != "GET" {
            return Err("POST do zdalnego serwera nie jest obsługiwany".to_owned());
        }
        let klient = siec::Klient::z_limitem(czas_limitu(timeout)).map_err(|e| e.to_string())?;
        let odp = klient
            .odpowiedz(parsed.as_str(), "jarvo", naglowki, 0)
            .map_err(|e| e.to_string())?;
        let kod = odp.status();
        let mut tresc = Vec::new();
        if kod < 400 {
            let mut reader = odp.into_reader().take(limit as u64);
            reader.read_to_end(&mut tresc).map_err(|e| e.to_string())?;
        }
        return Ok(OdpowiedzHttp { kod, tresc });
    }
    if parsed.scheme() != "http" {
        return Err(format!("nieobsługiwany protokół {}", parsed.scheme()));
    }
    zapytaj_tcp(&parsed, host, metoda, cialo, naglowki, timeout, limit)
}

fn zapytaj_tcp(
    parsed: &Url,
    host: &str,
    metoda: &str,
    cialo: Option<&[u8]>,
    naglowki: &[(String, String)],
    timeout: f64,
    limit: usize,
) -> Result<OdpowiedzHttp, String> {
    let port = parsed.port_or_known_default().unwrap_or(80);
    let limit_czasu = czas_limitu(timeout);
    let mut strumien = None;
    let mut ostatni_blad = String::new();
    let adresy = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("nie rozwiązano {host}:{port}: {e}"))?;
    for adres in adresy {
        match TcpStream::connect_timeout(&adres, limit_czasu) {
            Ok(s) => {
                strumien = Some(s);
                break;
            }
            Err(e) => ostatni_blad = e.to_string(),
        }
    }
    let Some(mut strumien) = strumien else {
        return Err(format!("nie połączono z {host}:{port}: {ostatni_blad}"));
    };
    let _ = strumien.set_read_timeout(Some(limit_czasu));
    let _ = strumien.set_write_timeout(Some(limit_czasu));

    let mut sciezka = parsed.path().to_owned();
    if sciezka.is_empty() {
        sciezka.push('/');
    }
    if let Some(zapytanie) = parsed.query() {
        sciezka.push('?');
        sciezka.push_str(zapytanie);
    }
    let host_naglowek = if parsed.port().is_some() {
        format!("{host}:{port}")
    } else {
        host.to_owned()
    };
    let mut prosba = String::new();
    prosba.push_str(&format!("{metoda} {sciezka} HTTP/1.1\r\nHost: {host_naglowek}\r\n"));
    let mut ma_polaczenie = false;
    let mut ma_kodowanie = false;
    for (k, v) in naglowki {
        if k.eq_ignore_ascii_case("connection") {
            ma_polaczenie = true;
        }
        if k.eq_ignore_ascii_case("accept-encoding") {
            ma_kodowanie = true;
        }
        prosba.push_str(&format!("{k}: {v}\r\n"));
    }
    if !ma_polaczenie {
        prosba.push_str("Connection: close\r\n");
    }
    if !ma_kodowanie {
        prosba.push_str("Accept-Encoding: identity\r\n");
    }
    if let Some(dane) = cialo {
        prosba.push_str(&format!("Content-Length: {}\r\n", dane.len()));
    }
    prosba.push_str("\r\n");

    let zapis = (|| -> io::Result<()> {
        strumien.write_all(prosba.as_bytes())?;
        if let Some(dane) = cialo {
            strumien.write_all(dane)?;
        }
        strumien.flush()
    })();
    if let Err(e) = zapis {
        return Err(format!("błąd zapisu: {e}"));
    }

    let (kod, tresc) = czytaj_odpowiedz(&mut strumien, limit)?;
    Ok(OdpowiedzHttp { kod, tresc })
}

fn czytaj_odpowiedz(strumien: &mut TcpStream, limit: usize) -> Result<(u16, Vec<u8>), String> {
    let maks_bufor = limit.saturating_add(1).saturating_add(1 << 20);
    let mut bufor = Vec::new();
    let mut tmp = [0u8; 16_384];
    let naglowki_koniec;
    loop {
        let n = match strumien.read(&mut tmp) {
            Ok(0) => return Err("połączenie zamknięte przed nagłówkami".to_owned()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        bufor.extend_from_slice(&tmp[..n]);
        if let Some(pozycja) = bufor.windows(4).position(|w| w == b"\r\n\r\n") {
            naglowki_koniec = pozycja + 4;
            break;
        }
        if bufor.len() > (1 << 20) {
            return Err("zbyt duże nagłówki odpowiedzi".to_owned());
        }
    }
    let naglowki = String::from_utf8_lossy(&bufor[..naglowki_koniec - 4]).into_owned();
    let mut linie = naglowki.split("\r\n");
    let status = linie.next().ok_or_else(|| "brak linii statusu".to_owned())?;
    let kod: u16 = status
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("zła linia statusu: {status}"))?;
    let mut dlugosc: Option<usize> = None;
    let mut chunked = false;
    for linia in linie {
        if let Some((nazwa, wartosc)) = linia.split_once(':') {
            if nazwa.eq_ignore_ascii_case("content-length") {
                dlugosc = wartosc.trim().parse().ok();
            } else if nazwa.eq_ignore_ascii_case("transfer-encoding")
                && wartosc.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    let mut cialo = bufor[naglowki_koniec..].to_vec();
    let potrzena = dlugosc.unwrap_or(0);
    loop {
        let gotowe = if chunked {
            false
        } else if dlugosc.is_some() {
            cialo.len() >= potrzena
        } else {
            false
        };
        if gotowe {
            break;
        }
        if !chunked && dlugosc.is_none() {
            // Czytaj do końca połączenia (Connection: close).
        }
        if cialo.len() > maks_bufor {
            break;
        }
        let n = match strumien.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        cialo.extend_from_slice(&tmp[..n]);
        if !chunked && dlugosc.is_some() && cialo.len() >= potrzena {
            break;
        }
    }
    let wynik = if chunked {
        dekoduj_chunked(&cialo).unwrap_or_default()
    } else if let Some(dl) = dlugosc {
        cialo.into_iter().take(dl).collect()
    } else {
        cialo
    };
    let wynik: Vec<u8> = wynik.into_iter().take(limit).collect();
    Ok((kod, wynik))
}

fn dekoduj_chunked(dane: &[u8]) -> Option<Vec<u8>> {
    let mut wynik = Vec::new();
    let mut i = 0usize;
    loop {
        let koniec_linii = dane[i..].windows(2).position(|w| w == b"\r\n")? + i;
        let linia = std::str::from_utf8(&dane[i..koniec_linii]).ok()?;
        let rozmiar_tekst = linia.split(';').next()?.trim();
        let rozmiar = usize::from_str_radix(rozmiar_tekst, 16).ok()?;
        i = koniec_linii + 2;
        if rozmiar == 0 {
            break;
        }
        if i + rozmiar > dane.len() {
            return None;
        }
        wynik.extend_from_slice(&dane[i..i + rozmiar]);
        i += rozmiar;
        if dane.get(i..i + 2) == Some(b"\r\n") {
            i += 2;
        }
    }
    Some(wynik)
}
