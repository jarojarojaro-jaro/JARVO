//! Lista agentów aplikacji Jarvo: flota z fleet.json wtyczki (generowany z fleet.yaml przez hqbuild) i, tylko przy
//! `JARVO_E2E=1`, agenci testowi z `<dane>/jarvo/state/agenci.json` (wpisy `"test": true`, profile `test-e2e-*`
//! zakładane i sprzątane przez test E2E). Własni agenci właściciela (`agenci.json` bez `test`) przyjdą w etapie 8;
//! do tego czasu takie wpisy są pomijane.
//!
//! Logika bez Pythona: operacje na obiektach (słowniki, listy, zbiory, ścieżki) i funkcje modułu idą przez cechę
//! [`Otoczenie`], implementowaną w wiązaniu PyO3. Dzięki temu zachowanie (kolejność odczytów, wyjątki, monkeypatch)
//! zostaje w rdzeniu, a wiązanie tylko tłumaczy obiekty.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::{self, Kodowanie};
use crate::system;

/// Wzór nazwy profilu (`PROFIL_RE`): małe litery, cyfry i myślnik.
pub const WZOR_PROFILU: &str = r"^[a-z0-9-]+$";
/// Wzór uchwytu agenta (`UCHWYT_RE`): mała litera i od 1 do 15 małych liter lub cyfr.
pub const WZOR_UCHWYTU: &str = r"^[a-z][a-z0-9]{1,15}$";
/// Wzór profilu agenta testowego (`TEST_RE`): `test-e2e-` i od 1 do 12 małych liter lub cyfr.
pub const WZOR_TESTU: &str = r"^test-e2e-[a-z0-9]{1,12}$";
/// Wzór klucza wpisu sesji omp: od 1 do 64 znaków, pierwszy alfanumeryczny.
pub const WZOR_KLUCZA_SESJI: &str = r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}";
/// Pokoje aplikacji (`POKOJE` = fleetlib.HQ_ROOMS).
pub const POKOJE: [&str; 10] = [
    "bridge",
    "study",
    "devlab",
    "atelier",
    "filmstudio",
    "workshop",
    "office",
    "radar",
    "apps",
    "control",
];

/// `PROFIL_RE.fullmatch(s)`: małe litery ASCII, cyfry i myślnik, co najmniej jeden znak.
pub fn profil_pasuje(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `UCHWYT_RE.fullmatch(s)`: mała litera ASCII, potem od 1 do 15 małych liter lub cyfr.
pub fn uchwyt_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=16).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `TEST_RE.fullmatch(s)`: `test-e2e-` i od 1 do 12 małych liter lub cyfr.
pub fn test_pasuje(s: &str) -> bool {
    let reszta = match s.strip_prefix("test-e2e-") {
        Some(r) => r,
        None => return false,
    };
    (1..=12).contains(&reszta.len())
        && reszta
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// `re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", s)`.
pub fn klucz_sesji_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

/// `e2e()`: `os.environ.get("JARVO_E2E") == "1"`.
pub fn e2e_z_wartosci(wartosc: Option<&str>) -> bool {
    wartosc == Some("1")
}

/// Ścieżki modułu: `HOME`, `JARVO_DIR`, `AGENCI_JSON`, `FLEET_JSON`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sciezki {
    pub home: PathBuf,
    pub jarvo_dir: PathBuf,
    pub agenci_json: PathBuf,
    pub fleet_json: PathBuf,
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    match n.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => n,
    }
}

fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if system::nazwa(&p).is_empty() {
        let klasa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "{klasa}({}) has an empty name",
                system::repr_napisu(&p.to_string_lossy())
            ),
        ));
    }
    let rodzic = rodzic_pathlib(&p);
    Ok(system::pathlib(rodzic.join(nazwa).as_os_str()))
}

/// Ścieżki modułu z pliku wtyczki (`__file__`), korzenia danych i `JARVO_DATA_DIR`.
pub fn sciezki(plik: &Path, home: &Path, env_data_dir: Option<&str>) -> Result<Sciezki, Blad> {
    let home = system::pathlib(home.as_os_str());
    let jarvo_dir = match env_data_dir {
        Some(v) => system::pathlib(OsStr::new(v)),
        None => system::pathlib(home.join("jarvo").as_os_str()),
    };
    let agenci_json = system::pathlib(jarvo_dir.join("state").join("agenci.json").as_os_str());
    let fleet_json = z_nazwa(plik, "fleet.json")?;
    Ok(Sciezki {
        home,
        jarvo_dir,
        agenci_json,
        fleet_json,
    })
}

/// `_czytaj(sciezka)`: `json.loads(Path(sciezka).read_text(encoding="utf-8"))` albo `None` przy błędzie.
pub fn czytaj_json(sciezka: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    serde_json::from_str::<Value>(&tekst).ok()
}

/// Błąd operacji na obiektach Pythona; w wiązaniu to wyjątek Pythona, w testach własny typ.
pub trait Otoczenie: Sized {
    type Obiekt: Clone;
    type Blad: std::fmt::Debug;

    fn zadne(&mut self) -> Self::Obiekt;
    fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad>;
    fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad>;
    fn czy_none(&mut self, o: &Self::Obiekt) -> bool;
    fn czy_tekst(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn czy_prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt;
    fn int_obiekt(&mut self, i: i64) -> Self::Obiekt;
    fn tekst_obiekt(&mut self, s: &str) -> Self::Obiekt;
    fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad>;
    fn nowy_slownik(&mut self) -> Result<Self::Obiekt, Self::Blad>;
    fn nowy_zbior(&mut self) -> Result<Self::Obiekt, Self::Blad>;
    fn ustaw_item_klucz(
        &mut self,
        o: &mut Self::Obiekt,
        klucz: &Self::Obiekt,
        wartosc: Self::Obiekt,
    ) -> Result<(), Self::Blad>;
    fn z_json(&mut self, v: &Value) -> Result<Self::Obiekt, Self::Blad>;
    fn sciezka_obiekt(&mut self, p: &Path) -> Result<Self::Obiekt, Self::Blad>;

    fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn get(
        &mut self,
        o: &Self::Obiekt,
        klucz: &str,
        domyslny: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn items(&mut self, o: &Self::Obiekt) -> Result<Vec<(Self::Obiekt, Self::Obiekt)>, Self::Blad>;
    fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad>;
    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn dodaj(&mut self, o: &mut Self::Obiekt, element: &Self::Obiekt) -> Result<(), Self::Blad>;
    fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn mniejsze(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn repr(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad>;

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad;

    fn wywolaj(&mut self, f: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn stat_mtime_ns(&mut self, p: &Self::Obiekt) -> Result<Option<i64>, Self::Blad>;

    fn uruchom_czytaj(&mut self, p: &Path) -> Result<Self::Obiekt, Self::Blad> {
        czytaj_domyslny(self, p)
    }

    fn uruchom_z_floty(&mut self, dane: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        z_floty(self, dane)
    }

    fn uruchom_testowi(
        &mut self,
        dane: &Self::Obiekt,
        zajete: &mut Self::Obiekt,
    ) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        testowi(self, dane, zajete)
    }

    fn uruchom_rozmowcy_floty(&mut self, lista: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        rozmowcy_floty(self, lista)
    }

    fn uruchom_rozmowcy_sesji(&mut self, wpisy: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        rozmowcy_sesji(self, wpisy)
    }

    fn profil_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(profil_pasuje(tekst))
    }

    fn uchwyt_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(uchwyt_pasuje(tekst))
    }

    fn test_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(test_pasuje(tekst))
    }

    fn klucz_sesji_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(klucz_sesji_pasuje(tekst))
    }

    fn pokoj_w_pokojach(&mut self, wartosc: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let tekst = self.tekst(wartosc)?;
        Ok(POKOJE.contains(&tekst.as_str()))
    }
}

/// `_czytaj` z domyślnym odczytem pliku JSON.
pub fn czytaj_domyslny<C: Otoczenie>(ot: &mut C, sciezka: &Path) -> Result<C::Obiekt, C::Blad> {
    match czytaj_json(sciezka) {
        Some(v) => ot.z_json(&v),
        None => Ok(ot.zadne()),
    }
}

fn domyslny_tekst<C: Otoczenie>(ot: &mut C) -> Result<C::Obiekt, C::Blad> {
    ot.tekst_obiekt("")
}

fn prawda_lub_domyslny<C: Otoczenie>(
    ot: &mut C,
    wartosc: &C::Obiekt,
) -> Result<C::Obiekt, C::Blad> {
    if ot.prawda(wartosc)? {
        Ok(wartosc.clone())
    } else {
        domyslny_tekst(ot)
    }
}

/// Agenci floty w kształcie aplikacji (Agent, docs/HQ.md „Rozmowy”); kolejność jak we fleet.yaml.
pub fn z_floty<C: Otoczenie>(ot: &mut C, dane: &C::Obiekt) -> Result<Vec<C::Obiekt>, C::Blad> {
    let mut out = Vec::new();
    if !ot.czy_slownik(dane)? {
        return Ok(out);
    }
    let zrodlo = if ot.prawda(dane)? {
        dane.clone()
    } else {
        ot.nowy_slownik()?
    };
    let domyslna_lista = ot.lista_obiekt(Vec::new())?;
    let agenci = ot.get(&zrodlo, "agents", &domyslna_lista)?;
    for a in ot.iteruj(&agenci)? {
        if !ot.czy_slownik(&a)? {
            continue;
        }
        let nazwa_test = ot.get_opt(&a, "name")?;
        if !ot.prawda(&nazwa_test)? {
            continue;
        }
        let en_get = ot.get_opt(&a, "en")?;
        let en = if ot.prawda(&en_get)? {
            en_get
        } else {
            ot.nowy_slownik()?
        };
        let nazwa = ot.get_item(&a, "name")?;
        let handle_get = ot.get_opt(&a, "handle")?;
        let handle = prawda_lub_domyslny(ot, &handle_get)?;
        let aliasy_get = ot.get_opt(&a, "aliasy")?;
        let aliasy = if ot.prawda(&aliasy_get)? {
            let elementy = ot.iteruj(&aliasy_get)?;
            ot.lista_obiekt(elementy)?
        } else {
            ot.lista_obiekt(Vec::new())?
        };
        let short = ot.get_opt(&a, "short")?;
        let nazwa_wysw = if ot.prawda(&short)? {
            short
        } else {
            let title = ot.get_opt(&a, "title")?;
            if ot.prawda(&title)? {
                title
            } else {
                ot.get_item(&a, "name")?
            }
        };
        let en_title = ot.get_opt(&en, "title")?;
        let nazwa_en = if ot.prawda(&en_title)? {
            en_title
        } else {
            let short2 = ot.get_opt(&a, "short")?;
            prawda_lub_domyslny(ot, &short2)?
        };
        let emoji_get = ot.get_opt(&a, "emoji")?;
        let emoji = prawda_lub_domyslny(ot, &emoji_get)?;
        let kind_get = ot.get_opt(&a, "kind")?;
        let rodzaj = prawda_lub_domyslny(ot, &kind_get)?;
        let desc_get = ot.get_opt(&a, "description")?;
        let opis = prawda_lub_domyslny(ot, &desc_get)?;
        let desc_en_get = ot.get_opt(&en, "description")?;
        let opis_en = prawda_lub_domyslny(ot, &desc_en_get)?;
        let rola_get = ot.get_opt(&a, "rola")?;
        let rola = prawda_lub_domyslny(ot, &rola_get)?;
        let rola_en_get = ot.get_opt(&en, "rola")?;
        let rola_en = prawda_lub_domyslny(ot, &rola_en_get)?;
        let room_get = ot.get_opt(&a, "room")?;
        let pokoj = prawda_lub_domyslny(ot, &room_get)?;
        let model_get = ot.get_opt(&a, "model")?;
        let model = prawda_lub_domyslny(ot, &model_get)?;
        let autonomia_get = ot.get_opt(&a, "autonomy_max")?;
        let autonomia = prawda_lub_domyslny(ot, &autonomia_get)?;
        let marka_get = ot.get_opt(&a, "marka")?;
        let marka = prawda_lub_domyslny(ot, &marka_get)?;
        let wlasny_get = ot.get_opt(&a, "wlasny")?;
        let wlasny_b = ot.prawda(&wlasny_get)?;
        let wlasny = ot.bool_obiekt(wlasny_b);
        let prywatny_get = ot.get_opt(&a, "prywatny")?;
        let prywatny_b = ot.prawda(&prywatny_get)?;
        let prywatny = ot.bool_obiekt(prywatny_b);
        let temat = ot.zadne();
        let test = ot.bool_obiekt(false);
        let stan = ot.tekst_obiekt("aktywny")?;
        let element = ot.slownik_obiekt(vec![
            ("name".to_string(), nazwa),
            ("handle".to_string(), handle),
            ("aliasy".to_string(), aliasy),
            ("nazwa".to_string(), nazwa_wysw),
            ("nazwa_en".to_string(), nazwa_en),
            ("emoji".to_string(), emoji),
            ("rodzaj".to_string(), rodzaj),
            ("opis".to_string(), opis),
            ("opis_en".to_string(), opis_en),
            ("rola".to_string(), rola),
            ("rola_en".to_string(), rola_en),
            ("pokoj".to_string(), pokoj),
            ("model".to_string(), model),
            ("autonomia".to_string(), autonomia),
            ("marka".to_string(), marka),
            ("wlasny".to_string(), wlasny),
            ("prywatny".to_string(), prywatny),
            ("temat_tg".to_string(), temat),
            ("test".to_string(), test),
            ("stan".to_string(), stan),
        ])?;
        out.push(element);
    }
    Ok(out)
}

fn mniejsze_klucze<C: Otoczenie>(
    ot: &mut C,
    a0: &C::Obiekt,
    a1: &C::Obiekt,
    b0: &C::Obiekt,
    b1: &C::Obiekt,
) -> Result<bool, C::Blad> {
    if ot.rowne(a0, b0)? {
        ot.mniejsze(a1, b1)
    } else {
        ot.mniejsze(a0, b0)
    }
}

fn sortuj_pary<C: Otoczenie>(
    ot: &mut C,
    pary: &mut [(C::Obiekt, C::Obiekt)],
) -> Result<(), C::Blad> {
    let mut i = 1;
    while i < pary.len() {
        let mut j = i;
        while j > 0 {
            let mniejsze = mniejsze_klucze(
                ot,
                &pary[j].0,
                &pary[j].1,
                &pary[j - 1].0,
                &pary[j - 1].1,
            )?;
            if !mniejsze {
                break;
            }
            pary.swap(j, j - 1);
            j -= 1;
        }
        i += 1;
    }
    Ok(())
}

/// Wpisy `"test": true` z agenci.json (klucz = nazwa profilu `test-e2e-*`); uchwyt zajęty przez flotę albo alias
/// innego agenta odpada (mapa wzmianek ma zostać jednoznaczna).
pub fn testowi<C: Otoczenie>(
    ot: &mut C,
    dane: &C::Obiekt,
    zajete: &mut C::Obiekt,
) -> Result<Vec<C::Obiekt>, C::Blad> {
    let mut out = Vec::new();
    if !ot.czy_slownik(dane)? {
        return Ok(out);
    }
    let mut pary = ot.items(dane)?;
    sortuj_pary(ot, &mut pary)?;
    for (nazwa_profilu, w) in pary {
        if !ot.czy_slownik(&w)? {
            continue;
        }
        let test = ot.get_opt(&w, "test")?;
        if !ot.czy_prawda(&test)? {
            continue;
        }
        let nazwa_tekst = ot.tekst(&nazwa_profilu)?;
        if !ot.test_pasuje(&nazwa_tekst)? {
            continue;
        }
        let handle_get = ot.get_opt(&w, "handle")?;
        let uchwyt = if ot.prawda(&handle_get)? {
            ot.tekst(&handle_get)?
        } else {
            String::new()
        };
        if !ot.uchwyt_pasuje(&uchwyt)? {
            continue;
        }
        let uchwyt_obj = ot.tekst_obiekt(&uchwyt)?;
        if ot.zawiera(zajete, &uchwyt_obj)? {
            continue;
        }
        if ot.zawiera(zajete, &nazwa_profilu)? {
            continue;
        }
        ot.dodaj(zajete, &uchwyt_obj)?;
        ot.dodaj(zajete, &nazwa_profilu)?;

        let nazwa_get = ot.get_opt(&w, "nazwa")?;
        let nazwa_out = if ot.prawda(&nazwa_get)? {
            ot.tekst(&nazwa_get)?
        } else {
            ot.tekst(&nazwa_profilu)?
        };
        let nazwa_get2 = ot.get_opt(&w, "nazwa")?;
        let nazwa_en_out = if ot.prawda(&nazwa_get2)? {
            ot.tekst(&nazwa_get2)?
        } else {
            ot.tekst(&nazwa_profilu)?
        };
        let opis_get = ot.get_opt(&w, "opis")?;
        let opis_out = if ot.prawda(&opis_get)? {
            ot.tekst(&opis_get)?
        } else {
            "Agent testowy E2E".to_string()
        };
        let rola_get = ot.get_opt(&w, "rola")?;
        let rola_tekst = if ot.prawda(&rola_get)? {
            ot.tekst(&rola_get)?
        } else {
            String::new()
        };
        let rola_out: String = rola_tekst.chars().take(80).collect();
        let pokoj_get = ot.get_opt(&w, "pokoj")?;
        let pokoj_out = if ot.pokoj_w_pokojach(&pokoj_get)? {
            let pokoj_get2 = ot.get_opt(&w, "pokoj")?;
            ot.tekst(&pokoj_get2)?
        } else {
            String::new()
        };
        let aliasy = ot.lista_obiekt(vec![uchwyt_obj.clone(), nazwa_profilu.clone()])?;
        let nazwa_obj = ot.tekst_obiekt(&nazwa_out)?;
        let nazwa_en_obj = ot.tekst_obiekt(&nazwa_en_out)?;
        let emoji_obj = ot.tekst_obiekt("🧪")?;
        let rodzaj_obj = ot.tekst_obiekt("test")?;
        let opis_obj = ot.tekst_obiekt(&opis_out)?;
        let opis_en_obj = ot.tekst_obiekt("E2E test agent")?;
        let rola_obj = ot.tekst_obiekt(&rola_out)?;
        let rola_en_obj = domyslny_tekst(ot)?;
        let pokoj_obj = ot.tekst_obiekt(&pokoj_out)?;
        let model_obj = domyslny_tekst(ot)?;
        let autonomia_obj = domyslny_tekst(ot)?;
        let temat_obj = ot.zadne();
        let wlasny_obj = ot.bool_obiekt(false);
        let test_obj = ot.bool_obiekt(true);
        let stan_obj = ot.tekst_obiekt("aktywny")?;
        let element = ot.slownik_obiekt(vec![
            ("name".to_string(), nazwa_profilu),
            ("handle".to_string(), uchwyt_obj),
            ("aliasy".to_string(), aliasy),
            ("nazwa".to_string(), nazwa_obj),
            ("nazwa_en".to_string(), nazwa_en_obj),
            ("emoji".to_string(), emoji_obj),
            ("rodzaj".to_string(), rodzaj_obj),
            ("opis".to_string(), opis_obj),
            ("opis_en".to_string(), opis_en_obj),
            ("rola".to_string(), rola_obj),
            ("rola_en".to_string(), rola_en_obj),
            ("pokoj".to_string(), pokoj_obj),
            ("model".to_string(), model_obj),
            ("autonomia".to_string(), autonomia_obj),
            ("temat_tg".to_string(), temat_obj),
            ("wlasny".to_string(), wlasny_obj),
            ("test".to_string(), test_obj),
            ("stan".to_string(), stan_obj),
        ])?;
        out.push(element);
    }
    Ok(out)
}

/// Rozmówcy z floty i nakładki: koordynator (`jarvo`), agenci właściciela (`wlasny`), agenci nakładki prywatnej
/// (`prywatny`) i agenci biznesowi (`marka`). Koordynator stoi na miejscu 1, pozostali od 10 w kolejności floty.
pub fn rozmowcy_floty<C: Otoczenie>(ot: &mut C, lista: &C::Obiekt) -> Result<Vec<C::Obiekt>, C::Blad> {
    let mut out = Vec::new();
    let jarvo = ot.tekst_obiekt("jarvo")?;
    let orch = ot.tekst_obiekt("orchestrator")?;
    let mut kandydaci = Vec::new();
    for x in ot.iteruj(lista)? {
        let test = ot.get_opt(&x, "test")?;
        if ot.prawda(&test)? {
            continue;
        }
        let name = ot.get_opt(&x, "name")?;
        let mut ok = ot.rowne(&name, &jarvo)?;
        if !ok {
            let rodzaj = ot.get_opt(&x, "rodzaj")?;
            ok = ot.rowne(&rodzaj, &orch)?;
        }
        if !ok {
            let wlasny = ot.get_opt(&x, "wlasny")?;
            ok = ot.prawda(&wlasny)?;
        }
        if !ok {
            let prywatny = ot.get_opt(&x, "prywatny")?;
            ok = ot.prawda(&prywatny)?;
        }
        if !ok {
            let marka = ot.get_opt(&x, "marka")?;
            ok = ot.prawda(&marka)?;
        }
        if ok {
            kandydaci.push(x);
        }
    }
    for (i, a) in kandydaci.iter().enumerate() {
        let name = ot.get_opt(a, "name")?;
        let mut jest_koord = ot.rowne(&name, &jarvo)?;
        if !jest_koord {
            let rodzaj = ot.get_opt(a, "rodzaj")?;
            jest_koord = ot.rowne(&rodzaj, &orch)?;
        }
        let name1 = ot.get_item(a, "name")?;
        let klucz = format!("f:{}", ot.tekst(&name1)?);
        let name2 = ot.get_item(a, "name")?;
        let nazwa = ot.get_item(a, "nazwa")?;
        let nazwa_en_get = ot.get_opt(a, "nazwa_en")?;
        let nazwa_en = if ot.prawda(&nazwa_en_get)? {
            nazwa_en_get
        } else {
            ot.get_item(a, "nazwa")?
        };
        let rola_get = ot.get_opt(a, "rola")?;
        let opis = if ot.prawda(&rola_get)? {
            rola_get
        } else {
            let opis_get = ot.get_opt(a, "opis")?;
            prawda_lub_domyslny(ot, &opis_get)?
        };
        let rola_en_get = ot.get_opt(a, "rola_en")?;
        let opis_en = if ot.prawda(&rola_en_get)? {
            rola_en_get
        } else {
            let opis_en_get = ot.get_opt(a, "opis_en")?;
            prawda_lub_domyslny(ot, &opis_en_get)?
        };
        let pokoj_get = ot.get_opt(a, "pokoj")?;
        let pokoj = prawda_lub_domyslny(ot, &pokoj_get)?;
        let kolejnosc = if jest_koord { 1 } else { 10 + i as i64 };
        let klucz_obj = ot.tekst_obiekt(&klucz)?;
        let zrodlo_obj = ot.tekst_obiekt("flota")?;
        let zaplecze_obj = ot.tekst_obiekt("hermes")?;
        let temat_obj = domyslny_tekst(ot)?;
        let kolejnosc_obj = ot.int_obiekt(kolejnosc);
        let potwierdzenia_obj = ot.bool_obiekt(false);
        let blad_obj = domyslny_tekst(ot)?;
        let element = ot.slownik_obiekt(vec![
            ("klucz".to_string(), klucz_obj),
            ("zrodlo".to_string(), zrodlo_obj),
            ("zaplecze".to_string(), zaplecze_obj),
            ("profil".to_string(), name2),
            ("nazwa".to_string(), nazwa),
            ("nazwa_en".to_string(), nazwa_en),
            ("opis".to_string(), opis),
            ("opis_en".to_string(), opis_en),
            ("temat".to_string(), temat_obj),
            ("pokoj".to_string(), pokoj),
            ("kolejnosc".to_string(), kolejnosc_obj),
            ("potwierdzenia".to_string(), potwierdzenia_obj),
            ("blad".to_string(), blad_obj),
        ])?;
        out.push(element);
    }
    Ok(out)
}

/// Rozmówcy z sesje.json (`panel.zaplecze = omp`, omp_sesje.rozmowcy): klucz `s:<wpis>`.
pub fn rozmowcy_sesji<C: Otoczenie>(ot: &mut C, wpisy: &C::Obiekt) -> Result<Vec<C::Obiekt>, C::Blad> {
    let mut out = Vec::new();
    for w in ot.iteruj(wpisy)? {
        let klucz_get = ot.get_opt(&w, "klucz")?;
        let klucz = if ot.prawda(&klucz_get)? {
            ot.tekst(&klucz_get)?
        } else {
            String::new()
        };
        if !ot.klucz_sesji_pasuje(&klucz)? {
            continue;
        }
        let nazwa_get = ot.get_opt(&w, "nazwa")?;
        let nazwa = if ot.prawda(&nazwa_get)? {
            ot.tekst(&nazwa_get)?
        } else {
            klucz.clone()
        };
        let nazwa_en_get = ot.get_opt(&w, "nazwa_en")?;
        let nazwa_en = if ot.prawda(&nazwa_en_get)? {
            ot.tekst(&nazwa_en_get)?
        } else {
            let nazwa2 = ot.get_opt(&w, "nazwa")?;
            if ot.prawda(&nazwa2)? {
                ot.tekst(&nazwa2)?
            } else {
                klucz.clone()
            }
        };
        let opis_get = ot.get_opt(&w, "opis")?;
        let opis = if ot.prawda(&opis_get)? {
            ot.tekst(&opis_get)?
        } else {
            String::new()
        };
        let opis_en_get = ot.get_opt(&w, "opis_en")?;
        let opis_en = if ot.prawda(&opis_en_get)? {
            ot.tekst(&opis_en_get)?
        } else {
            let opis2 = ot.get_opt(&w, "opis")?;
            if ot.prawda(&opis2)? {
                ot.tekst(&opis2)?
            } else {
                String::new()
            }
        };
        let czat_get = ot.get_opt(&w, "czat")?;
        let czat = if ot.prawda(&czat_get)? {
            ot.tekst(&czat_get)?
        } else {
            String::new()
        };
        let watek_get = ot.get_opt(&w, "watek")?;
        let watek = if ot.prawda(&watek_get)? {
            ot.tekst(&watek_get)?
        } else {
            String::new()
        };
        let kol_get = ot.get_opt(&w, "kolejnosc")?;
        let kolejnosc = if ot.czy_none(&kol_get) {
            99
        } else {
            ot.i64(&kol_get)?
        };
        let potw_get = ot.get_opt(&w, "potwierdzenia")?;
        let potw_b = ot.prawda(&potw_get)?;
        let blad_get = ot.get_opt(&w, "blad")?;
        let blad = if ot.prawda(&blad_get)? {
            ot.tekst(&blad_get)?
        } else {
            String::new()
        };
        let klucz_obj = ot.tekst_obiekt(&format!("s:{klucz}"))?;
        let zrodlo_obj = ot.tekst_obiekt("sesje")?;
        let zaplecze_obj = ot.tekst_obiekt("omp")?;
        let wpis_obj = ot.tekst_obiekt(&klucz)?;
        let nazwa_obj = ot.tekst_obiekt(&nazwa)?;
        let nazwa_en_obj = ot.tekst_obiekt(&nazwa_en)?;
        let opis_obj = ot.tekst_obiekt(&opis)?;
        let opis_en_obj = ot.tekst_obiekt(&opis_en)?;
        let czat_obj = ot.tekst_obiekt(&czat)?;
        let watek_obj = ot.tekst_obiekt(&watek)?;
        let pokoj_obj = domyslny_tekst(ot)?;
        let kolejnosc_obj = ot.int_obiekt(kolejnosc);
        let potwierdzenia_obj = ot.bool_obiekt(potw_b);
        let blad_obj = ot.tekst_obiekt(&blad)?;
        let element = ot.slownik_obiekt(vec![
            ("klucz".to_string(), klucz_obj),
            ("zrodlo".to_string(), zrodlo_obj),
            ("zaplecze".to_string(), zaplecze_obj),
            ("wpis".to_string(), wpis_obj),
            ("nazwa".to_string(), nazwa_obj),
            ("nazwa_en".to_string(), nazwa_en_obj),
            ("opis".to_string(), opis_obj),
            ("opis_en".to_string(), opis_en_obj),
            ("czat".to_string(), czat_obj),
            ("watek_tg".to_string(), watek_obj),
            ("pokoj".to_string(), pokoj_obj),
            ("kolejnosc".to_string(), kolejnosc_obj),
            ("potwierdzenia".to_string(), potwierdzenia_obj),
            ("blad".to_string(), blad_obj),
        ])?;
        out.push(element);
    }
    Ok(out)
}

/// Lista agentów z pamięcią po mtime obu plików. `e2e` domyślnie z env `JARVO_E2E`.
#[derive(Debug)]
pub struct Agenci<O> {
    pub fleet_json: PathBuf,
    pub agenci_json: PathBuf,
    pub e2e: O,
    pub klucz: Option<O>,
    pub lista: O,
}

impl<O: Clone> Agenci<O> {
    /// Nowy obiekt: ścieżki plików, funkcja `e2e`, pusty klucz i pusta lista.
    pub fn nowy(fleet_json: PathBuf, agenci_json: PathBuf, e2e: O, pusta_lista: O) -> Self {
        Agenci {
            fleet_json,
            agenci_json,
            e2e,
            klucz: None,
            lista: pusta_lista,
        }
    }

    fn mtime_z<C: Otoczenie<Obiekt = O>>(&self, ot: &mut C, p: &O) -> Result<i64, C::Blad> {
        match ot.stat_mtime_ns(p)? {
            Some(n) => Ok(n),
            None => Ok(-1),
        }
    }

    /// `_mtime(self, p)`: `p.stat().st_mtime_ns`, a przy `OSError` -1.
    pub fn mtime<C: Otoczenie<Obiekt = O>>(&self, ot: &mut C, p: &O) -> Result<i64, C::Blad> {
        self.mtime_z(ot, p)
    }

    /// Flota, a z `JARVO_E2E=1` także agenci testowi.
    pub fn lista<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let tryb_obj = ot.wywolaj(&self.e2e)?;
        let tryb = ot.prawda(&tryb_obj)?;
        let fleet_p = ot.sciezka_obiekt(&self.fleet_json)?;
        let fleet_mtime = self.mtime_z(ot, &fleet_p)?;
        let agenci_mtime = if tryb {
            let p = ot.sciezka_obiekt(&self.agenci_json)?;
            Some(self.mtime_z(ot, &p)?)
        } else {
            None
        };
        let mf_obj = ot.int_obiekt(fleet_mtime);
        let ma_obj = match agenci_mtime {
            Some(n) => ot.int_obiekt(n),
            None => ot.zadne(),
        };
        let klucz = ot.krotka_obiekt(vec![mf_obj, ma_obj, tryb_obj])?;
        let ten_sam = match &self.klucz {
            Some(stary) => ot.rowne(stary, &klucz)?,
            None => false,
        };
        if !ten_sam {
            let dane_floty = ot.uruchom_czytaj(&self.fleet_json)?;
            let flota = ot.uruchom_z_floty(&dane_floty)?;
            let mut zajete = ot.nowy_zbior()?;
            for a in &flota {
                let name = ot.get_item(a, "name")?;
                let handle = ot.get_item(a, "handle")?;
                let aliasy = ot.get_item(a, "aliasy")?;
                let mut wartosci = vec![name, handle];
                wartosci.extend(ot.iteruj(&aliasy)?);
                for x in wartosci {
                    if ot.prawda(&x)? {
                        ot.dodaj(&mut zajete, &x)?;
                    }
                }
            }
            let testowi_lista = if tryb {
                let dane_agenci = ot.uruchom_czytaj(&self.agenci_json)?;
                ot.uruchom_testowi(&dane_agenci, &mut zajete)?
            } else {
                Vec::new()
            };
            let mut nowa_lista = flota;
            nowa_lista.extend(testowi_lista);
            self.lista = ot.lista_obiekt(nowa_lista)?;
            self.klucz = Some(klucz);
        }
        let elementy = ot.iteruj(&self.lista)?;
        let mut kopie = Vec::with_capacity(elementy.len());
        for a in elementy {
            kopie.push(ot.kopia_slownika(&a)?);
        }
        ot.lista_obiekt(kopie)
    }

    /// Nazwy profili w kolejności listy.
    pub fn nazwy<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let lista = self.lista(ot)?;
        let mut wynik = Vec::new();
        for a in ot.iteruj(&lista)? {
            wynik.push(ot.get_item(&a, "name")?);
        }
        ot.lista_obiekt(wynik)
    }

    /// Agent o nazwie albo None.
    pub fn agent<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, nazwa: &O) -> Result<O, C::Blad> {
        let lista = self.lista(ot)?;
        for a in ot.iteruj(&lista)? {
            let n = ot.get_item(&a, "name")?;
            if ot.rowne(&n, nazwa)? {
                return Ok(a);
            }
        }
        Ok(ot.zadne())
    }

    /// Nazwa profilu sprawdzona przed zbudowaniem ścieżki (`^[a-z0-9-]+$` i na liście), inaczej ValueError.
    pub fn profil<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, nazwa: &O) -> Result<O, C::Blad> {
        let tekst = if ot.prawda(nazwa)? {
            ot.tekst(nazwa)?
        } else {
            String::new()
        };
        let ok = ot.profil_pasuje(&tekst)?;
        let znaleziony = if ok { self.agent(ot, nazwa)? } else { ot.zadne() };
        let czy_znaleziony = ok && !ot.czy_none(&znaleziony)?;
        if !czy_znaleziony {
            let repr = ot.repr(nazwa)?;
            let komunikat = format!("nieznany agent {repr}");
            return Err(ot.blad_wartosci(&komunikat));
        }
        Ok(nazwa.clone())
    }

    /// Koordynator floty do rozpoznawania starych kart z historią recenzji.
    pub fn recenzent<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<String, C::Blad> {
        let d = ot.uruchom_czytaj(&self.fleet_json)?;
        let d = if ot.czy_slownik(&d)? {
            d
        } else {
            ot.nowy_slownik()?
        };
        let reviewer = ot.get_opt(&d, "reviewer")?;
        let r = if ot.prawda(&reviewer)? {
            reviewer
        } else {
            let orchestrator = ot.get_opt(&d, "orchestrator")?;
            if ot.prawda(&orchestrator)? {
                orchestrator
            } else {
                ot.tekst_obiekt("jarvo")?
            }
        };
        if ot.czy_tekst(&r)? {
            let tekst = ot.tekst(&r)?;
            if ot.profil_pasuje(&tekst)? {
                return Ok(tekst);
            }
        }
        Ok("jarvo".to_string())
    }

    /// `{name: nazwa}` z listy agentów.
    pub fn nazwy_wyswietlane<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let lista = self.lista(ot)?;
        let mut mapa = ot.nowy_slownik()?;
        for a in ot.iteruj(&lista)? {
            let name = ot.get_item(&a, "name")?;
            let nazwa = ot.get_item(&a, "nazwa")?;
            ot.ustaw_item_klucz(&mut mapa, &name, nazwa)?;
        }
        Ok(mapa)
    }

    /// Koordynator wątku: `jarvo` zawsze, agent testowy tylko w trybie E2E (wątki `[E2E]`).
    pub fn moze_koordynowac<C: Otoczenie<Obiekt = O>>(
        &mut self,
        ot: &mut C,
        nazwa: &O,
    ) -> Result<bool, C::Blad> {
        let jarvo = ot.tekst_obiekt("jarvo")?;
        if ot.rowne(nazwa, &jarvo)? {
            return Ok(true);
        }
        let a = self.agent(ot, nazwa)?;
        if !ot.prawda(&a)? {
            return Ok(false);
        }
        let test = ot.get_item(&a, "test")?;
        if !ot.prawda(&test)? {
            return Ok(false);
        }
        let wynik = ot.wywolaj(&self.e2e)?;
        ot.prawda(&wynik)
    }

    /// Rozmówcy panelu: koordynator, agenci prywatni i biznesowi oraz wpisy sesji omp, posortowani po `kolejnosc`.
    pub fn rozmowcy<C: Otoczenie<Obiekt = O>>(
        &mut self,
        ot: &mut C,
        wpisy_sesji: Option<&O>,
    ) -> Result<O, C::Blad> {
        let lista = self.lista(ot)?;
        let flota = ot.uruchom_rozmowcy_floty(&lista)?;
        let wpisy = match wpisy_sesji {
            Some(w) if ot.prawda(w)? => w.clone(),
            _ => ot.lista_obiekt(Vec::new())?,
        };
        let sesje = ot.uruchom_rozmowcy_sesji(&wpisy)?;
        let mut wszyscy = flota;
        wszyscy.extend(sesje);
        let mut pary = Vec::with_capacity(wszyscy.len());
        for r in wszyscy {
            let kol = ot.get_item(&r, "kolejnosc")?;
            let klucz = ot.get_item(&r, "klucz")?;
            pary.push((r, kol, klucz));
        }
        let mut i = 1;
        while i < pary.len() {
            let mut j = i;
            while j > 0 {
                let mniejsze = mniejsze_klucze(
                    ot,
                    &pary[j].1,
                    &pary[j].2,
                    &pary[j - 1].1,
                    &pary[j - 1].2,
                )?;
                if !mniejsze {
                    break;
                }
                pary.swap(j, j - 1);
                j -= 1;
            }
            i += 1;
        }
        let wynik: Vec<O> = pary.into_iter().map(|(r, _, _)| r).collect();
        ot.lista_obiekt(wynik)
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde_json::{Map, Value, json};

    use super::*;
    use crate::testowe::Katalog;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct BladTest {
        nazwa: String,
        tekst: String,
    }

    impl BladTest {
        fn nowy(nazwa: &str, tekst: impl Into<String>) -> Self {
            BladTest {
                nazwa: nazwa.to_string(),
                tekst: tekst.into(),
            }
        }
    }

    struct Atrapa {
        mtimes: HashMap<String, Option<i64>>,
    }

    impl Atrapa {
        fn nowy() -> Self {
            Atrapa {
                mtimes: HashMap::new(),
            }
        }
    }

    fn prawda_wartosci(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        }
    }

    fn liczba_wartosci(v: &Value) -> Option<f64> {
        match v {
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }

    fn rowne_wartosci(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Null, Value::Null) => true,
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| rowne_wartosci(u, v))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .all(|(k, v)| y.get(k).is_some_and(|v2| rowne_wartosci(v, v2)))
            }
            _ => match (liczba_wartosci(a), liczba_wartosci(b)) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            },
        }
    }

    fn tekst_wartosci(v: &Value) -> String {
        crate::manifest::tekst_pythona(v)
    }

    fn typ_wartosci(v: &Value) -> &'static str {
        crate::manifest::typ_pythona(v)
    }

    impl Otoczenie for Atrapa {
        type Obiekt = Value;
        type Blad = BladTest;

        fn zadne(&mut self) -> Self::Obiekt {
            Value::Null
        }

        fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(prawda_wartosci(o))
        }

        fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
            Ok(tekst_wartosci(o))
        }

        fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
            match o {
                Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        Ok(i)
                    } else if let Some(u) = n.as_u64() {
                        i64::try_from(u).map_err(|_| BladTest::nowy("OverflowError", "int too big"))
                    } else if let Some(f) = n.as_f64() {
                        Ok(f.trunc() as i64)
                    } else {
                        Err(BladTest::nowy("ValueError", "invalid literal"))
                    }
                }
                Value::String(s) => s
                    .trim()
                    .replace('_', "")
                    .parse::<i64>()
                    .map_err(|_| BladTest::nowy("ValueError", "invalid literal for int()")),
                inne => Err(BladTest::nowy(
                    "TypeError",
                    format!("int() argument must be a number, not '{}'", typ_wartosci(inne)),
                )),
            }
        }

        fn czy_none(&mut self, o: &Self::Obiekt) -> bool {
            o.is_null()
        }

        fn czy_tekst(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(o.is_string())
        }

        fn czy_prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(matches!(o, Value::Bool(true)))
        }

        fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt {
            Value::Bool(b)
        }

        fn int_obiekt(&mut self, i: i64) -> Self::Obiekt {
            Value::Number(i.into())
        }

        fn tekst_obiekt(&mut self, s: &str) -> Self::Obiekt {
            Value::String(s.to_string())
        }

        fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            Ok(Value::Array(elementy))
        }

        fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            Ok(Value::Array(elementy))
        }

        fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad> {
            let mut mapa = Map::new();
            for (k, v) in pary {
                mapa.insert(k, v);
            }
            Ok(Value::Object(mapa))
        }

        fn nowy_slownik(&mut self) -> Result<Self::Obiekt, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }

        fn nowy_zbior(&mut self) -> Result<Self::Obiekt, Self::Blad> {
            Ok(Value::Array(Vec::new()))
        }

        fn ustaw_item_klucz(
            &mut self,
            o: &mut Self::Obiekt,
            klucz: &Self::Obiekt,
            wartosc: Self::Obiekt,
        ) -> Result<(), Self::Blad> {
            match (o, klucz) {
                (Value::Object(mapa), Value::String(k)) => {
                    mapa.insert(k.clone(), wartosc);
                    Ok(())
                }
                (Value::Object(_), _) => Err(BladTest::nowy("TypeError", "unhashable type")),
                (inne, _) => Err(BladTest::nowy(
                    "TypeError",
                    format!("'{}' object does not support item assignment", typ_wartosci(inne)),
                )),
            }
        }

        fn z_json(&mut self, v: &Value) -> Result<Self::Obiekt, Self::Blad> {
            Ok(v.clone())
        }

        fn sciezka_obiekt(&mut self, p: &Path) -> Result<Self::Obiekt, Self::Blad> {
            Ok(Value::String(p.to_string_lossy().into_owned()))
        }

        fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(o.is_object())
        }

        fn get(
            &mut self,
            o: &Self::Obiekt,
            klucz: &str,
            domyslny: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(mapa) => Ok(mapa.get(klucz).cloned().unwrap_or_else(|| domyslny.clone())),
                inne => Err(BladTest::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_wartosci(inne)),
                )),
            }
        }

        fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
            self.get(o, klucz, &Value::Null)
        }

        fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(mapa) => mapa
                    .get(klucz)
                    .cloned()
                    .ok_or_else(|| BladTest::nowy("KeyError", format!("'{klucz}'"))),
                inne => Err(BladTest::nowy(
                    "TypeError",
                    format!("'{}' object is not subscriptable", typ_wartosci(inne)),
                )),
            }
        }

        fn items(&mut self, o: &Self::Obiekt) -> Result<Vec<(Self::Obiekt, Self::Obiekt)>, Self::Blad> {
            match o {
                Value::Object(mapa) => Ok(mapa
                    .iter()
                    .map(|(k, v)| (Value::String(k.clone()), v.clone()))
                    .collect()),
                inne => Err(BladTest::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'items'", typ_wartosci(inne)),
                )),
            }
        }

        fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
            match o {
                Value::Array(a) => Ok(a.clone()),
                Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
                Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
                inne => Err(BladTest::nowy(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_wartosci(inne)),
                )),
            }
        }

        fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match o {
                Value::Array(a) => Ok(a.iter().any(|x| rowne_wartosci(x, element))),
                Value::Object(mapa) => match element {
                    Value::String(k) => Ok(mapa.contains_key(k)),
                    _ => Ok(false),
                },
                Value::String(s) => match element {
                    Value::String(e) => Ok(s.contains(e.as_str())),
                    _ => Err(BladTest::nowy("TypeError", "substring must be str")),
                },
                inne => Err(BladTest::nowy(
                    "TypeError",
                    format!("argument of type '{}' is not iterable", typ_wartosci(inne)),
                )),
            }
        }

        fn dodaj(&mut self, o: &mut Self::Obiekt, element: &Self::Obiekt) -> Result<(), Self::Blad> {
            match o {
                Value::Array(a) => {
                    if !a.iter().any(|x| rowne_wartosci(x, element)) {
                        a.push(element.clone());
                    }
                    Ok(())
                }
                inne => Err(BladTest::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'add'", typ_wartosci(inne)),
                )),
            }
        }

        fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(rowne_wartosci(a, b))
        }

        fn mniejsze(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match (a, b) {
                (Value::String(x), Value::String(y)) => Ok(x < y),
                _ => match (liczba_wartosci(a), liczba_wartosci(b)) {
                    (Some(x), Some(y)) => Ok(x < y),
                    _ => Err(BladTest::nowy(
                        "TypeError",
                        format!(
                            "'<' not supported between instances of '{}' and '{}'",
                            typ_wartosci(a),
                            typ_wartosci(b)
                        ),
                    )),
                },
            }
        }

        fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(mapa) => Ok(Value::Object(mapa.clone())),
                inne => Err(BladTest::nowy(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_wartosci(inne)),
                )),
            }
        }

        fn repr(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
            Ok(match o {
                Value::String(s) => system::repr_napisu(s),
                inne => tekst_wartosci(inne),
            })
        }

        fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
            BladTest::nowy("ValueError", tekst)
        }

        fn wywolaj(&mut self, f: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match f {
                Value::Bool(b) => Ok(Value::Bool(*b)),
                Value::String(s) if s == "blad" => Err(BladTest::nowy("RuntimeError", "blad")),
                _ => Err(BladTest::nowy("TypeError", "'object' object is not callable")),
            }
        }

        fn stat_mtime_ns(&mut self, p: &Self::Obiekt) -> Result<Option<i64>, Self::Blad> {
            match p {
                Value::String(s) => Ok(self.mtimes.get(s).cloned().flatten()),
                inne => Err(BladTest::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'stat'", typ_wartosci(inne)),
                )),
            }
        }

        fn pokoj_w_pokojach(&mut self, wartosc: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match wartosc {
                Value::String(s) => Ok(POKOJE.contains(&s.as_str())),
                Value::Null | Value::Bool(_) | Value::Number(_) => Ok(false),
                Value::Array(_) => Err(BladTest::nowy("TypeError", "unhashable type: 'list'")),
                Value::Object(_) => Err(BladTest::nowy("TypeError", "unhashable type: 'dict'")),
            }
        }
    }

    fn zapisz_fleet() -> Value {
        json!({
            "agents": [
                {
                    "name": "jarvo", "handle": "jarvo", "aliasy": ["jarvo", "jarvo-jarvo"],
                    "short": "Jarvo", "title": "Jarvo", "emoji": "🤖", "kind": "orchestrator",
                    "description": "koordynator", "rola": "koordynator floty", "room": "office",
                    "model": "model-jarvo", "autonomy_max": 3, "marka": "", "wlasny": false,
                    "prywatny": false,
                    "en": {"title": "Jarvo", "description": "coordinator", "rola": "fleet coordinator"}
                },
                {
                    "name": "jarvo-web", "handle": "web", "aliasy": ["web", "jarvo-web"],
                    "short": "Web", "title": "Web", "emoji": "🌐", "kind": "specialist",
                    "description": "strony www", "rola": "strony internetowe", "room": "devlab",
                    "model": "model-web", "autonomy_max": 2, "marka": "", "wlasny": false,
                    "prywatny": false,
                    "en": {"title": "Web", "description": "websites", "rola": "websites"}
                }
            ]
        })
    }

    fn zapisz_agenci_testowi() -> Value {
        let rola = "strony ".repeat(30);
        json!({
            "test-e2e-a": {"handle": "teste2ea", "nazwa": "Test A", "test": true,
                           "rola": rola, "pokoj": "devlab"},
            "test-e2e-j": {"handle": "teste2ej", "nazwa": "Test Jarvo", "test": true, "pokoj": "../x"},
            "test-e2e-x": {"handle": "web", "nazwa": "Kolizja", "test": true},
            "wlasny-ksiegowa": {"handle": "ksiegowa", "nazwa": "Księgowa", "stan": "aktywny"},
            "jarvo-zly": {"handle": "zly", "test": true}
        })
    }

    fn pliki_testowe(t: &Katalog) -> (PathBuf, PathBuf, Atrapa) {
        let fleet = t.sciezka().join("fleet.json");
        let agenci = t.sciezka().join("agenci.json");
        fs::write(&fleet, zapisz_fleet().to_string()).unwrap();
        fs::write(&agenci, zapisz_agenci_testowi().to_string()).unwrap();
        let mut ot = Atrapa::nowy();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(10));
        ot.mtimes
            .insert(agenci.to_string_lossy().into_owned(), Some(20));
        (fleet, agenci, ot)
    }

    fn nazwy_agentow(lista: &Value) -> Vec<String> {
        lista
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn e2e_z_wartosci_jak_env() {
        assert!(e2e_z_wartosci(Some("1")));
        assert!(!e2e_z_wartosci(Some("0")));
        assert!(!e2e_z_wartosci(Some("")));
        assert!(!e2e_z_wartosci(Some("true")));
        assert!(!e2e_z_wartosci(None));
    }

    #[test]
    fn sciezki_z_pliku_i_home() {
        let home = PathBuf::from("dane");
        let plik = Path::new("hq").join("plugin").join("agenci.py");
        let s = sciezki(&plik, &home, None).unwrap();
        assert_eq!(s.home, system::pathlib(home.as_os_str()));
        assert_eq!(s.jarvo_dir, system::pathlib(home.join("jarvo").as_os_str()));
        assert_eq!(
            s.agenci_json,
            system::pathlib(home.join("jarvo").join("state").join("agenci.json").as_os_str())
        );
        assert_eq!(
            s.fleet_json,
            system::pathlib(Path::new("hq").join("plugin").join("fleet.json").as_os_str())
        );
        let s2 = sciezki(&plik, &home, Some("inny")).unwrap();
        assert_eq!(s2.jarvo_dir, system::pathlib(OsStr::new("inny")));
        assert_eq!(
            s2.agenci_json,
            system::pathlib(Path::new("inny").join("state").join("agenci.json").as_os_str())
        );
        assert!(sciezki(Path::new("."), &home, None).is_err());
    }

    #[test]
    fn wzory_pasuja_jak_regex() {
        assert!(profil_pasuje("jarvo-web"));
        assert!(profil_pasuje("123"));
        assert!(!profil_pasuje(""));
        assert!(!profil_pasuje("Test"));
        assert!(!profil_pasuje("jarvo_web"));
        assert!(uchwyt_pasuje("web"));
        assert!(uchwyt_pasuje("a1"));
        assert!(!uchwyt_pasuje("a"));
        assert!(!uchwyt_pasuje("Web"));
        assert!(!uchwyt_pasuje("web-1"));
        assert!(!uchwyt_pasuje("abcdefghijklmnopq"));
        assert!(test_pasuje("test-e2e-a"));
        assert!(test_pasuje("test-e2e-0123456789ab"));
        assert!(!test_pasuje("test-e2e-"));
        assert!(!test_pasuje("test-e2e-0123456789abc"));
        assert!(!test_pasuje("jarvo-zly"));
        assert!(klucz_sesji_pasuje("op"));
        assert!(klucz_sesji_pasuje("a"));
        assert!(!klucz_sesji_pasuje(""));
        assert!(!klucz_sesji_pasuje("../x"));
        assert!(!klucz_sesji_pasuje("zly klucz"));
    }

    #[test]
    fn czytaj_json_zwraca_none_po_bledzie() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"\xef\xbb\xbf{\"a\": 1}").unwrap();
        assert_eq!(czytaj_json(&p), None);
        fs::write(&p, b"{\r\n  \"a\": 1\r\n}").unwrap();
        assert_eq!(czytaj_json(&p), Some(json!({"a": 1})));
        fs::write(&p, "[1, 2]").unwrap();
        assert_eq!(czytaj_json(&p), Some(json!([1, 2])));
        fs::write(&p, b"{\"a\": \"\xff\"}").unwrap();
        assert_eq!(czytaj_json(&p), None);
        fs::write(&p, "{zly").unwrap();
        assert_eq!(czytaj_json(&p), None);
        assert_eq!(czytaj_json(&t.sciezka().join("nie-ma.json")), None);
    }

    #[test]
    fn z_floty_jak_fleet_json() {
        let mut ot = Atrapa::nowy();
        let dane = zapisz_fleet();
        let lista = z_floty(&mut ot, &dane).unwrap();
        assert_eq!(lista.len(), 2);
        let web = &lista[1];
        assert_eq!(web["name"], json!("jarvo-web"));
        assert_eq!(web["handle"], json!("web"));
        assert_eq!(web["aliasy"], json!(["web", "jarvo-web"]));
        assert_eq!(web["nazwa"], json!("Web"));
        assert_eq!(web["nazwa_en"], json!("Web"));
        assert_eq!(web["rodzaj"], json!("specialist"));
        assert_eq!(web["opis"], json!("strony www"));
        assert_eq!(web["opis_en"], json!("websites"));
        assert_eq!(web["rola"], json!("strony internetowe"));
        assert_eq!(web["rola_en"], json!("websites"));
        assert_eq!(web["pokoj"], json!("devlab"));
        assert_eq!(web["model"], json!("model-web"));
        assert_eq!(web["autonomia"], json!(2));
        assert_eq!(web["marka"], json!(""));
        assert_eq!(web["wlasny"], json!(false));
        assert_eq!(web["prywatny"], json!(false));
        assert_eq!(web["temat_tg"], Value::Null);
        assert_eq!(web["test"], json!(false));
        assert_eq!(web["stan"], json!("aktywny"));

        let z_defaultami = json!({
            "agents": [
                {"name": "jarvo-bez", "title": "Bez", "en": {}, "wlasny": 1},
                {"name": ""},
                "nie-dict",
                {"handle": "bez-nazwy"}
            ]
        });
        let lista = z_floty(&mut ot, &z_defaultami).unwrap();
        assert_eq!(lista.len(), 1);
        let a = &lista[0];
        assert_eq!(a["name"], json!("jarvo-bez"));
        assert_eq!(a["handle"], json!(""));
        assert_eq!(a["aliasy"], json!([]));
        assert_eq!(a["nazwa"], json!("Bez"));
        assert_eq!(a["nazwa_en"], json!(""));
        assert_eq!(a["emoji"], json!(""));
        assert_eq!(a["wlasny"], json!(true));
        assert_eq!(a["prywatny"], json!(false));

        assert_eq!(z_floty(&mut ot, &json!(null)).unwrap().len(), 0);
        assert_eq!(z_floty(&mut ot, &json!([])).unwrap().len(), 0);
        assert_eq!(z_floty(&mut ot, &json!({"agents": []})).unwrap().len(), 0);
        let zly = json!({"agents": [{"name": "x", "en": 5}]});
        let blad = z_floty(&mut ot, &zly).unwrap_err();
        assert_eq!(blad.nazwa, "AttributeError");
    }

    #[test]
    fn testowi_jak_pytest() {
        let mut ot = Atrapa::nowy();
        let dane = zapisz_agenci_testowi();
        let mut zajete = json!(["web"]);
        let lista = testowi(&mut ot, &dane, &mut zajete).unwrap();
        assert_eq!(nazwy_agentow(&Value::Array(lista.clone())), ["test-e2e-a", "test-e2e-j"]);
        let ta = &lista[0];
        let tj = &lista[1];
        assert_eq!(ta["handle"], json!("teste2ea"));
        assert_eq!(ta["aliasy"], json!(["teste2ea", "test-e2e-a"]));
        assert_eq!(ta["nazwa"], json!("Test A"));
        assert_eq!(ta["nazwa_en"], json!("Test A"));
        assert_eq!(ta["emoji"], json!("🧪"));
        assert_eq!(ta["rodzaj"], json!("test"));
        assert_eq!(ta["opis"], json!("Agent testowy E2E"));
        assert_eq!(ta["opis_en"], json!("E2E test agent"));
        assert_eq!(ta["rola"].as_str().unwrap().chars().count(), 80);
        assert_eq!(ta["rola_en"], json!(""));
        assert_eq!(ta["pokoj"], json!("devlab"));
        assert_eq!(ta["model"], json!(""));
        assert_eq!(ta["autonomia"], json!(""));
        assert_eq!(ta["temat_tg"], Value::Null);
        assert_eq!(ta["wlasny"], json!(false));
        assert_eq!(ta["test"], json!(true));
        assert_eq!(ta["stan"], json!("aktywny"));
        assert_eq!(tj["pokoj"], json!(""));
        assert_eq!(tj["rola"], json!(""));
        assert!(zajete.as_array().unwrap().contains(&json!("teste2ea")));
        assert!(zajete.as_array().unwrap().contains(&json!("test-e2e-a")));
        assert!(zajete.as_array().unwrap().contains(&json!("teste2ej")));
        assert!(zajete.as_array().unwrap().contains(&json!("test-e2e-j")));
        assert!(!zajete.as_array().unwrap().contains(&json!("test-e2e-x")));

        let drugi = json!({
            "test-e2e-a": {"handle": "teste2ea", "test": true},
            "test-e2e-b": {"handle": "teste2eb", "test": 1},
            "test-e2e-c": {"handle": "Test", "test": true},
            "test-e2e-d": {"handle": "t", "test": true},
            "test-e2e-e": {"handle": "teste2ee", "test": true, "nazwa": "E"},
            "test-e2e-Zly": {"handle": "teste2ez", "test": true}
        });
        let lista2 = testowi(&mut ot, &drugi, &mut zajete).unwrap();
        assert_eq!(nazwy_agentow(&Value::Array(lista2.clone())), ["test-e2e-e"]);
        assert_eq!(lista2[0]["nazwa"], json!("E"));
        assert_eq!(lista2[0]["nazwa_en"], json!("E"));
        assert_eq!(testowi(&mut ot, &json!(null), &mut zajete).unwrap().len(), 0);
        assert_eq!(testowi(&mut ot, &json!([]), &mut zajete).unwrap().len(), 0);
    }

    #[test]
    fn rozmowcy_floty_jak_pytest() {
        let mut ot = Atrapa::nowy();
        let lista = json!([
            {"name": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator", "rola": "koordynator",
             "pokoj": "office", "en": {"nazwa_en": "Jarvo EN"}},
            {"name": "jarvo-web", "nazwa": "Web", "rodzaj": "specialist"},
            {"name": "jarvo-hacker", "nazwa": "Hacker", "prywatny": true, "opis": "haker"},
            {"name": "jarvo-sklep", "nazwa": "Sklep", "marka": "sklep", "opis": "sklepik",
             "nazwa_en": "Shop", "rola": "sprzedaz"},
            {"name": "jarvo-wlasny", "nazwa": "Własny", "wlasny": true},
            {"name": "test-e2e-a", "nazwa": "Test", "test": true}
        ]);
        let wynik = rozmowcy_floty(&mut ot, &lista).unwrap();
        assert_eq!(
            wynik.iter().map(|r| r["profil"].as_str().unwrap()).collect::<Vec<_>>(),
            ["jarvo", "jarvo-hacker", "jarvo-sklep", "jarvo-wlasny"]
        );
        let jarvo = &wynik[0];
        assert_eq!(jarvo["klucz"], json!("f:jarvo"));
        assert_eq!(jarvo["zrodlo"], json!("flota"));
        assert_eq!(jarvo["zaplecze"], json!("hermes"));
        assert_eq!(jarvo["nazwa"], json!("Jarvo"));
        assert_eq!(jarvo["nazwa_en"], json!("Jarvo"));
        assert_eq!(jarvo["opis"], json!("koordynator"));
        assert_eq!(jarvo["opis_en"], json!(""));
        assert_eq!(jarvo["temat"], json!(""));
        assert_eq!(jarvo["pokoj"], json!("office"));
        assert_eq!(jarvo["kolejnosc"], json!(1));
        assert_eq!(jarvo["potwierdzenia"], json!(false));
        assert_eq!(jarvo["blad"], json!(""));
        let hacker = &wynik[1];
        assert_eq!(hacker["klucz"], json!("f:jarvo-hacker"));
        assert_eq!(hacker["kolejnosc"], json!(11));
        assert_eq!(hacker["opis"], json!("haker"));
        assert_eq!(hacker["opis_en"], json!(""));
        let sklep = &wynik[2];
        assert_eq!(sklep["nazwa_en"], json!("Shop"));
        assert_eq!(sklep["opis"], json!("sprzedaz"));
        assert_eq!(sklep["kolejnosc"], json!(12));
        let wlasny = &wynik[3];
        assert_eq!(wlasny["opis"], json!(""));
        assert_eq!(wlasny["kolejnosc"], json!(13));
        assert_eq!(rozmowcy_floty(&mut ot, &json!([])).unwrap().len(), 0);
    }

    #[test]
    fn rozmowcy_sesji_jak_omp() {
        let mut ot = Atrapa::nowy();
        let dlugi = "x".repeat(65);
        let wpisy = json!([
            {"klucz": "op", "nazwa": "Operator", "opis": "opis op", "czat": "czat op",
             "watek": "5", "kolejnosc": 0, "potwierdzenia": true, "blad": ""},
            {"klucz": "gpu", "nazwa_en": "Kernel EN", "watek": "11", "kolejnosc": "2"},
            {"klucz": "samo", "opis_en": "opis en", "opis": "opis pl"},
            {"klucz": "../x"},
            {"klucz": ""},
            {"klucz": "zly klucz"},
            {"klucz": "a"},
            {"klucz": dlugi}
        ]);
        let wynik = rozmowcy_sesji(&mut ot, &wpisy).unwrap();
        assert_eq!(
            wynik.iter().map(|r| r["wpis"].as_str().unwrap()).collect::<Vec<_>>(),
            ["op", "gpu", "samo", "a"]
        );
        let op = &wynik[0];
        assert_eq!(op["klucz"], json!("s:op"));
        assert_eq!(op["zrodlo"], json!("sesje"));
        assert_eq!(op["zaplecze"], json!("omp"));
        assert_eq!(op["nazwa"], json!("Operator"));
        assert_eq!(op["nazwa_en"], json!("Operator"));
        assert_eq!(op["opis"], json!("opis op"));
        assert_eq!(op["opis_en"], json!("opis op"));
        assert_eq!(op["czat"], json!("czat op"));
        assert_eq!(op["watek_tg"], json!("5"));
        assert_eq!(op["pokoj"], json!(""));
        assert_eq!(op["kolejnosc"], json!(0));
        assert_eq!(op["potwierdzenia"], json!(true));
        assert_eq!(op["blad"], json!(""));
        let gpu = &wynik[1];
        assert_eq!(gpu["nazwa"], json!("gpu"));
        assert_eq!(gpu["nazwa_en"], json!("Kernel EN"));
        assert_eq!(gpu["opis"], json!(""));
        assert_eq!(gpu["opis_en"], json!(""));
        assert_eq!(gpu["kolejnosc"], json!(2));
        assert_eq!(gpu["potwierdzenia"], json!(false));
        let samo = &wynik[2];
        assert_eq!(samo["kolejnosc"], json!(99));
        assert_eq!(samo["opis_en"], json!("opis en"));
        assert_eq!(samo["nazwa_en"], json!("samo"));
    }

    #[test]
    fn agenci_bez_e2e_tylko_flota_i_profil() {
        let t = Katalog::nowy();
        let (fleet, agenci, mut ot) = pliki_testowe(&t);
        let mut a = Agenci::nowy(fleet, agenci, Value::Bool(false), Value::Array(vec![]));
        let lista = a.lista(&mut ot).unwrap();
        assert_eq!(nazwy_agentow(&lista), ["jarvo", "jarvo-web"]);
        let web = a.agent(&mut ot, &json!("jarvo-web")).unwrap();
        assert_eq!(web["handle"], json!("web"));
        assert_eq!(web["aliasy"], json!(["web", "jarvo-web"]));
        assert_eq!(web["nazwa"], json!("Web"));
        assert_eq!(web["stan"], json!("aktywny"));
        assert_eq!(web["wlasny"], json!(false));
        assert_eq!(web["test"], json!(false));
        assert_eq!(web["rola"], json!("strony internetowe"));
        assert_eq!(web["rola_en"], json!("websites"));
        assert_eq!(web["pokoj"], json!("devlab"));
        assert_eq!(a.agent(&mut ot, &json!("nie-ma")).unwrap(), Value::Null);
        assert_eq!(a.nazwy(&mut ot).unwrap(), json!(["jarvo", "jarvo-web"]));
        assert_eq!(
            a.nazwy_wyswietlane(&mut ot).unwrap(),
            json!({"jarvo": "Jarvo", "jarvo-web": "Web"})
        );
        let blad = a.profil(&mut ot, &json!("test-e2e-a")).unwrap_err();
        assert_eq!(blad.nazwa, "ValueError");
        assert_eq!(blad.tekst, "nieznany agent 'test-e2e-a'");
        assert_eq!(a.profil(&mut ot, &json!("jarvo-web")).unwrap(), json!("jarvo-web"));
        assert!(!a.moze_koordynowac(&mut ot, &json!("test-e2e-j")).unwrap());
        assert!(a.moze_koordynowac(&mut ot, &json!("jarvo")).unwrap());
        assert!(!a.moze_koordynowac(&mut ot, &json!("jarvo-web")).unwrap());
    }

    #[test]
    fn agenci_z_e2e_agenci_testowi() {
        let t = Katalog::nowy();
        let (fleet, agenci, mut ot) = pliki_testowe(&t);
        let mut a = Agenci::nowy(fleet, agenci, Value::Bool(true), Value::Array(vec![]));
        let lista = a.lista(&mut ot).unwrap();
        let testowi: Vec<&Value> = lista
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["test"] == json!(true))
            .collect();
        assert_eq!(
            testowi.iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(),
            ["test-e2e-a", "test-e2e-j"]
        );
        assert_eq!(a.profil(&mut ot, &json!("test-e2e-a")).unwrap(), json!("test-e2e-a"));
        assert!(a.moze_koordynowac(&mut ot, &json!("test-e2e-j")).unwrap());
        assert_eq!(
            a.nazwy_wyswietlane(&mut ot).unwrap()["test-e2e-a"],
            json!("Test A")
        );
        let ta = testowi[0];
        let tj = testowi[1];
        assert_eq!(ta["rola"].as_str().unwrap().chars().count(), 80);
        assert_eq!(ta["pokoj"], json!("devlab"));
        assert_eq!(tj["pokoj"], json!(""));
        assert_eq!(tj["rola"], json!(""));
        for zly in ["../x", "Test", "wlasny-ksiegowa", "jarvo-zly"] {
            let blad = a.profil(&mut ot, &json!(zly)).unwrap_err();
            assert_eq!(blad.nazwa, "ValueError");
            assert_eq!(blad.tekst, format!("nieznany agent '{zly}'"));
        }
    }

    #[test]
    fn agenci_pamiec_po_mtime_i_brak_plikow() {
        let t = Katalog::nowy();
        let (fleet, agenci, mut ot) = pliki_testowe(&t);
        let mut a = Agenci::nowy(fleet, agenci.clone(), Value::Bool(true), Value::Array(vec![]));
        assert_eq!(
            a.lista(&mut ot)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .filter(|x| x["test"] == json!(true))
                .count(),
            2
        );
        fs::write(
            &agenci,
            json!({"test-e2e-b": {"handle": "teste2eb", "test": true}}).to_string(),
        )
        .unwrap();
        ot.mtimes
            .insert(agenci.to_string_lossy().into_owned(), Some(21));
        let lista = a.lista(&mut ot).unwrap();
        let testowi: Vec<&str> = lista
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["test"] == json!(true))
            .map(|x| x["name"].as_str().unwrap())
            .collect();
        assert_eq!(testowi, ["test-e2e-b"]);
        let nie1 = t.sciezka().join("nie.json");
        let nie2 = t.sciezka().join("nie2.json");
        let mut pusta = Agenci::nowy(nie1.clone(), nie2, Value::Bool(true), Value::Array(vec![]));
        assert_eq!(pusta.lista(&mut ot).unwrap(), json!([]));
        assert!(pusta.moze_koordynowac(&mut ot, &json!("jarvo")).unwrap());
        let sciezka_nie = Value::String(nie1.to_string_lossy().into_owned());
        assert_eq!(pusta.mtime(&mut ot, &sciezka_nie).unwrap(), -1);
        assert_eq!(pusta.mtime(&mut ot, &sciezka_nie).unwrap(), -1);
        let blad = pusta.mtime(&mut ot, &json!(5)).unwrap_err();
        assert_eq!(blad.nazwa, "AttributeError");
    }

    #[test]
    fn agenci_recenzent_i_rozmowcy() {
        let t = Katalog::nowy();
        let fleet = t.sciezka().join("fleet.json");
        let agenci = t.sciezka().join("agenci.json");
        let mut ot = Atrapa::nowy();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(1));
        ot.mtimes
            .insert(agenci.to_string_lossy().into_owned(), Some(2));
        fs::write(
            &fleet,
            json!({
                "reviewer": "op",
                "orchestrator": "jarvo",
                "agents": [
                    {"name": "jarvo", "handle": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator"},
                    {"name": "jarvo-hacker", "handle": "hacker", "nazwa": "Hacker", "prywatny": true}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let mut a = Agenci::nowy(fleet.clone(), agenci, Value::Bool(false), Value::Array(vec![]));
        assert_eq!(a.recenzent(&mut ot).unwrap(), "op");
        let wpisy = json!([
            {"klucz": "op", "nazwa": "Operator", "kolejnosc": 0},
            {"klucz": "gpu", "nazwa": "Kernel", "kolejnosc": 2},
            {"klucz": "b", "nazwa": "B", "kolejnosc": 5},
            {"klucz": "a", "nazwa": "A", "kolejnosc": 5}
        ]);
        let wynik = a.rozmowcy(&mut ot, Some(&wpisy)).unwrap();
        let klucze: Vec<&str> = wynik
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["klucz"].as_str().unwrap())
            .collect();
        assert_eq!(klucze, ["s:op", "f:jarvo", "s:gpu", "s:a", "s:b", "f:jarvo-hacker"]);
        let bez = a.rozmowcy(&mut ot, None).unwrap();
        assert_eq!(
            bez.as_array()
                .unwrap()
                .iter()
                .map(|r| r["klucz"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["f:jarvo", "f:jarvo-hacker"]
        );
        fs::write(&fleet, json!({"orchestrator": "gpu"}).to_string()).unwrap();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(3));
        assert_eq!(a.recenzent(&mut ot).unwrap(), "gpu");
        fs::write(&fleet, json!({"reviewer": "Zly", "orchestrator": "gpu"}).to_string()).unwrap();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(4));
        assert_eq!(a.recenzent(&mut ot).unwrap(), "jarvo");
        fs::write(&fleet, json!({"reviewer": "", "orchestrator": "gpu"}).to_string()).unwrap();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(5));
        assert_eq!(a.recenzent(&mut ot).unwrap(), "gpu");
        fs::write(&fleet, "[1, 2]").unwrap();
        ot.mtimes
            .insert(fleet.to_string_lossy().into_owned(), Some(6));
        assert_eq!(a.recenzent(&mut ot).unwrap(), "jarvo");
    }

    #[test]
    fn agenci_instancja_e2e_i_klucz() {
        let t = Katalog::nowy();
        let (fleet, agenci, mut ot) = pliki_testowe(&t);
        let mut a = Agenci::nowy(fleet, agenci, Value::Bool(false), Value::Array(vec![]));
        assert_eq!(a.lista(&mut ot).unwrap().as_array().unwrap().len(), 2);
        a.e2e = Value::Bool(true);
        assert_eq!(a.lista(&mut ot).unwrap().as_array().unwrap().len(), 4);
        let stary_klucz = a.klucz.clone();
        assert!(stary_klucz.is_some());
        a.klucz = None;
        assert_eq!(a.lista(&mut ot).unwrap().as_array().unwrap().len(), 4);
    }

    #[test]
    fn czytaj_domyslny_zwraca_none_albo_json() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        let mut ot = Atrapa::nowy();
        fs::write(&p, "{\"a\": 1}").unwrap();
        assert_eq!(czytaj_domyslny(&mut ot, &p).unwrap(), json!({"a": 1}));
        fs::write(&p, "{zly").unwrap();
        assert_eq!(czytaj_domyslny(&mut ot, &p).unwrap(), Value::Null);
        assert_eq!(
            czytaj_domyslny(&mut ot, &t.sciezka().join("nie-ma.json")).unwrap(),
            Value::Null
        );
    }
}
