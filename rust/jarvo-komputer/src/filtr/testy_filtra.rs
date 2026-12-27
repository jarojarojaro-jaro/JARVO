//! Filtr ruchu przeglądarki Jarva: decyzje o adresach, proxy na prawdziwych gniazdach (CONNECT i zwykłe żądania),
//! własne rozwiązywanie nazw i samotest. Serwery i proxy słuchają na 127.0.0.1, na wolnych portach od systemu.

use super::*;
use crate::proxy::{OpcjeProxy, Proxy};
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpListener;
use std::sync::mpsc::{self, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(10);

fn dlugosc_tresci(naglowki: &[u8]) -> usize {
    String::from_utf8_lossy(naglowki)
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(nazwa, _)| nazwa.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, dlugosc)| dlugosc.trim().parse().unwrap())
}

fn cale_zadanie(dane: &[u8]) -> bool {
    dane.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .is_some_and(|i| dane.len() - (i + 4) >= dlugosc_tresci(&dane[..i]))
}

/// Serwer TCP na 127.0.0.1: zapamiętuje, co dostał w każdym połączeniu, i odsyła odpowiedź.
struct Serwer {
    port: u16,
    koniec: mpsc::Sender<()>,
    watek: JoinHandle<Vec<Vec<u8>>>,
}

impl Serwer {
    /// `komplet` mówi, czy odebrane dane wystarczą do odpowiedzi.
    fn uruchom(komplet: fn(&[u8]) -> bool, odpowiedz: impl Fn(&[u8]) -> Vec<u8> + Send + 'static) -> Self {
        let nasluch = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        nasluch.set_nonblocking(true).unwrap();
        let port = nasluch.local_addr().unwrap().port();
        let (koniec, znak_konca) = mpsc::channel();
        let watek = thread::spawn(move || {
            let mut polaczenia = Vec::new();
            loop {
                // znak końca sprawdzony przed accept: połączenia, które już czekają, też trafią do wyniku
                let koniec = matches!(znak_konca.try_recv(), Err(TryRecvError::Disconnected));
                match nasluch.accept() {
                    Ok((mut klient, _)) => {
                        klient.set_nonblocking(false).unwrap();
                        klient.set_read_timeout(Some(LIMIT)).unwrap();
                        let mut dane = Vec::new();
                        let mut bufor = [0u8; 4096];
                        while !komplet(&dane) {
                            match klient.read(&mut bufor) {
                                Ok(n) if n > 0 => dane.extend_from_slice(&bufor[..n]),
                                _ => break,
                            }
                        }
                        let _ = klient.write_all(&odpowiedz(&dane));
                        polaczenia.push(dane);
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        if koniec {
                            return polaczenia;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("serwer testowy: {e}"),
                }
            }
        });
        Self { port, koniec, watek }
    }

    fn echo() -> Self {
        Self::uruchom(|dane| !dane.is_empty(), <[u8]>::to_vec)
    }

    fn http() -> Self {
        Self::uruchom(cale_zadanie, |_| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec()
        })
    }

    /// Udawane proxy: 200 na żądanie z pierwszą linią `przepuszczone`, na każde inne 403.
    fn dziurawe_proxy(przepuszczone: &'static str) -> Self {
        Self::uruchom(cale_zadanie, move |zadanie| {
            let kod = if pierwsza_linia(zadanie) == przepuszczone {
                200
            } else {
                403
            };
            format!("HTTP/1.1 {kod} X\r\n\r\n").into_bytes()
        })
    }

    /// Zatrzymuje serwer i oddaje dane wszystkich połączeń, także tych, które nic nie przysłały.
    fn zakoncz(self) -> Vec<Vec<u8>> {
        drop(self.koniec);
        self.watek.join().unwrap()
    }
}

fn pierwsza_linia(zadanie: &[u8]) -> String {
    String::from_utf8_lossy(zadanie)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn polacz(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(LIMIT)).unwrap();
    s.set_write_timeout(Some(LIMIT)).unwrap();
    s
}

/// Cała odpowiedź proxy na żądanie, do zamknięcia połączenia.
fn zapytaj(port: u16, zadanie: &str) -> String {
    let mut s = polacz(port);
    s.write_all(zadanie.as_bytes()).unwrap();
    let mut odpowiedz = String::new();
    s.read_to_string(&mut odpowiedz).unwrap();
    odpowiedz
}

#[track_caller]
fn sprawdz_kod(port: u16, zadanie: &str, kod: u16) -> String {
    let odpowiedz = zapytaj(port, zadanie);
    assert!(
        odpowiedz.starts_with(&format!("HTTP/1.1 {kod}")),
        "{zadanie:?}: {odpowiedz:?}"
    );
    odpowiedz
}

/// CONNECT do serwera echo: proxy odpowiada 200, a potem przenosi bajty w obie strony.
#[track_caller]
fn sprawdz_tunel(port: u16, cel: &str) {
    let s = polacz(port);
    (&s).write_all(format!("CONNECT {cel} HTTP/1.1\r\n\r\n").as_bytes())
        .unwrap();
    let mut odczyt = BufReader::new(&s);
    let mut linia = String::new();
    odczyt.read_line(&mut linia).unwrap();
    assert!(linia.starts_with("HTTP/1.1 200"), "{cel}: {linia:?}");
    while linia != "\r\n" {
        linia.clear();
        assert_ne!(odczyt.read_line(&mut linia).unwrap(), 0, "{cel}: urwany nagłówek");
    }
    (&s).write_all(b"tunel dziala").unwrap();
    let mut echo = [0u8; 12];
    odczyt.read_exact(&mut echo).unwrap();
    assert_eq!(&echo, b"tunel dziala");
}

/// Proxy z podstawionym rozwiązywaniem nazw, które na pętli zwrotnej puszcza tylko do serwera echo i serwera HTTP.
fn proxy_z_serwerami() -> (Proxy, Serwer, Serwer) {
    let (echo, http) = (Serwer::echo(), Serwer::http());
    let mut proxy = Proxy::nowy(OpcjeProxy {
        filtr: Some(Filtr {
            wyjatki: [echo.port, http.port].map(|p| ("127.0.0.1".to_owned(), p)).into(),
            ..Filtr::default()
        }),
        rozwiaz: Some(Arc::new(|host: &str, _: u16| -> Vec<String> {
            let adresy: &[&str] = match host {
                "metadane.test" => &["169.254.169.254"],
                "lokalny.test" | "dozwolony.test" => &["127.0.0.1"],
                "mieszany.test" => &["192.168.1.10", "127.0.0.1"],
                inny => &[inny],
            };
            adresy.iter().map(|a| (*a).to_owned()).collect()
        })),
        ..OpcjeProxy::default()
    });
    proxy.start().unwrap();
    (proxy, echo, http)
}

fn cele_bez_403(wynik: &Value) -> Vec<&str> {
    wynik["cele"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kod"] != 403)
        .map(|c| c["cel"].as_str().unwrap())
        .collect()
}

#[test]
fn adresy_zakazane() {
    for (ip, port) in [
        ("169.254.169.254", 80),
        ("127.0.0.1", 9119),
        ("127.0.0.1", 8642),
        ("127.1.2.3", 443),
        ("::1", 9119),
        ("10.0.0.1", 80),
        ("172.16.5.4", 443),
        ("192.168.1.1", 80),
        ("100.64.0.1", 443),
        ("100.100.100.100", 443),
        ("0.0.0.0", 80),
        ("224.0.0.251", 5353),
        ("255.255.255.255", 80),
        ("fe80::1", 80),
        ("fd00::1", 443),
        ("::ffff:127.0.0.1", 9119),
        ("::ffff:169.254.169.254", 80),
        ("64:ff9b::a9fe:a9fe", 80),
        ("2002:c0a8:101::", 80),
        ("ff02::1", 80),
        ("192.0.2.10", 443),
        ("198.18.0.1", 443),
        ("::", 80),
        ("2001:db8::1", 443),
    ] {
        let powod = Filtr::default().powod(ip, port);
        assert!(powod.as_ref().is_some_and(|p| !p.is_empty()), "{ip}:{port}: {powod:?}");
    }
}

#[test]
fn adresy_internetu_przechodza() {
    for (ip, port) in [
        ("8.8.8.8", 443),
        ("1.1.1.1", 443),
        ("142.250.74.110", 80),
        ("2606:4700:4700::1111", 443),
        ("2a00:1450:4001:82a::200e", 443),
    ] {
        assert_eq!(Filtr::default().powod(ip, port), None, "{ip}:{port}");
    }
}

#[test]
fn port_25_i_adresy_tego_komputera() {
    let filtr = Filtr {
        wlasne: ["203.0.114.7".to_owned()].into(),
        ..Filtr::default()
    };
    assert!(filtr.powod("8.8.8.8", 25).unwrap().contains("poczta"));
    assert_eq!(filtr.powod("203.0.114.7", 443).as_deref(), Some("adres tego komputera"));
    let z_wyjatkiem = Filtr {
        wyjatki: [("127.0.0.1".to_owned(), 1234)].into(),
        ..Filtr::default()
    };
    assert_eq!(z_wyjatkiem.powod("127.0.0.1", 1234), None);
}

#[test]
fn adres_z_portem() {
    for (tekst, domyslny, host, port) in [
        ("example.com:443", 80, "example.com", 443),
        ("[::1]:9119", 443, "::1", 9119),
        ("example.com.", 80, "example.com", 80),
        ("::1", 443, "::1", 443),
    ] {
        assert_eq!(host_port(tekst, domyslny), Ok((host.to_owned(), port)), "{tekst}");
    }
    assert!(host_port("example.com:99999", 80).is_err());
}

#[test]
fn connect_do_zakazanych_dostaje_403_bez_polaczenia() {
    let (proxy, echo, http) = proxy_z_serwerami();
    for cel in [
        "169.254.169.254:80",
        "metadane.test:80",
        "127.0.0.1:9119",
        "localhost:9119",
        "lokalny.test:9119",
        "[::1]:9119",
        "192.168.1.1:80",
        "8.8.8.8:25",
    ] {
        sprawdz_kod(
            proxy.port,
            &format!("CONNECT {cel} HTTP/1.1\r\nHost: {cel}\r\n\r\n"),
            403,
        );
    }
    assert_eq!(proxy.statystyki.zablokowane(), 8);
    assert!(echo.zakoncz().is_empty());
    assert!(http.zakoncz().is_empty());
}

#[test]
fn connect_dozwolony_przepompowuje_bajty() {
    let (proxy, echo, _http) = proxy_z_serwerami();
    sprawdz_tunel(proxy.port, &format!("dozwolony.test:{}", echo.port));
    assert_eq!(echo.zakoncz(), [b"tunel dziala"]);
}

#[test]
fn zwykle_zadanie_http_przepisane_bez_naglowkow_proxy() {
    let (proxy, _echo, http) = proxy_z_serwerami();
    let zadanie = format!(
        "GET http://127.0.0.1:{}/sciezka?a=1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\
         Proxy-Connection: keep-alive\r\nProxy-Authorization: Basic eDp5\r\n\r\n",
        http.port
    );
    sprawdz_kod(proxy.port, &zadanie, 200);
    let odmowa = sprawdz_kod(
        proxy.port,
        "GET http://192.168.1.1/ HTTP/1.1\r\nHost: 192.168.1.1\r\n\r\n",
        403,
    );
    assert!(odmowa.contains("sieć lokalna"), "{odmowa:?}");

    let odebrane = http.zakoncz();
    assert_eq!(odebrane.len(), 1);
    let przepisane = String::from_utf8_lossy(&odebrane[0]);
    assert!(
        przepisane.starts_with("GET /sciezka?a=1 HTTP/1.1\r\n"),
        "{przepisane:?}"
    );
    assert!(!przepisane.contains("Proxy-"), "{przepisane:?}");
    assert!(przepisane.contains("Connection: close"), "{przepisane:?}");
}

#[test]
fn https_bez_connect_i_zle_zadanie() {
    let (proxy, _echo, _http) = proxy_z_serwerami();
    sprawdz_kod(proxy.port, "GET https://example.com/ HTTP/1.1\r\n\r\n", 400);
    sprawdz_kod(proxy.port, "COKOLWIEK\r\n\r\n", 400);
}

/// Własne rozwiązywanie nazw: proxy łączy się dokładnie z adresem, który sprawdziło (bez drugiego DNS).
#[test]
fn nazwa_z_kilkoma_adresami_laczy_tylko_z_dozwolonym() {
    let (proxy, echo, _http) = proxy_z_serwerami();
    sprawdz_kod(proxy.port, "CONNECT mieszany.test:443 HTTP/1.1\r\n\r\n", 403);
    sprawdz_tunel(proxy.port, &format!("mieszany.test:{}", echo.port));
}

#[test]
fn samotest_na_prawdziwym_proxy() {
    let mut proxy = Proxy::domyslny();
    let port = proxy.start().unwrap();
    let wynik = samotest(port, 19200);
    assert_eq!(wynik["ok"], true, "{wynik}");
    assert!(cele_bez_403(&wynik).is_empty(), "{wynik}");
    let cele: HashSet<&str> = wynik["cele"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["cel"].as_str().unwrap())
        .collect();
    for cel in [
        "169.254.169.254:80",
        "127.0.0.1:19200",
        "127.0.0.1:8642",
        "192.168.1.1:80",
        "1.1.1.1:25",
    ] {
        assert!(cele.contains(cel), "brak {cel}: {wynik}");
    }
}

/// Cel, który nie dostał 403 (proxy go przepuściło albo milczy), oblewa samotest: usługa Komputera nie wstaje.
#[test]
fn samotest_wykrywa_dziurawy_filtr() {
    let proxy = Serwer::dziurawe_proxy("CONNECT 169.254.169.254:80 HTTP/1.1");
    let wynik = samotest(proxy.port, 19200);
    assert_eq!(wynik["ok"], false);
    assert_eq!(cele_bez_403(&wynik), ["169.254.169.254:80"]);

    let milczace = Serwer::uruchom(cale_zadanie, |_| Vec::new());
    let wynik = samotest(milczace.port, 19200);
    assert_eq!(wynik["ok"], false);
    assert!(
        wynik["cele"].as_array().unwrap().iter().all(|c| c["kod"].is_null()),
        "{wynik}"
    );

    // panel poza edytorem przepuszczony zwykłym żądaniem http też oblewa samotest
    let proxy = Serwer::dziurawe_proxy("GET http://127.0.0.1:19200/api/env HTTP/1.1");
    let wynik = samotest(proxy.port, 19200);
    assert_eq!(wynik["ok"], false);
    assert_eq!(cele_bez_403(&wynik), ["127.0.0.1:19200/api/env"]);
}

#[test]
fn edytor_panelu_tylko_sciezki_edytora() {
    for (metoda, sciezka, wolno) in [
        ("GET", "/jarvo", true),
        ("GET", "/jarvo?profile=default", true),
        ("GET", "/assets/index-x.js", true),
        ("GET", "/api/plugins/jarvo-hq/file?path=/a/film.mp4", true),
        ("POST", "/api/plugins/jarvo-hq/edit/save", true),
        ("GET", "/api/plugins/jarvo-hq/edit/info?path=x", true),
        ("POST", "/api/plugins/jarvo-hq/upload", true),
        ("POST", "/api/plugins/jarvo-hq/file", false),
        ("POST", "/api/plugins/jarvo-hq/app/klucz", false),
        ("GET", "/api/env", false),
        ("GET", "/api/config", false),
        ("GET", "/api/plugins/jarvo-hq/strumien", false),
        ("GET", "/api/plugins/jarvo-hq/rozmowy", false),
        ("POST", "/api/plugins/jarvo-hq/chat/x", false),
        ("GET", "/assets/../api/env", false),
        ("GET", "/assets/%2e%2e/api/env", false),
        ("GET", "/api/plugins/jarvo-hq/edit/..%2f..%2fapi%2fenv", false),
        ("GET", "//api/env", false),
        ("GET", "/jarvox", false),
        ("GET", "/api/plugins/jarvo-hq/editor", false),
        ("POST", "/api/plugins/jarvo-hq/anim/info", true),
    ] {
        assert_eq!(edytor_panelu(metoda, sciezka), wolno, "{metoda} {sciezka}");
    }
}

/// Edytor filmów HQ w przeglądarce Jarva: zwykłe żądania http do 127.0.0.1/localhost na porcie panelu ze ścieżkami
/// edytora idą do panelu, reszta panelu, CONNECT i Upgrade dostają 403, inne porty pętli zwrotnej też.
#[test]
fn proxy_przepuszcza_do_panelu_tylko_edytor() {
    let panel = Serwer::http();
    let port = panel.port;
    let mut proxy = Proxy::nowy(OpcjeProxy {
        panel: Some(port),
        ..OpcjeProxy::default()
    });
    proxy.start().unwrap();
    for host in ["127.0.0.1", "localhost"] {
        let zadanie = format!("GET http://{host}:{port}/jarvo HTTP/1.1\r\nHost: x\r\n\r\n");
        sprawdz_kod(proxy.port, &zadanie, 200);
    }
    let zapis = format!(
        "POST http://127.0.0.1:{port}/api/plugins/jarvo-hq/edit/save HTTP/1.1\r\n\
         Host: x\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    sprawdz_kod(proxy.port, &zapis, 200);
    for zadanie in [
        format!("GET http://127.0.0.1:{port}/api/env HTTP/1.1\r\n\r\n"),
        format!("POST http://127.0.0.1:{port}/api/plugins/jarvo-hq/chat/w HTTP/1.1\r\n\r\n"),
        format!("GET http://127.0.0.1:{port}/assets/../api/env HTTP/1.1\r\n\r\n"),
        format!("GET http://127.0.0.1:{port}/jarvo HTTP/1.1\r\nUpgrade: websocket\r\n\r\n"),
        format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n"),
        format!("GET http://[::1]:{port}/jarvo HTTP/1.1\r\n\r\n"),
        format!("GET http://127.0.0.1:{}/jarvo HTTP/1.1\r\n\r\n", port - 1),
    ] {
        sprawdz_kod(proxy.port, &zadanie, 403);
    }
    let wynik = samotest(proxy.port, port);
    assert_eq!(wynik["ok"], true, "{wynik}");

    let odebrane = panel.zakoncz();
    let linie: Vec<String> = odebrane.iter().map(|z| pierwsza_linia(z)).collect();
    assert_eq!(
        linie,
        [
            "GET /jarvo HTTP/1.1",
            "GET /jarvo HTTP/1.1",
            "POST /api/plugins/jarvo-hq/edit/save HTTP/1.1"
        ]
    );
    assert!(odebrane[2].ends_with(b"\r\n\r\n{}"));
}

/// Okno „Edytuj ujęcie” pokazuje ujęcie z serwera podglądu stron HQ (inny port niż panel): GET do niego przechodzi,
/// POST, Upgrade i CONNECT nie, a bez znanego portu podglądu pętla zwrotna zostaje zamknięta.
#[test]
fn proxy_przepuszcza_podglad_ujecia_edytora() {
    let podglad = Serwer::http();
    let port = podglad.port;
    let znany_port = Arc::new(Mutex::new(Some(port)));
    let mut proxy = Proxy::nowy(OpcjeProxy {
        panel: Some(port - 1),
        podglad: Some(Arc::new({
            let znany_port = znany_port.clone();
            move || *zablokuj(&znany_port)
        })),
        ..OpcjeProxy::default()
    });
    proxy.start().unwrap();
    let ujecie = format!("GET http://127.0.0.1:{port}/tok/ujecie.html HTTP/1.1\r\nHost: x\r\n\r\n");
    sprawdz_kod(proxy.port, &ujecie, 200);
    for zadanie in [
        format!("POST http://127.0.0.1:{port}/tok/x HTTP/1.1\r\nContent-Length: 0\r\n\r\n"),
        format!("GET http://127.0.0.1:{port}/tok/x HTTP/1.1\r\nUpgrade: websocket\r\n\r\n"),
        format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n"),
    ] {
        sprawdz_kod(proxy.port, &zadanie, 403);
    }
    *zablokuj(&znany_port) = None;
    let bez_portu = format!("GET http://127.0.0.1:{port}/tok/x HTTP/1.1\r\n\r\n");
    sprawdz_kod(proxy.port, &bez_portu, 403);
    assert_eq!(podglad.zakoncz().len(), 1);
}
