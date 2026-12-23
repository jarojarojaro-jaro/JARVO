//! Usługa wektorów skarbca wiedzy: jeden ciepły model multilingual-e5-small na instalację (docs/WIEDZA.md §7).
//!
//! `jarvo skrypt wektory serwuj --model M --biblioteka B --stan S [--skarbiec K]` uruchamia nadzorca. HTTP tylko na
//! 127.0.0.1, port wybiera system, token w nagłówku `Authorization: Bearer`; port, token, id modelu i PID stoją
//! w `<stan>/wektory.json` (czyta go `jarvo_skarbiec::wektory::KlientWektorow`, także sprawdza, czy PID żyje).
//!
//! - `GET /zdrowie` → `{"model", "wymiar", "pid", "od"}`
//! - `POST /osadz` `{"teksty"}` → `{"model", "wymiar", "wektory": base64 f32 little-endian}`
//! - `POST /szukaj` `{"teksty", "n", "zakres"}` → `{"model", "wymiar", "wyniki": [[ścieżka, kosinus], …] | null}`

mod macierz;
mod model;
mod serwer;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_skarbiec::indeks::{Indeks, opis_wektorow};
use jarvo_skarbiec::skarbiec::Skarbiec;
use serde_json::json;

use macierz::Macierz;
use model::Model;

/// Przerwa między paczkami nadrabiania, żeby start usługi nie trzymał procesora na pełnych obrotach.
const NADRABIANIE_PRZERWA_S: f64 = 0.2;

pub(crate) fn blad(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Runtime, tekst)
}

struct Opcje {
    model: PathBuf,
    biblioteka: PathBuf,
    stan: Option<PathBuf>,
    skarbiec: Option<PathBuf>,
    watki: usize,
    teksty: Vec<String>,
}

impl Opcje {
    fn czytaj(argv: &[String]) -> Result<Self, Blad> {
        let (mut model, mut biblioteka) = (None, None);
        let mut o = Self {
            model: PathBuf::new(),
            biblioteka: PathBuf::new(),
            stan: None,
            skarbiec: None,
            watki: 2,
            teksty: Vec::new(),
        };
        let mut reszta = argv.iter();
        while let Some(a) = reszta.next() {
            if !a.starts_with("--") {
                o.teksty.push(a.clone());
                continue;
            }
            let wartosc = reszta.next().ok_or_else(|| blad(format!("{a} wymaga wartości")))?;
            match a.as_str() {
                "--model" => model = Some(PathBuf::from(wartosc)),
                "--biblioteka" => biblioteka = Some(PathBuf::from(wartosc)),
                "--stan" => o.stan = Some(PathBuf::from(wartosc)),
                "--skarbiec" => o.skarbiec = Some(PathBuf::from(wartosc)),
                "--watki" => o.watki = wartosc.parse().map_err(|_| blad("--watki: liczba"))?,
                _ => return Err(blad(format!("nieznana opcja {a}"))),
            }
        }
        o.model = model.ok_or_else(|| blad("brak --model"))?;
        o.biblioteka = biblioteka.ok_or_else(|| blad("brak --biblioteka"))?;
        Ok(o)
    }
}

fn nadrob(model: &Model, skarbiec: &Path, stan: &Path) -> Result<(), Blad> {
    let sk = Skarbiec::nowy(skarbiec, stan)?;
    if !sk.root.is_dir() {
        println!("wektory: brak skarbca {}, nadrabianie pominięte", sk.root.display());
        return Ok(());
    }
    let mut indeks = Indeks::nowy(sk)?;
    indeks.odswiez(false, &mut |t| println!("{t}"))?;
    let wynik = indeks.odswiez_wektory(model, None, NADRABIANIE_PRZERWA_S)?;
    println!("{}", opis_wektorow(&wynik));
    Ok(())
}

fn serwuj(o: Opcje) -> Result<(), Blad> {
    let od = Instant::now();
    let stan = o.stan.ok_or_else(|| blad("brak --stan"))?;
    let model = Arc::new(Model::wczytaj(&o.model, &o.biblioteka, o.watki)?);
    let serwer = serwer::Serwer::nowy(model.clone(), Macierz::nowa(&stan, model.id(), model.wymiar()), &stan)?;
    println!(
        "wektory: {} (wymiar {}, wątki {}) gotowy w {:.1} s, port {}",
        model.id(),
        model.wymiar(),
        o.watki,
        od.elapsed().as_secs_f64(),
        serwer.port()
    );
    if let Some(skarbiec) = o.skarbiec {
        thread::spawn(move || {
            if let Err(e) = nadrob(&model, &skarbiec, &stan) {
                println!("wektory: nadrabianie nieudane: {e}");
            }
        });
    }
    serwer.dzialaj()
}

fn sprawdz(o: Opcje) -> Result<(), Blad> {
    let od = Instant::now();
    let model = Model::wczytaj(&o.model, &o.biblioteka, o.watki)?;
    let zaladowanie = od.elapsed().as_secs_f64();
    let teksty: Vec<String> = o.teksty.iter().map(|t| format!("query: {t}")).collect();
    let od = Instant::now();
    let wektory = model.osadz_pytanie(&teksty)?;
    println!(
        "{}",
        json!({"model": model.id(), "wymiar": model.wymiar(), "zaladowanie_s": zaladowanie,
               "ms": od.elapsed().as_secs_f64() * 1000.0, "wektory": wektory})
    );
    Ok(())
}

pub fn uruchom(argv: &[String]) -> i32 {
    let wynik = match argv.split_first().map(|(p, r)| (p.as_str(), r)) {
        Some(("serwuj", reszta)) => Opcje::czytaj(reszta).and_then(serwuj),
        Some(("sprawdz", reszta)) => Opcje::czytaj(reszta).and_then(sprawdz),
        _ => Err(blad(
            "użycie: jarvo skrypt wektory serwuj|sprawdz --model KATALOG --biblioteka ONNXRUNTIME [--stan KATALOG] \
             [--skarbiec KATALOG] [--watki N] [zdania]",
        )),
    };
    match wynik {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("wektory: {e}");
            1
        }
    }
}
