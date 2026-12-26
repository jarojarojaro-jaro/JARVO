//! HTTP usługi wektorów: jedno zapytanie na połączenie, tylko 127.0.0.1, token w nagłówku.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::przenosne;
use jarvo_skarbiec::wektory::wektor_do_bajtow;
use serde_json::{Value, json};

use crate::blad;
use crate::macierz::Macierz;
use crate::model::Model;

const MAX_TEKSTOW: usize = 64;
/// Dłuższy tekst i tak obetnie tokenizer.
const MAX_ZNAKOW_TEKSTU: usize = 8000;
const MAX_ZAPYTANIA_B: usize = 2 << 20;
const MAX_NAGLOWKOW_B: u64 = 64 << 10;
/// Bezczynne połączenie nie trzyma wątku.
const CZAS_ODCZYTU: Duration = Duration::from_secs(5);

type Odpowiedz = (u16, Value);

pub(crate) struct Serwer {
    gniazdo: TcpListener,
    port: u16,
    wspolne: Arc<Wspolne>,
}

struct Wspolne {
    model: Arc<Model>,
    macierz: Macierz,
    naglowek: String,
    od: f64,
}

struct Zapytanie {
    metoda: String,
    sciezka: String,
    autoryzacja: String,
    cialo: Vec<u8>,
}

fn blad_http(kod: u16, tekst: &str) -> Odpowiedz {
    (kod, json!({"blad": tekst}))
}

impl Serwer {
    pub(crate) fn nowy(model: Arc<Model>, macierz: Macierz, stan: &Path) -> Result<Self, Blad> {
        let gniazdo = TcpListener::bind(("127.0.0.1", 0)).map_err(Blad::bez_sciezki)?;
        let port = gniazdo.local_addr().map_err(Blad::bez_sciezki)?.port();
        let mut losowe = [0u8; 32];
        getrandom::getrandom(&mut losowe).map_err(|e| blad(format!("token: {e}")))?;
        let token = URL_SAFE_NO_PAD.encode(losowe);
        let od = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        std::fs::create_dir_all(stan).map_err(|e| Blad::systemu(e, stan))?;
        let opis = json!({"port": port, "token": token, "model": model.id(), "wymiar": model.wymiar(),
                          "pid": std::process::id(), "od": od});
        przenosne::zapisz_atomowo(&stan.join("wektory.json"), opis.to_string().as_bytes(), None, 20)?;
        Ok(Self {
            gniazdo,
            port,
            wspolne: Arc::new(Wspolne {
                model,
                macierz,
                naglowek: format!("Bearer {token}"),
                od,
            }),
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn dzialaj(&self) -> Result<(), Blad> {
        for polaczenie in self.gniazdo.incoming() {
            match polaczenie {
                Ok(strumien) => {
                    let wspolne = self.wspolne.clone();
                    thread::spawn(move || {
                        // zerwane połączenie to zwykła rzecz: klient przypomnień czeka najwyżej `WEKTORY_CZAS_S`
                        let _ = wspolne.obsluz(strumien);
                    });
                }
                Err(e) => {
                    println!("wektory: połączenie nieprzyjęte: {e}");
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
        Ok(())
    }
}

/// `Err` w środku: gotowa odmowa; na zewnątrz: zerwane połączenie.
fn czytaj(strumien: &TcpStream) -> io::Result<Result<Zapytanie, Odpowiedz>> {
    let mut wejscie = BufReader::new(strumien);
    let mut naglowki = (&mut wejscie).take(MAX_NAGLOWKOW_B);
    let mut linia = String::new();
    naglowki.read_line(&mut linia)?;
    let mut pierwsza = linia.split_whitespace();
    let mut zapytanie = Zapytanie {
        metoda: pierwsza.next().unwrap_or_default().to_owned(),
        sciezka: pierwsza.next().unwrap_or_default().to_owned(),
        autoryzacja: String::new(),
        cialo: Vec::new(),
    };
    let mut dlugosc = 0usize;
    loop {
        linia.clear();
        if naglowki.read_line(&mut linia)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let Some((nazwa, wartosc)) = linia.trim_end().split_once(':') else {
            break;
        };
        if nazwa.eq_ignore_ascii_case("authorization") {
            zapytanie.autoryzacja = wartosc.trim().to_owned();
        } else if nazwa.eq_ignore_ascii_case("content-length") {
            dlugosc = wartosc.trim().parse().unwrap_or(usize::MAX);
        }
    }
    if dlugosc > MAX_ZAPYTANIA_B {
        return Ok(Err(blad_http(413, "zapytanie za duże")));
    }
    // treść czytamy także przed odmową: zamknięcie z nieodczytanymi danymi na Windowsie gubi odpowiedź
    zapytanie.cialo.resize(dlugosc, 0);
    wejscie.read_exact(&mut zapytanie.cialo)?;
    Ok(Ok(zapytanie))
}

/// Porównanie w stałym czasie.
fn rowne(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |r, (x, y)| r | (x ^ y)) == 0
}

fn napisy(v: Option<&Value>) -> Option<Vec<String>> {
    v?.as_array()?.iter().map(|t| t.as_str().map(str::to_owned)).collect()
}

impl Wspolne {
    fn obsluz(&self, mut strumien: TcpStream) -> io::Result<()> {
        strumien.set_read_timeout(Some(CZAS_ODCZYTU))?;
        strumien.set_write_timeout(Some(CZAS_ODCZYTU))?;
        let (kod, tresc) = match czytaj(&strumien)? {
            Ok(z) => self.odpowiedz(&z).unwrap_or_else(|e| {
                println!("wektory: {} nieudane: {e}", z.sciezka);
                blad_http(500, "błąd usługi")
            }),
            Err(odmowa) => odmowa,
        };
        let tresc = tresc.to_string();
        write!(
            strumien,
            "HTTP/1.1 {kod} -\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{tresc}",
            tresc.len()
        )
    }

    fn odpowiedz(&self, z: &Zapytanie) -> Result<Odpowiedz, Blad> {
        if !rowne(z.autoryzacja.as_bytes(), self.naglowek.as_bytes()) {
            return Ok(blad_http(401, "brak tokenu"));
        }
        let (id, wymiar) = (self.model.id(), self.model.wymiar());
        let szukaj = match (z.metoda.as_str(), z.sciezka.as_str()) {
            ("GET", "/zdrowie") => {
                let opis = json!({"model": id, "wymiar": wymiar, "pid": std::process::id(), "od": self.od});
                return Ok((200, opis));
            }
            ("POST", "/szukaj") => true,
            ("POST", "/osadz") => false,
            _ => return Ok(blad_http(404, "nieznana ścieżka")),
        };
        let cialo: Value = serde_json::from_slice(&z.cialo).unwrap_or_default();
        let Some(mut teksty) = napisy(cialo.get("teksty")).filter(|t| (1..=MAX_TEKSTOW).contains(&t.len())) else {
            return Ok(blad_http(400, "teksty: od 1 do 64 napisów"));
        };
        for t in &mut teksty {
            if let Some((i, _)) = t.char_indices().nth(MAX_ZNAKOW_TEKSTU) {
                t.truncate(i);
            }
        }
        if !szukaj {
            // mózg sesji omp pyta tą trasą o wektor pytania, indeks o wektory notatek
            let wektory = if teksty.iter().all(|t| t.starts_with("query: ")) {
                self.model.osadz_pytanie(&teksty)?
            } else {
                self.model.osadz_notatki(&teksty)?
            };
            let bajty: Vec<u8> = wektory.iter().flat_map(|v| wektor_do_bajtow(v)).collect();
            return Ok((
                200,
                json!({"model": id, "wymiar": wymiar, "wektory": STANDARD.encode(bajty)}),
            ));
        }
        let n = cialo.get("n").and_then(Value::as_u64).filter(|n| *n > 0);
        let zakres = cialo.get("zakres").map_or(Some(Vec::new()), |z| napisy(Some(z)));
        let (Some(n), Some(zakres)) = (n, zakres) else {
            return Ok(blad_http(400, "n: liczba od 1, zakres: napisy"));
        };
        let wyniki = self
            .macierz
            .najblizsze(&self.model.osadz_pytanie(&teksty)?, n as usize, &zakres)?;
        Ok((200, json!({"model": id, "wymiar": wymiar, "wyniki": wyniki})))
    }
}
