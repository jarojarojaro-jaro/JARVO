//! Natywny adapter aktualizacji Jarva: `jarvo update` i pomocnik panelu bez Pythona i PyO3.
//!
//! Logika przebiegu, blokad, pobierania, instalatora, diagnozy i sprzątania jest w `jarvo_logika_instalacji::aktualizacja`;
//! ta skrzynia wykonuje jej cechy (`Otoczenie`, `Zaplecze`, `Zaleznosci`) na systemie, procesach, sieci,
//! kanale nadzorcy (`jarvo-kanal`) i instalatorze wersji uruchamianym jako prawdziwy proces (`bin/jarvo` wersji
//! natywnej albo `python313 -I -u -X utf8 start.py` wersji Pythona). Nową wersję Rust z archiwum bez binarki
//! obsługuje `wydanie::zapewnij`.

mod otoczenie;
mod sygnaly;
mod wydanie;
mod zaleznosci;

use std::collections::HashMap;
use std::io::{self, Write};
use std::rc::Rc;

use serde_json::Value;

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::aktualizacja::{
    self as rdzen, BladAkt, Kontekst, LogBox, MagazynBox, OpcjePolecenia, WyjsciePolecenia,
};
use jarvo_logika_instalacji::ekran::{self, Ekran, Tryb};

use crate::otoczenie::{OtoczenieNatywne, ZapleczeNatywne};
use crate::zaleznosci::{ZaleznosciNatywne, czytaj_magazyn_natywny};

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn bool_pola(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

fn ref_pola(pola: &Value) -> Option<String> {
    match pole(pola, "ref") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) if !prawdziwa(v) => None,
        Some(v) => Some(tekst_pythona(v)),
    }
}

/// Wiersz na ekran: przy `--json` na stderr, inaczej na stdout. Zamknięty czytelnik (np. `| tail`) nie przerywa
/// przebiegu, jak `_pisz` w oryginale.
fn pisz_bezpiecznie(do_stderr: bool, tekst: &str) {
    if do_stderr {
        let mut wyjscie = io::stderr().lock();
        let _ = wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush());
    } else {
        let mut wyjscie = io::stdout().lock();
        let _ = wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush());
    }
}

fn blad_akt_do_bledu(e: BladAkt) -> Blad {
    match e {
        BladAkt::Blad(b) => b,
        BladAkt::Przerwanie => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladAkt::Wywolanie(w) => {
            let rodzaj = if w.typ == "BladAktualizacji" {
                Rodzaj::Aktualizacja
            } else if w.pobierania {
                Rodzaj::Pobieranie
            } else if w.typ == "BadZipFile" {
                Rodzaj::BadZip
            } else if w.archivum {
                Rodzaj::Tar
            } else if w.oserror {
                Rodzaj::System
            } else {
                Rodzaj::Aktualizacja
            };
            let tekst = if w.tekst.is_empty() { w.typ } else { w.tekst };
            Blad::komunikat(rodzaj, tekst)
        }
    }
}

/// `jarvo update [--sprawdz] [--ref REF] [--json] [--mimo-kart] [--po-kartach] | --pomocnik [--raz]`.
///
/// `pola` to namespace argparse (`jarvo_argumenty::Argumenty.pola`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let _handlery = sygnaly::Handlery::zainstaluj();
    let opcje = OpcjePolecenia {
        pomocnik: bool_pola(pola, "pomocnik"),
        raz: bool_pola(pola, "raz"),
        json: bool_pola(pola, "json"),
        r#ref: ref_pola(pola),
        sprawdz: bool_pola(pola, "sprawdz"),
        mimo_kart: bool_pola(pola, "mimo_kart"),
        po_kartach: bool_pola(pola, "po_kartach"),
    };
    let jako_json = opcje.json && !opcje.pomocnik;
    let mut ot = OtoczenieNatywne::nowy(env.clone());
    let mut z = ZapleczeNatywne;
    let mut d = ZaleznosciNatywne::nowy();
    let mut przerwanie = || sygnaly::sprawdz();
    let mut kontekst = Kontekst {
        d: &mut d,
        przerwanie: &mut przerwanie,
    };
    // człowiek przy terminalu widzi ekran jak przy instalacji; potok, panel, --json i --sprawdz: linia po linii
    let zywy = (!opcje.json && !opcje.pomocnik && !opcje.sprawdz)
        .then(|| Ekran::otworz(Tryb::Aktualizacja, false, &|n| env.get(n).cloned()))
        .flatten()
        .map(Rc::new);
    let ekran = zywy.clone();
    let log: LogBox = Box::new(move |tekst: &str| {
        match &ekran {
            Some(e) => e.wiersz(tekst),
            None => pisz_bezpiecznie(jako_json, tekst),
        }
        Ok(())
    });
    let magazyn: MagazynBox = Box::new(|u: &Uklad| czytaj_magazyn_natywny(u));
    let mut wypisz = |tekst: &str| -> Result<(), BladAkt> {
        pisz_bezpiecznie(false, tekst);
        Ok(())
    };
    let wynik = rdzen::polecenie(
        &mut kontekst,
        u,
        &mut ot,
        &mut z,
        &opcje,
        WyjsciePolecenia {
            log,
            magazyn,
            wypisz: &mut wypisz,
        },
    );
    let wynik = match wynik {
        Ok(kod) => Ok(kod),
        Err(BladAkt::Przerwanie) => Ok(130),
        Err(e) => Err(blad_akt_do_bledu(e)),
    };
    let Some(zywy) = zywy else {
        return wynik;
    };
    let kod = wynik.unwrap_or_else(|e| {
        zywy.wiersz(&format!("BŁĄD: {e}"));
        1
    });
    let dom = jarvo_fundament::system::dom().unwrap_or_default();
    zywy.koniec_aktualizacji(kod, &ekran::skrocona_sciezka(&u.logi.join("aktualizacja.log"), &dom));
    Ok(kod)
}
