//! Natywne wejście `pakiet.py`: pakiet do sklepów — metadane, grafiki i zrzuty
//! (`jarvo_rdzen::profiles_pakiet`).
//!
//! Implementuje trait `profiles_pakiet::Zaleznosci` bez Pythona: `mobile_lib` z
//! `jarvo_rdzen::profiles_mobile_lib`, paletę i serwer podglądu z `profiles_aplikacja`,
//! urządzenie testowe z `profiles_urzadzenie` oraz czytnik YAML dla scenariusza zrzutów.
//! Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia jak oryginalny skrypt
//! (`prog` to `pakiet.py`).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::prawdziwa;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::profiles_aplikacja;
use jarvo_rdzen::profiles_mobile_lib as ml;
use jarvo_rdzen::profiles_pakiet as rdzen;
use jarvo_rdzen::profiles_urzadzenie as urz;
use jarvo_rdzen::profiles_urzadzenie::Urzadzenie as _;
use serde_json::{Map, Value};

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn wypisz_blad_z(blad: &rdzen::BladZ<Blad>) {
    match blad {
        rdzen::BladZ::Pakiet(blad) | rdzen::BladZ::Inny(blad) => wypisz_blad(blad),
        rdzen::BladZ::Indeks(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  IndexError: {tekst}\n"
        )),
        rdzen::BladZ::LimitCzasu { argv, limit_s } => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  TimeoutExpired: Command '{:?}' timed out after {} seconds\n",
            argv, limit_s
        )),
    }
}

fn blad_aplikacji(blad: profiles_aplikacja::BladAplikacji) -> Blad {
    match blad {
        profiles_aplikacja::BladAplikacji::Rdzen(blad) => blad,
        profiles_aplikacja::BladAplikacji::Blad(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        profiles_aplikacja::BladAplikacji::Timeout { cmd, timeout } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{:?}' timed out after {timeout} seconds", cmd),
        ),
        profiles_aplikacja::BladAplikacji::IndexError(tekst) => Blad::komunikat(Rodzaj::Indeks, tekst),
    }
}

fn ma_skrypty(kat: &Path) -> bool {
    kat.join("pakiet.py").is_file()
        || (kat.join("kadry.cjs").is_file() && kat.join("zrzuty.cjs").is_file())
}

/// Katalog skryptów profilu `jarvo-mobile` (`profiles/jarvo-mobile/scripts`).
pub(crate) fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(repo).join("profiles").join("jarvo-mobile").join("scripts");
        if ma_skrypty(&kat) {
            return kat;
        }
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let kat = PathBuf::from(home);
        for przodek in kat.ancestors() {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    if let Ok(kat) = std::env::current_dir() {
        for przodek in kat.ancestors() {
            let p = przodek.join("profiles").join("jarvo-mobile").join("scripts");
            if ma_skrypty(&p) {
                return p;
            }
        }
    }
    PathBuf::from("profiles").join("jarvo-mobile").join("scripts")
}

struct SerwerNatywny {
    serwer: profiles_aplikacja::SerwerSpa,
}

impl rdzen::SerwerSpa<Blad> for SerwerNatywny {
    fn shutdown(&mut self) -> Result<(), Blad> {
        self.serwer.shutdown();
        Ok(())
    }
}

struct PakietUrzadzenie {
    adb: crate::urzadzenie::Adb,
    test: String,
    wpisy: Vec<Value>,
}

impl PakietUrzadzenie {
    fn nowe() -> Self {
        Self {
            adb: crate::urzadzenie::Adb::nowy(),
            test: String::new(),
            wpisy: Vec::new(),
        }
    }
}

impl rdzen::Urzadzenie<Blad> for PakietUrzadzenie {
    fn nowy_adb(&mut self) -> Result<(), Blad> {
        self.adb = crate::urzadzenie::Adb::nowy();
        Ok(())
    }

    fn polacz(&mut self) -> Result<(), rdzen::BladPolaczenia<Blad>> {
        match self.adb.polacz() {
            Ok(()) => Ok(()),
            Err(urz::BladUrzadzenia::Brak(tekst)) => Err(rdzen::BladPolaczenia::BrakUrzadzenia(tekst)),
            Err(inny) => Err(rdzen::BladPolaczenia::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn sh(&mut self, polecenie: &str) -> Result<String, rdzen::BladAdb<Blad>> {
        match self.adb.sh(polecenie, 60) {
            Ok(tekst) => Ok(tekst),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn zmiany(&mut self, test: &str) -> Result<(), Blad> {
        self.test = test.to_owned();
        self.wpisy.clear();
        Ok(())
    }

    fn zmien(
        &mut self,
        ustawienie: &str,
        wartosc: &str,
        polecenia: &[String],
        sprawdz: bool,
    ) -> Result<(), rdzen::BladAdb<Blad>> {
        match urz::zmien_wpis(
            &mut self.adb,
            &mut self.wpisy,
            &self.test,
            ustawienie,
            wartosc,
            polecenia,
            sprawdz,
        ) {
            Ok(()) => Ok(()),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn przywroc(&mut self) -> Result<Vec<String>, Blad> {
        urz::zmiany_przywroc(&mut self.adb, &mut self.wpisy)
            .map_err(crate::urzadzenie::blad_urzadzenia)
    }

    fn urzadzenie_testowe(&mut self) -> Result<bool, rdzen::BladAdb<Blad>> {
        match urz::urzadzenie_testowe(&mut self.adb) {
            Ok(wartosc) => Ok(wartosc.get("jednorazowe").is_some_and(prawdziwa)),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn odczytaj(
        &mut self,
        ustawienie: &str,
        jednorazowe: bool,
    ) -> Result<(Option<String>, bool), rdzen::BladAdb<Blad>> {
        match urz::odczytaj(&mut self.adb, ustawienie, jednorazowe) {
            Ok(wartosc) => Ok(wartosc),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, rdzen::BladAdb<Blad>> {
        match urz::zrzut(&mut self.adb, plik) {
            Ok(sciezka) => Ok(sciezka),
            Err(urz::BladUrzadzenia::Runtime(tekst)) => Err(rdzen::BladAdb::Runtime(tekst)),
            Err(inny) => Err(rdzen::BladAdb::Inny(crate::urzadzenie::blad_urzadzenia(inny))),
        }
    }

    fn czekaj_s(&mut self) -> Result<f64, Blad> {
        urz::czekaj_s_z_otoczenia()
    }
}

/// Zależności `profiles_pakiet` z gotowych modułów rdzenia.
pub(crate) struct ZaleznosciNatywne;

impl rdzen::Zaleznosci<Blad> for ZaleznosciNatywne {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, Blad> {
        Ok(katalog_skryptow())
    }

    fn ml_rok(&mut self) -> Result<i64, Blad> {
        let data = ml::dzis()?;
        Ok(i64::from(data.rok))
    }

    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
        ml::zapisz(sciezka, tresc)
    }

    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), Blad> {
        let info = ml::obraz(sciezka)?;
        Ok((info.szer, info.wys))
    }

    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, Blad> {
        let paleta = profiles_aplikacja::paleta(kolor).map_err(blad_aplikacji)?;
        match paleta {
            Value::Object(mapa) => mapa
                .get("jasny")
                .cloned()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "jasny")),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona_proste(&inne)),
            )),
        }
    }

    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, Blad> {
        wczytaj_yaml(sciezka)
    }

    fn serwer_spa(
        &mut self,
        dist: &Path,
        prefiks: &str,
    ) -> Result<(Box<dyn rdzen::SerwerSpa<Blad>>, u16), Blad> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let serwer =
            profiles_aplikacja::SerwerSpa::nowy(dist, prefiks, &mut przerwanie).map_err(blad_aplikacji)?;
        let port = serwer.port();
        Ok((Box::new(SerwerNatywny { serwer }), port))
    }

    fn urzadzenie(&mut self) -> Result<Box<dyn rdzen::Urzadzenie<Blad>>, Blad> {
        Ok(Box::new(PakietUrzadzenie::nowe()))
    }

    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
        if blad {
            wypisz_stderr(tekst);
        } else {
            wypisz_stdout(tekst);
        }
        Ok(())
    }
}

fn typ_pythona_proste(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_f64() {
                "float"
            } else {
                "int"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

// ------------------------------------------------------------------ YAML (scenariusz zrzutów i profil zgodności)

fn blad_yaml(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

#[derive(Clone)]
struct LiniaYaml {
    wciecie: usize,
    tresc: String,
}

/// `yaml.safe_load(Path(...).read_text(encoding="utf-8"))` dla plików scenariusza, profilu i nauki.
pub(crate) fn wczytaj_yaml(sciezka: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
    parsuj_yaml(&tekst)
}

fn parsuj_yaml(tekst: &str) -> Result<Value, Blad> {
    let tekst = tekst_bez_bom(tekst);
    let mut linie: Vec<LiniaYaml> = Vec::new();
    for surowa in tekst.split('\n') {
        let bez_komentarza = usun_komentarz_yaml(surowa);
        let przycieta = bez_komentarza.trim_end_matches(|c| c == ' ' || c == '\t');
        if przycieta.trim().is_empty() {
            continue;
        }
        let wciecie = przycieta.bytes().take_while(|&b| b == b' ').count();
        let tresc = przycieta[wciecie..].to_owned();
        if tresc == "---" || tresc == "..." {
            continue;
        }
        linie.push(LiniaYaml { wciecie, tresc });
    }
    if linie.is_empty() {
        return Ok(Value::Null);
    }
    let pierwsze_wciecie = linie[0].wciecie;
    let mut parser = ParserYaml { linie, i: 0 };
    let wartosc = parser.parsuj_wezel(pierwsze_wciecie)?;
    if parser.i < parser.linie.len() {
        return Err(blad_yaml("dodatkowa treść po dokumencie YAML"));
    }
    Ok(wartosc)
}

fn tekst_bez_bom(tekst: &str) -> &str {
    tekst.strip_prefix('\u{feff}').unwrap_or(tekst)
}

fn usun_komentarz_yaml(linia: &str) -> String {
    let znaki: Vec<char> = linia.chars().collect();
    let mut wynik = String::new();
    let mut cudzyslow: Option<char> = None;
    let mut poprzedni: Option<char> = None;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            wynik.push(c);
            if q == '"' && c == '\\' && i + 1 < znaki.len() {
                wynik.push(znaki[i + 1]);
                poprzedni = Some(znaki[i + 1]);
                i += 2;
                continue;
            }
            if q == '\'' && c == '\'' && i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                wynik.push('\'');
                poprzedni = Some('\'');
                i += 2;
                continue;
            }
            if c == q {
                cudzyslow = None;
            }
        } else {
            let poczatek = match poprzedni {
                None => true,
                Some(p) => p == ' ' || p == '\t' || matches!(p, ':' | ',' | '[' | '{' | '-' | '?'),
            };
            if (c == '\'' || c == '"') && poczatek {
                cudzyslow = Some(c);
                wynik.push(c);
            } else if c == '#' && (i == 0 || matches!(poprzedni, Some(' ') | Some('\t'))) {
                break;
            } else {
                wynik.push(c);
            }
        }
        poprzedni = Some(c);
        i += 1;
    }
    wynik
}

fn jest_elementem_sekwencji(tresc: &str) -> bool {
    tresc == "-" || tresc.starts_with("- ") || tresc.starts_with("-\t")
}

struct ParserYaml {
    linie: Vec<LiniaYaml>,
    i: usize,
}

impl ParserYaml {
    fn parsuj_wezel(&mut self, wciecie: usize) -> Result<Value, Blad> {
        let Some((wciecie_l, tresc_l)) = self
            .linie
            .get(self.i)
            .map(|linia| (linia.wciecie, linia.tresc.clone()))
        else {
            return Ok(Value::Null);
        };
        if wciecie_l < wciecie {
            return Ok(Value::Null);
        }
        if jest_elementem_sekwencji(&tresc_l) {
            return self.parsuj_sekwencje(wciecie_l);
        }
        if podziel_klucz(&tresc_l)?.is_some() {
            return self.parsuj_mape(wciecie_l);
        }
        let wartosc = parsuj_inline(&tresc_l)?;
        self.i += 1;
        Ok(wartosc)
    }

    fn parsuj_mape(&mut self, wciecie: usize) -> Result<Value, Blad> {
        let mut mapa = Map::new();
        while self.i < self.linie.len() {
            let wciecie_l = self.linie[self.i].wciecie;
            let tresc_l = self.linie[self.i].tresc.clone();
            if wciecie_l < wciecie {
                break;
            }
            if wciecie_l > wciecie {
                return Err(blad_yaml("nieoczekiwane wcięcie w mapie YAML"));
            }
            if jest_elementem_sekwencji(&tresc_l) {
                break;
            }
            let Some((klucz, wartosc_tekst)) = podziel_klucz(&tresc_l)? else {
                return Err(blad_yaml("oczekiwano wpisu mapy YAML"));
            };
            self.i += 1;
            let nastepna = self
                .linie
                .get(self.i)
                .map(|linia| (linia.wciecie, jest_elementem_sekwencji(&linia.tresc)));
            let wartosc = if wartosc_tekst.is_empty() {
                match nastepna {
                    Some((glebsze, _)) if glebsze > wciecie => self.parsuj_wezel(glebsze)?,
                    Some((rowne, true)) if rowne == wciecie => self.parsuj_sekwencje(wciecie)?,
                    _ => Value::Null,
                }
            } else if wartosc_tekst == "|" || wartosc_tekst == "|-" || wartosc_tekst == ">" || wartosc_tekst == ">-" {
                self.parsuj_blok_scalara(wciecie, &wartosc_tekst)?
            } else {
                parsuj_inline(&wartosc_tekst)?
            };
            mapa.insert(klucz, wartosc);
        }
        Ok(Value::Object(mapa))
    }

    fn parsuj_sekwencje(&mut self, wciecie: usize) -> Result<Value, Blad> {
        let mut lista = Vec::new();
        while self.i < self.linie.len() {
            let wciecie_l = self.linie[self.i].wciecie;
            let tresc_l = self.linie[self.i].tresc.clone();
            if wciecie_l < wciecie {
                break;
            }
            if wciecie_l > wciecie {
                return Err(blad_yaml("nieoczekiwane wcięcie w liście YAML"));
            }
            if !jest_elementem_sekwencji(&tresc_l) {
                break;
            }
            let po_kresce = &tresc_l[1..];
            let spacje = po_kresce.chars().take_while(|&c| c == ' ' || c == '\t').count();
            let reszta = po_kresce.trim_start_matches(|c| c == ' ' || c == '\t');
            if reszta.is_empty() {
                self.i += 1;
                let nastepna_wciecie = self.linie.get(self.i).map(|linia| linia.wciecie);
                let wartosc = match nastepna_wciecie {
                    Some(glebsze) if glebsze > wciecie => self.parsuj_wezel(glebsze)?,
                    _ => Value::Null,
                };
                lista.push(wartosc);
                continue;
            }
            if podziel_klucz(reszta)?.is_some() {
                let nowe_wciecie = wciecie + 1 + spacje;
                let nowa_tresc = format!("{}{}", " ".repeat(nowe_wciecie), reszta);
                self.linie[self.i] = LiniaYaml {
                    wciecie: nowe_wciecie,
                    tresc: nowa_tresc,
                };
                let wartosc = self.parsuj_mape(nowe_wciecie)?;
                lista.push(wartosc);
                continue;
            }
            let wartosc = parsuj_inline(reszta)?;
            self.i += 1;
            lista.push(wartosc);
        }
        Ok(Value::Array(lista))
    }

    fn parsuj_blok_scalara(&mut self, wciecie_rodzica: usize, naglowek: &str) -> Result<Value, Blad> {
        let styl = naglowek.chars().next().unwrap_or('|');
        let trim = naglowek.contains('-');
        let mut czesci: Vec<String> = Vec::new();
        while self.i < self.linie.len() {
            let (wciecie_l, tresc_l) = {
                let linia = &self.linie[self.i];
                (linia.wciecie, linia.tresc.clone())
            };
            if wciecie_l <= wciecie_rodzica {
                break;
            }
            czesci.push(tresc_l);
            self.i += 1;
        }
        let mut wynik = if styl == '>' {
            czesci.join(" ")
        } else {
            czesci.join("\n")
        };
        if !trim {
            wynik.push('\n');
        }
        Ok(Value::String(wynik))
    }
}

fn parsuj_inline(tekst: &str) -> Result<Value, Blad> {
    let t = tekst.trim();
    if t.is_empty() {
        return Ok(Value::Null);
    }
    if let Some(wnetrze) = t.strip_prefix('[') {
        let wnetrze = wnetrze
            .strip_suffix(']')
            .ok_or_else(|| blad_yaml("niezamknięta lista YAML"))?;
        let czesci = podziel_flow(wnetrze)?;
        let mut lista = Vec::with_capacity(czesci.len());
        for czesc in czesci {
            lista.push(parsuj_inline(&czesc)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Some(wnetrze) = t.strip_prefix('{') {
        let wnetrze = wnetrze
            .strip_suffix('}')
            .ok_or_else(|| blad_yaml("niezamknięta mapa YAML"))?;
        let czesci = podziel_flow(wnetrze)?;
        let mut mapa = Map::new();
        for czesc in czesci {
            let (klucz, wartosc) = podziel_klucz_flow(&czesc)?
                .ok_or_else(|| blad_yaml("oczekiwano wpisu mapy YAML"))?;
            mapa.insert(parsuj_klucz(&klucz)?, parsuj_inline(&wartosc)?);
        }
        return Ok(Value::Object(mapa));
    }
    if t.starts_with('\'') || t.starts_with('"') {
        let (wartosc, zuzyte) = parsuj_cudzyslow(t)?;
        let reszta: String = t.chars().skip(zuzyte).collect();
        if !reszta.trim().is_empty() {
            return Err(blad_yaml("dodatkowa treść po napisie YAML"));
        }
        return Ok(Value::String(wartosc));
    }
    Ok(parsuj_skalar(t))
}

fn podziel_flow(wnetrze: &str) -> Result<Vec<String>, Blad> {
    let znaki: Vec<char> = wnetrze.chars().collect();
    let mut wynik: Vec<String> = Vec::new();
    let mut biezacy = String::new();
    let mut cudzyslow: Option<char> = None;
    let mut glebokosc = 0i32;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            biezacy.push(c);
            if q == '"' && c == '\\' && i + 1 < znaki.len() {
                biezacy.push(znaki[i + 1]);
                i += 2;
                continue;
            }
            if q == '\'' && c == '\'' && i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                biezacy.push('\'');
                i += 2;
                continue;
            }
            if c == q {
                cudzyslow = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => {
                cudzyslow = Some(c);
                biezacy.push(c);
            }
            '[' | '{' => {
                glebokosc += 1;
                biezacy.push(c);
            }
            ']' | '}' => {
                glebokosc -= 1;
                if glebokosc < 0 {
                    return Err(blad_yaml("niedomknięta kolekcja YAML"));
                }
                biezacy.push(c);
            }
            ',' if glebokosc == 0 => {
                let czesc = biezacy.trim();
                if !czesc.is_empty() {
                    wynik.push(czesc.to_owned());
                }
                biezacy.clear();
            }
            _ => biezacy.push(c),
        }
        i += 1;
    }
    if cudzyslow.is_some() || glebokosc != 0 {
        return Err(blad_yaml("niezamknięta kolekcja YAML"));
    }
    let czesc = biezacy.trim();
    if !czesc.is_empty() {
        wynik.push(czesc.to_owned());
    }
    Ok(wynik)
}

fn podziel_klucz(tekst: &str) -> Result<Option<(String, String)>, Blad> {
    podziel_klucz_w(tekst, true)
}

fn podziel_klucz_flow(tekst: &str) -> Result<Option<(String, String)>, Blad> {
    podziel_klucz_w(tekst, false)
}

fn podziel_klucz_w(tekst: &str, wymagaj_spacji: bool) -> Result<Option<(String, String)>, Blad> {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut cudzyslow: Option<char> = None;
    let mut glebokosc = 0i32;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            if q == '"' && c == '\\' {
                i += 2;
                continue;
            }
            if q == '\'' && c == '\'' && i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                i += 2;
                continue;
            }
            if c == q {
                cudzyslow = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => cudzyslow = Some(c),
            '[' | '{' => glebokosc += 1,
            ']' | '}' => glebokosc -= 1,
            ':' if glebokosc == 0 => {
                let nastepny = znaki.get(i + 1).copied();
                let dobre = !wymagaj_spacji || nastepny.is_none() || matches!(nastepny, Some(' ') | Some('\t'));
                if dobre {
                    let klucz: String = znaki[..i].iter().collect();
                    let wartosc: String = znaki[i + 1..].iter().collect();
                    let klucz = klucz.trim();
                    if klucz.is_empty() {
                        return Err(blad_yaml("pusty klucz mapy YAML"));
                    }
                    return Ok(Some((klucz.to_owned(), wartosc.trim().to_owned())));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(None)
}

fn parsuj_klucz(tekst: &str) -> Result<String, Blad> {
    let t = tekst.trim();
    if t.starts_with('\'') || t.starts_with('"') {
        let (wartosc, zuzyte) = parsuj_cudzyslow(t)?;
        let reszta: String = t.chars().skip(zuzyte).collect();
        if !reszta.trim().is_empty() {
            return Err(blad_yaml("dodatkowa treść po kluczu YAML"));
        }
        return Ok(wartosc);
    }
    Ok(t.to_owned())
}

fn parsuj_cudzyslow(tekst: &str) -> Result<(String, usize), Blad> {
    let znaki: Vec<char> = tekst.chars().collect();
    let Some(&q) = znaki.first() else {
        return Err(blad_yaml("brak cudzysłowu w YAML"));
    };
    if q != '\'' && q != '"' {
        return Err(blad_yaml("brak cudzysłowu w YAML"));
    }
    let mut wynik = String::new();
    let mut i = 1usize;
    while i < znaki.len() {
        let c = znaki[i];
        if q == '\'' {
            if c == '\'' {
                if znaki.get(i + 1) == Some(&'\'') {
                    wynik.push('\'');
                    i += 2;
                } else {
                    return Ok((wynik, i + 1));
                }
            } else {
                wynik.push(c);
                i += 1;
            }
        } else if c == '\\' {
            i += 1;
            let Some(&e) = znaki.get(i) else {
                return Err(blad_yaml("niezamknięty cudzysłów w YAML"));
            };
            i += 1;
            match e {
                '0' => wynik.push('\0'),
                'a' => wynik.push('\u{07}'),
                'b' => wynik.push('\u{08}'),
                't' | '\t' => wynik.push('\t'),
                'n' => wynik.push('\n'),
                'v' => wynik.push('\u{0b}'),
                'f' => wynik.push('\u{0c}'),
                'r' => wynik.push('\r'),
                'e' => wynik.push('\u{1b}'),
                ' ' => wynik.push(' '),
                '"' => wynik.push('"'),
                '/' => wynik.push('/'),
                '\\' => wynik.push('\\'),
                'N' => wynik.push('\u{85}'),
                '_' => wynik.push('\u{a0}'),
                'L' => wynik.push('\u{2028}'),
                'P' => wynik.push('\u{2029}'),
                'x' | 'u' | 'U' => {
                    let ile = match e {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut kod = 0u32;
                    for _ in 0..ile {
                        let Some(&z) = znaki.get(i) else {
                            return Err(blad_yaml("niepełny znak Unicode w YAML"));
                        };
                        let Some(cyfra) = z.to_digit(16) else {
                            return Err(blad_yaml("zły znak Unicode w YAML"));
                        };
                        kod = kod * 16 + cyfra;
                        i += 1;
                    }
                    let Some(ch) = char::from_u32(kod) else {
                        return Err(blad_yaml("zły kod Unicode w YAML"));
                    };
                    wynik.push(ch);
                }
                inne => wynik.push(inne),
            }
        } else if c == '"' {
            return Ok((wynik, i + 1));
        } else {
            wynik.push(c);
            i += 1;
        }
    }
    Err(blad_yaml("niezamknięty cudzysłów w YAML"))
}

fn parsuj_skalar(tekst: &str) -> Value {
    let t = tekst.trim();
    match t {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => return Value::Bool(true),
        "false" | "False" | "FALSE" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => return Value::Bool(false),
        _ => {}
    }
    if let Some(wartosc) = parsuj_int_yaml(t) {
        return Value::Number(wartosc.into());
    }
    if let Some(wartosc) = parsuj_float_yaml(t)
        && let Some(liczba) = serde_json::Number::from_f64(wartosc)
    {
        return Value::Number(liczba);
    }
    Value::String(t.to_owned())
}

fn parsuj_int_yaml(t: &str) -> Option<i64> {
    let (znak, reszta) = if let Some(r) = t.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, t)
    };
    if reszta.is_empty() {
        return None;
    }
    let (podstawa, cyfry) = if let Some(r) = reszta.strip_prefix("0x").or_else(|| reszta.strip_prefix("0X")) {
        (16u32, r)
    } else if let Some(r) = reszta.strip_prefix("0o").or_else(|| reszta.strip_prefix("0O")) {
        (8u32, r)
    } else {
        (10u32, reszta)
    };
    if cyfry.is_empty() || !cyfry.chars().all(|c| c == '_' || c.is_digit(podstawa)) {
        return None;
    }
    let czyste: String = cyfry.chars().filter(|&c| c != '_').collect();
    if czyste.is_empty() {
        return None;
    }
    let wartosc = i64::from_str_radix(&czyste, podstawa).ok()?;
    Some(znak * wartosc)
}

fn parsuj_float_yaml(t: &str) -> Option<f64> {
    if !(t.contains('.') || t.contains('e') || t.contains('E')) {
        return None;
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E' | '_'))
    {
        return None;
    }
    jarvo_rdzen::fundament::json::parsuj::<f64>(t)
}

/// Uruchamia `pakiet.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main::<Blad>(&mut zaleznosci, "pakiet.py", argv, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod(kod)) | Ok(rdzen::WynikMain::Wyjscie(kod)) => kod,
        Err(blad) => {
            wypisz_blad_z(&blad);
            1
        }
    }
}
