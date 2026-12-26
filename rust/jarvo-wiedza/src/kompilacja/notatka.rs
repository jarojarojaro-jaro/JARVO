//! Logika notatek kompilacji: marki, kandydaci, orzeczenia, prompt, ścieżki, linki, sygnatury, scalanie,
//! aktualizacja i zapis wyników (port `Kompilacja` z `wiedza/kompilacja.py`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::system::{py_split, py_strip};

use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{
    DATA_RE, KOLEJNOSC_TOZSAMOSCI, KSIEGA, Notatka, POZA_WYSZUKIWANIEM, Skarbiec, TOZSAMOSC, TYPY, bez_ogonkow, dzis,
    nazwa_pliku, sklej, zawiera_sekret,
};

use crate::szukanie::{self, Szukanie};

use super::pomoc;
use super::tekst;
use super::{AKTUALIZACJA, SPRZECZNOSC};
use super::{
    BladZapisu, KANDYDATOW, KANDYDATOW_FOLDERU, KANDYDATOW_LUSTRA, Kompilacja, LIMIT_TRESCI, MAX_LINKOW, MIN_ALIASU,
    PELNA_TRESC_KANDYDATOW, PODOBNY_TYTUL, Szkic,
};

type KluczWersji = (String, String, String, String, String);

fn typ_do_folderu(typ: &str) -> Option<&'static str> {
    match typ {
        "podmiot" => Some("podmioty"),
        "pojecie" => Some("pojecia"),
        "lekcja" => Some("pojecia"),
        "projekt" => Some("projekty"),
        "decyzja" => Some("projekty"),
        "rozmowa" => Some("rozmowy"),
        "blad" => Some("bledy"),
        _ => None,
    }
}

fn wartosc_lub_pusta(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => Value::Array(Vec::new()),
    }
}

impl<'a, 'h> Kompilacja<'a, 'h> {
    pub(super) fn marka_wartosci(&self, agent: &str, podana: Option<&Value>) -> Result<String, Blad> {
        let profil = self._agenci.get(agent).and_then(Value::as_object);
        let przypisana = szukanie::sprawdz_marke_wartosc(profil.and_then(|m| m.get("marka")))?;
        let podana = szukanie::sprawdz_marke_wartosc(podana)?;
        if !przypisana.is_empty() && !podana.is_empty() && przypisana != podana {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Marka szkicu nie zgadza się z profilem agenta",
            ));
        }
        Ok(if !przypisana.is_empty() { przypisana } else { podana })
    }

    pub(super) fn marka_fm(&self, fm: &Map<String, Value>) -> Result<String, Blad> {
        let agent = tekst::tekst_lub_pusty(fm.get("agent"));
        self.marka_wartosci(&agent, fm.get("marka"))
    }

    pub(super) fn marka(&self, szkic: &Szkic) -> Result<String, Blad> {
        let profil = self._agenci.get(&szkic.agent).and_then(Value::as_object);
        let przypisana = szukanie::sprawdz_marke_wartosc(profil.and_then(|m| m.get("marka")))?;
        let podana = szukanie::sprawdz_marke(Some(szkic.marka_pole.as_str()))?;
        if !przypisana.is_empty() && !podana.is_empty() && przypisana != podana {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Marka szkicu nie zgadza się z profilem agenta",
            ));
        }
        Ok(if !przypisana.is_empty() { przypisana } else { podana })
    }

    pub(super) fn zakres(&self, szkic: &Szkic) -> Result<Vec<String>, Blad> {
        let agent = szkic.agent.clone();
        let orz = match self
            ._agenci
            .get(&agent)
            .and_then(Value::as_object)
            .and_then(|m| m.get("orzeczenia"))
        {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => {
                if agent.is_empty() {
                    String::new()
                } else {
                    format!("orzeczenia/{agent}")
                }
            }
        };
        let marka = self.marka(szkic)?;
        szukanie::zakres_marki(&marka, &agent, &orz)
    }

    pub(super) fn foldery_marki(&self, szkic: &Szkic) -> Result<Vec<String>, Blad> {
        let marka = self.marka(szkic)?;
        if marka.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = vec![format!("brands/{marka}")];
        if !szkic.agent.is_empty() && self.sk.root.join("agenci").join(&szkic.agent).is_dir() {
            out.push(format!("agenci/{}", szkic.agent));
        }
        Ok(out)
    }

    pub(super) fn lustro_pamieci(&self, szkic: &Szkic) -> bool {
        szkic.plik.starts_with("pamiec-") || szkic.skad == "lustro memory"
    }

    pub(super) fn kandydaci(&self, ix: &mut Indeks, szkic: &Szkic) -> Result<Vec<Value>, Blad> {
        let zakres = self.zakres(szkic)?;
        let dobry = |r: &Value| -> bool {
            match r.get("typ").and_then(Value::as_str) {
                Some(t) => t != "orzeczenia" && t != "tozsamosc",
                None => true,
            }
        };
        let sciezka = |r: &Value| -> String { r.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned() };
        if self.lustro_pamieci(szkic) {
            let wpisy = tekst::wpisy_lustra(&szkic.tresc);
            let start = wpisy.len().saturating_sub(KANDYDATOW_LUSTRA);
            let mut out: Vec<Value> = Vec::new();
            for w in &wpisy[start..] {
                let opcje = Szukanie {
                    limit: 2,
                    zakres: &zakres,
                    wektory: self
                        .wektory
                        .as_ref()
                        .map(|k| k as &dyn jarvo_skarbiec::wektory::Osadzacz),
                    ..Szukanie::default()
                };
                for r in szukanie::szukaj_i_tematy(ix, w, opcje, true)?.0 {
                    if dobry(&r) && !out.iter().any(|o| sciezka(o) == sciezka(&r)) {
                        out.push(r);
                    }
                }
            }
            out.truncate(KANDYDATOW_LUSTRA);
            return Ok(out);
        }
        let zap = format!("{} {}", szkic.tytul, tekst::skroc(&szkic.tresc, 400));
        let opcje = Szukanie {
            limit: KANDYDATOW,
            zakres: &zakres,
            wektory: self
                .wektory
                .as_ref()
                .map(|k| k as &dyn jarvo_skarbiec::wektory::Osadzacz),
            ..Szukanie::default()
        };
        let mut out: Vec<Value> = Vec::new();
        for r in szukanie::szukaj_i_tematy(ix, &zap, opcje, true)?.0 {
            if dobry(&r) {
                out.push(r);
            }
        }
        if zakres.is_empty() {
            for folder in ["podmioty", "user"] {
                let opcje2 = Szukanie {
                    limit: KANDYDATOW_FOLDERU,
                    folder: Some(folder),
                    zakres: &zakres,
                    wektory: self
                        .wektory
                        .as_ref()
                        .map(|k| k as &dyn jarvo_skarbiec::wektory::Osadzacz),
                    ..Szukanie::default()
                };
                for r in szukanie::szukaj(ix, &zap, opcje2)? {
                    let typ = r.get("typ").and_then(Value::as_str);
                    if dobry(&r) && typ != Some("hub") && !out.iter().any(|o| sciezka(o) == sciezka(&r)) {
                        out.push(r);
                    }
                }
            }
        }
        Ok(out)
    }

    pub(super) fn orzeczenia(&self, agent: &str, marka: &str) -> Result<Vec<String>, Blad> {
        let mut pliki: Vec<String> = vec!["orzeczenia/wszyscy".to_owned()];
        if !agent.is_empty() {
            let z_meta = self
                ._agenci
                .get(agent)
                .and_then(Value::as_object)
                .and_then(|m| m.get("orzeczenia"));
            let rel = match z_meta {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => format!("orzeczenia/{agent}"),
            };
            pliki.push(rel);
        }
        let marki: Vec<String> = if !marka.is_empty() {
            vec![marka.to_owned()]
        } else {
            szukanie::marki_z_orzeczeniami(&self.sk)
        };
        for m in marki {
            pliki.push(format!("orzeczenia/marki/{m}"));
        }
        let pliki_arg: Vec<(String, usize)> = pliki
            .into_iter()
            .map(|rel| {
                let limit = if rel.starts_with("orzeczenia/marki/") {
                    crate::zapisy::MAX_ORZECZEN_MARKI
                } else {
                    crate::zapisy::MAX_ORZECZEN
                };
                (rel, limit)
            })
            .collect();
        let wart = crate::zapisy::orzeczenia_w_mocy(&self.sk, &pliki_arg)?;
        let linie = wart
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        Ok(linie)
    }

    pub(super) fn prompt_z_trescia(&self, szkic: &Szkic, tresc: &str, kandydaci: &[Value]) -> Result<String, Blad> {
        let marka = self.marka(szkic)?;
        let agent = if szkic.agent.is_empty() {
            "brak"
        } else {
            szkic.agent.as_str()
        };
        let lustro = self.lustro_pamieci(szkic);
        let tagi: Vec<String> = szkic.tagi.iter().map(tekst_pythona).collect();
        let tagi_txt = if tagi.is_empty() {
            "-".to_owned()
        } else {
            tagi.join(", ")
        };
        let mut linie: Vec<String> = vec![
            format!("Agent, którego dotyczy szkic: {agent}"),
            format!("Dziś: {}", dzis()),
            String::new(),
            format!(
                "SZKIC{}:",
                if lustro {
                    " (lustro pamięci: tylko fakty, których nie ma w kandydatach)"
                } else {
                    ""
                }
            ),
            format!("- typ proponowany: {}", szkic.typ),
            format!("- tytuł: {}", szkic.tytul),
            format!("- źródło: {}", szkic.zrodlo),
            format!(
                "- skąd: {}",
                if szkic.skad.is_empty() {
                    "-"
                } else {
                    szkic.skad.as_str()
                }
            ),
            format!(
                "- utworzono: {}",
                if szkic.utworzono.is_empty() {
                    "-"
                } else {
                    szkic.utworzono.as_str()
                }
            ),
            format!("- tagi: {tagi_txt}"),
        ];
        if !szkic.sygnatury.is_empty() {
            linie.push(format!("- sygnatury: {}", szkic.sygnatury.join(" | ")));
        }
        linie.push("- treść:".to_owned());
        linie.push(if szkic.typ == "rozmowa" {
            tresc.to_owned()
        } else {
            tekst::skroc(tresc, LIMIT_TRESCI)
        });
        linie.push(String::new());
        linie.push("ORZECZENIA WŁAŚCICIELA (wiążące, z datą; nowsze niż notatka rozstrzygają):".to_owned());
        if !marka.is_empty() {
            let foldery = self.foldery_marki(szkic)?;
            let lista = foldery.iter().map(|f| format!("{f}/")).collect::<Vec<_>>().join(", ");
            let linia = format!(
                "Marka agenta: {marka}. Notatki tylko w folderach: {lista}; linki tylko do ścieżek z listy niżej (ten agent nie widzi innych marek, projektów ani rozmów)."
            );
            linie.insert(1, linia);
        }
        let orz = self.orzeczenia(&szkic.agent, &marka)?;
        if orz.is_empty() {
            linie.push("- brak".to_owned());
        } else {
            linie.extend(orz);
        }
        linie.push(String::new());
        linie.push("KANDYDACI (istniejące notatki, najbliższe tematycznie):".to_owned());
        if kandydaci.is_empty() {
            linie.push("- brak".to_owned());
        }
        for (i, k) in kandydaci.iter().enumerate() {
            let sciezka = k.get("sciezka").and_then(Value::as_str).unwrap_or("");
            let typ_k = k.get("typ").and_then(Value::as_str).unwrap_or("");
            let zmieniono = match k.get("zmieniono") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "-".to_owned(),
            };
            let tytul_k = k.get("tytul").and_then(Value::as_str).unwrap_or("");
            let streszczenie_k = tekst::tekst_lub_pusty(k.get("streszczenie"));
            linie.push(format!(
                "- [{sciezka}] ({typ_k}, zmieniono: {zmieniono}) {tytul_k}: {streszczenie_k}"
            ));
            if i < PELNA_TRESC_KANDYDATOW {
                match self.sk.wczytaj(sciezka) {
                    Ok(n) => {
                        let t = jarvo_skarbiec::skarbiec::bez_gen(&n.tresc);
                        let t = py_strip(&t);
                        let t: String = t.chars().take(1500).collect();
                        let t = t.replace('\n', "\n  ");
                        linie.push(format!("  treść: {t}"));
                    }
                    Err(e) if pomoc::czy_wczytaj_zlapany_wasko(&e) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        linie.push(String::new());
        linie.push("DOSTĘPNE ŚCIEŻKI DO LINKÓW (tylko te i kandydaci):".to_owned());
        let zakres = self.zakres(szkic)?;
        for h in self.huby(&zakres)? {
            linie.push(format!("- {h}"));
        }
        Ok(linie.join("\n"))
    }

    pub(super) fn sciezka_nowej(&self, wynik: &Map<String, Value>, szkic: &Szkic) -> Result<String, Blad> {
        let typ = tekst::tekst_truthy_lub(wynik.get("typ"), &szkic.typ);
        let prop = tekst::prop_sciezki(wynik);
        let (folder, nazwa) = match prop.rsplit_once('/') {
            Some((f, n)) => (f, n),
            None => ("", prop.as_str()),
        };
        let tytul = match wynik.get("tytul") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => {
                if !nazwa.is_empty() {
                    nazwa.to_owned()
                } else {
                    szkic.tytul.clone()
                }
            }
        };
        let wlasne = self.foldery_marki(szkic)?;
        if !wlasne.is_empty() {
            let f = if wlasne.iter().any(|w| w.as_str() == folder) {
                folder
            } else {
                wlasne[0].as_str()
            };
            return Ok(format!("{f}/{}", nazwa_pliku(&tytul)));
        }
        if typ == "blad" {
            return Ok(format!("{KSIEGA}/{}", nazwa_pliku(&tytul)));
        }
        let o_agencie = matches!(wynik.get("o_agencie"), Some(Value::Bool(true)));
        let o_wlascicielu = matches!(wynik.get("o_wlascicielu"), Some(Value::Bool(true))) || szkic.pamiec == "user";
        if o_wlascicielu && matches!(typ.as_str(), "fakt" | "decyzja" | "lekcja") && !o_agencie {
            return Ok(format!("user/{}", nazwa_pliku(&tytul)));
        }
        let istnieje = |f: &str| -> bool { f.matches('/').count() == 1 && self.sk.root.join(f).is_dir() };
        let mut folder = folder.to_owned();
        let dozwolony = pomoc::folder_notatek(&folder)
            || (folder.starts_with("agenci/") && o_agencie && istnieje(&folder))
            || (folder.starts_with("brands/") && istnieje(&folder));
        if !dozwolony {
            if o_agencie && !szkic.agent.is_empty() && istnieje(&format!("agenci/{}", szkic.agent)) {
                folder = format!("agenci/{}", szkic.agent);
            } else if let Some(f) = typ_do_folderu(&typ) {
                folder = f.to_owned();
            } else if typ == "fakt" && wynik.get("aliasy").is_some_and(prawdziwa) {
                folder = "podmioty".to_owned();
            } else {
                folder = "pojecia".to_owned();
            }
        }
        Ok(format!("{folder}/{}", nazwa_pliku(&tytul)))
    }

    pub(super) fn podmiot_nazwany(&self, tekst_we: &str, kandydaci: &[Value]) -> Result<Option<String>, Blad> {
        let slowa = szukanie::slowa_lista(tekst_we);
        for k in kandydaci {
            let s = tekst::plik_kandydata(k);
            let ostatni = s.rsplit('/').next().unwrap_or(s);
            if !s.starts_with("podmioty/") || ostatni.starts_with("_hub-") {
                continue;
            }
            let n = match self.sk.wczytaj(s) {
                Ok(n) => n,
                Err(e) if pomoc::czy_wczytaj_zlapany(&e) => continue,
                Err(e) => return Err(e),
            };
            let aliasy: Vec<&Value> = match n.fm.get("aliasy") {
                Some(Value::Array(a)) => a.iter().collect(),
                _ => Vec::new(),
            };
            let mut nazwy: Vec<String> = Vec::new();
            for a in aliasy {
                let t = tekst_pythona(a);
                if py_strip(&t).chars().count() >= MIN_ALIASU {
                    nazwy.push(t);
                }
            }
            if nazwy.is_empty() {
                let pierwszy = py_split(ostatni).next().unwrap_or("");
                nazwy.push(pierwszy.to_owned());
            }
            for x in &nazwy {
                let fraza = szukanie::slowa_lista(x);
                if !fraza.is_empty() && szukanie::ma_fraze(&slowa, &fraza) {
                    return Ok(Some(s.to_owned()));
                }
            }
        }
        Ok(None)
    }

    pub(super) fn linki(
        &self,
        wynik: &Map<String, Value>,
        sciezka: &str,
        kandydaci: &[Value],
        stare: &[String],
        zakres: &[String],
    ) -> Result<Vec<String>, Blad> {
        let folder = sciezka.split('/').next().unwrap_or(sciezka);
        let katalog = match sciezka.rsplit_once('/') {
            Some((k, _)) => k,
            None => sciezka,
        };
        let mut out: Vec<String> = Vec::new();
        fn dodaj(
            out: &mut Vec<String>,
            c: Option<&str>,
            sciezka: &str,
            sk: &Skarbiec,
            zakres: &[String],
        ) -> Result<(), Blad> {
            let Some(c) = c else {
                return Ok(());
            };
            if c.is_empty() || c == sciezka || out.iter().any(|x| x.as_str() == c) {
                return Ok(());
            }
            if sk.istnieje(c)? && szukanie::w_zakresie(c, zakres) {
                out.push(c.to_owned());
            }
            Ok(())
        }
        for c in stare {
            dodaj(&mut out, Some(c.as_str()), sciezka, &self.sk, zakres)?;
        }
        let (zbior, znane) = self.sk.mapa();
        let linki_modelu: Vec<String> = match wynik.get("linki") {
            Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
            Some(Value::String(s)) if !s.is_empty() => s.chars().map(|c| c.to_string()).collect(),
            Some(Value::Object(o)) if !o.is_empty() => o.keys().cloned().collect(),
            _ => Vec::new(),
        };
        for c in linki_modelu {
            let rozw = self.sk.rozwiaz(&c, Some(&znane), Some(&zbior))?;
            dodaj(&mut out, rozw.as_deref(), sciezka, &self.sk, zakres)?;
        }
        let mut hub: Option<String> = None;
        if (folder == "agenci" || folder == "brands") && katalog.matches('/').count() == 1 {
            let katalog_path = self.sk.root.join(katalog);
            if let Ok(wpisy) = fs::read_dir(&katalog_path) {
                for wpis in wpisy.flatten() {
                    let nazwa = wpis.file_name().to_string_lossy().into_owned();
                    if nazwa.starts_with("_hub-") && nazwa.ends_with(".md") {
                        hub = Some(self.sk.rel(&wpis.path()));
                        break;
                    }
                }
            }
        }
        if hub.is_none()
            && let Some((h, _)) = jarvo_skarbiec::skarbiec::hub_folder(folder)
        {
            hub = Some(format!("{folder}/{h}"));
        }
        if let Some(h) = &hub
            && !out.iter().any(|x| x == h)
            && szukanie::w_zakresie(h, zakres)
        {
            out.insert(0, h.clone());
        }
        let prefiks_katalogu = format!("{katalog}/");
        let ma_sasiada = out
            .iter()
            .any(|c| c.starts_with(&prefiks_katalogu) && hub.as_deref() != Some(c.as_str()));
        if !ma_sasiada {
            for k in kandydaci {
                let s = tekst::plik_kandydata(k);
                let ostatni = s.rsplit('/').next().unwrap_or(s);
                if s.starts_with(&prefiks_katalogu) && !ostatni.starts_with("_hub-") {
                    dodaj(&mut out, Some(s), sciezka, &self.sk, zakres)?;
                    break;
                }
            }
        }
        let ma_inny = out.iter().any(|c| c.split('/').next().unwrap_or("") != folder);
        if !ma_inny {
            for k in kandydaci {
                let s = tekst::plik_kandydata(k);
                if s.split('/').next().unwrap_or("") != folder {
                    dodaj(&mut out, Some(s), sciezka, &self.sk, zakres)?;
                    break;
                }
            }
        }
        out.truncate(MAX_LINKOW);
        Ok(out)
    }

    pub(super) fn sygnatury_wyniku(&self, szkic: &Szkic, wynik: &Map<String, Value>) -> Vec<String> {
        let od_modelu: Vec<Value> = match wynik.get("sygnatury") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut items: Vec<Value> = szkic.sygnatury.iter().cloned().map(Value::String).collect();
        items.extend(od_modelu);
        let mut fm = Map::new();
        fm.insert("sygnatury".to_owned(), Value::Array(items));
        let surowe = crate::zapisy::sygnatury(&fm);
        let mut widziane: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for s in surowe {
            if !widziane.insert(s.clone()) {
                continue;
            }
            if crate::zapisy::wzorzec_sygnatury(&s).is_some() && zawiera_sekret(&s).is_none() {
                out.push(s);
            }
        }
        out
    }

    pub(super) fn cel_kompilacji(&self, rel: &str) -> bool {
        let czesci: Vec<&str> = rel.split('/').collect();
        if czesci.len() >= 2 && pomoc::folder_notatek(czesci[0]) {
            return true;
        }
        czesci.len() >= 3 && (czesci[0] == "agenci" || czesci[0] == "brands")
    }

    pub(super) fn wlasny_format(&self, rel: &str) -> Result<bool, Blad> {
        if !(rel.starts_with("brands/")
            || rel.starts_with("inspiracje/")
            || rel.starts_with("agenci/")
            || rel.starts_with("user/"))
        {
            return Ok(false);
        }
        let n = match self.sk.wczytaj(rel) {
            Ok(n) => n,
            Err(e) if pomoc::czy_wczytaj_zlapany(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        let typ = n.fm.get("typ");
        if rel.starts_with("agenci/") {
            Ok(matches!(typ, Some(Value::String(s)) if s.as_str() == "tozsamosc"))
        } else {
            // źródło w user/ to słowa właściciela (jego opowieść): kompilacja nigdy ich nie poprawia ani nie dopisuje
            let zrodlo = rel.starts_with("user/") && matches!(typ, Some(Value::String(s)) if s.as_str() == "zrodlo");
            Ok(zrodlo || !typ.is_some_and(prawdziwa))
        }
    }

    pub(super) fn bliska_notatka(&self, sciezka: &str) -> Result<Option<String>, Blad> {
        let (folder, nazwa) = match sciezka.rsplit_once('/') {
            Some((f, n)) => (f, n),
            None => ("", sciezka),
        };
        let klucz = tekst::rdzenie(nazwa);
        if klucz.is_empty() {
            return Ok(None);
        }
        let katalog = self.sk.root.join(folder);
        if !katalog.is_dir() {
            return Ok(None);
        }
        let Ok(wpisy) = fs::read_dir(&katalog) else {
            return Ok(None);
        };
        let mut najlepsza: Option<String> = None;
        let mut wynik = 0.0f64;
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let nazwa_p = wpis.file_name().to_string_lossy().into_owned();
            if !pomoc::pasuje_md(&nazwa_p) {
                continue;
            }
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if stem.starts_with("_hub-") || stem == nazwa {
                continue;
            }
            if self.wlasny_format(&format!("{folder}/{stem}"))? {
                continue;
            }
            let inny = tekst::rdzenie(&stem);
            let j = if inny.is_empty() {
                0.0
            } else {
                let inter = klucz.intersection(&inny).count();
                let unia = klucz.len() + inny.len() - inter;
                inter as f64 / unia as f64
            };
            if j >= PODOBNY_TYTUL && j > wynik {
                najlepsza = Some(format!("{folder}/{stem}"));
                wynik = j;
            }
        }
        Ok(najlepsza)
    }

    pub(super) fn klucz_wersji(&self, szkic: &Szkic) -> Result<KluczWersji, Blad> {
        let tytul = py_split(&bez_ogonkow(&szkic.tytul).to_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        Ok((
            szkic.agent.clone(),
            self.marka(szkic)?,
            tytul,
            szkic.zrodlo.clone(),
            szkic.skad.clone(),
        ))
    }

    pub(super) fn zastapione(&self, szkice: &[PathBuf]) -> Result<HashMap<PathBuf, String>, Blad> {
        let mut ostatni: HashMap<KluczWersji, PathBuf> = HashMap::new();
        let mut klucze: Vec<(PathBuf, KluczWersji)> = Vec::new();
        for p in szkice {
            let s = match self.wczytaj_szkic(p) {
                Ok(s) => s,
                Err(_) => continue,
            };
            // dwie wiadomości o jednym temacie to dwie zmiany, a nie dwie wersje notatki
            if s.agent.is_empty() || s.typ == "temat" || self.lustro_pamieci(&s) {
                continue;
            }
            let k = self.klucz_wersji(&s)?;
            klucze.push((p.clone(), k.clone()));
            ostatni.insert(k, p.clone());
        }
        let mut out = HashMap::new();
        for (p, k) in klucze {
            if let Some(o) = ostatni.get(&k)
                && o != &p
            {
                let nazwa = o
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.insert(p, nazwa);
            }
        }
        Ok(out)
    }

    pub(super) fn wlasna_notatka(&self, szkic: &Szkic) -> Result<Option<String>, Blad> {
        let agent = &szkic.agent;
        let zrodlo = &szkic.zrodlo;
        if agent.is_empty() || zrodlo.is_empty() || self.lustro_pamieci(szkic) {
            return Ok(None);
        }
        let nazwa = nazwa_pliku(&szkic.tytul);
        let wlasne = self.foldery_marki(szkic)?;
        if nazwa.contains('[') || nazwa.contains('*') || nazwa.contains('?') {
            return Ok(None);
        }
        let pliki = pomoc::znajdz_pliki_md(&self.sk.root, &format!("{nazwa}.md"));
        for p in pliki {
            let rel = self.sk.rel(&p);
            if POZA_WYSZUKIWANIEM.iter().any(|pref| rel.starts_with(*pref))
                || rel.starts_with("briefy/")
                || rel.starts_with(&format!("{TOZSAMOSC}/"))
            {
                continue;
            }
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if stem.starts_with("_hub-") {
                continue;
            }
            if self.wlasny_format(&rel)? {
                continue;
            }
            if !wlasne.is_empty() && !wlasne.iter().any(|f| rel.starts_with(&format!("{f}/"))) {
                continue;
            }
            let n = self.sk.wczytaj(&rel)?;
            let zrodlo_tekst = tekst::tekst_lub_pusty(n.fm.get("zrodlo"));
            let zrodla: Vec<String> = zrodlo_tekst.split(';').map(|z| py_strip(z).to_owned()).collect();
            let agent_n = tekst::tekst_lub_pusty(n.fm.get("agent"));
            if agent_n.as_str() == agent.as_str() && zrodla.iter().any(|z| z == zrodlo) {
                return Ok(Some(rel));
            }
        }
        Ok(None)
    }

    pub(super) fn nowa_wersja(&self, szkic: &Szkic, wyniki: &[Value], cel: &str) -> Result<Map<String, Value>, Blad> {
        let n = self.sk.wczytaj(cel)?;
        let tresc = tekst::bez_ramy(&szkic.tresc);
        let porownanie = |s: &str| py_split(s).collect::<Vec<_>>().join(" ");
        if porownanie(&tresc) == porownanie(&tekst::tresc_wlasciwa(&n)) {
            let mut m = Map::new();
            m.insert("decyzja".to_owned(), Value::String("odrzuc".to_owned()));
            m.insert(
                "powod".to_owned(),
                Value::String(format!("bez zmian względem własnej notatki [[{cel}]]")),
            );
            return Ok(m);
        }
        let cel_md = format!("{cel}.md");
        let mut model: Option<&Map<String, Value>> = None;
        for w in wyniki {
            let Some(wm) = w.as_object() else {
                continue;
            };
            let decyzja = match wm.get("decyzja") {
                Some(Value::String(s)) => s.as_str(),
                _ => "",
            };
            if decyzja != AKTUALIZACJA && decyzja != SPRZECZNOSC {
                continue;
            }
            let prop_s = tekst::tekst_lub_pusty(wm.get("sciezka"));
            let prop = py_strip(&prop_s).trim_matches('/');
            if prop == cel || prop == cel_md.as_str() {
                model = Some(wm);
                break;
            }
        }
        let pusta = Map::new();
        let model: &Map<String, Value> = match model {
            Some(m) => m,
            None => &pusta,
        };
        let streszczenie = match model.get("streszczenie") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => {
                if !n.streszczenie.is_empty() {
                    Value::String(n.streszczenie.clone())
                } else {
                    Value::String(n.tytul.clone())
                }
            }
        };
        let mut m = Map::new();
        m.insert("decyzja".to_owned(), Value::String("aktualizacja".to_owned()));
        m.insert("sciezka".to_owned(), Value::String(cel.to_owned()));
        m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
        m.insert("typ".to_owned(), Value::String(n.typ()));
        m.insert("streszczenie".to_owned(), streszczenie);
        m.insert("tresc".to_owned(), Value::String(tresc));
        m.insert("tagi".to_owned(), wartosc_lub_pusta(model.get("tagi")));
        m.insert("linki".to_owned(), wartosc_lub_pusta(model.get("linki")));
        m.insert("pytania".to_owned(), wartosc_lub_pusta(model.get("pytania")));
        m.insert("slowa".to_owned(), wartosc_lub_pusta(model.get("slowa")));
        m.insert("zastap".to_owned(), Value::Bool(true));
        m.insert(
            "powod".to_owned(),
            Value::String(
                "nowa wersja własnej notatki agenta (to samo źródło): treść ze szkicu, bez scalania".to_owned(),
            ),
        );
        Ok(m)
    }

    pub(super) fn data_szkicu(&self, szkic: &Szkic) -> String {
        let ostatni = szkic.zrodlo.rsplit('/').next().unwrap_or("");
        for pole in [ostatni, szkic.utworzono.as_str()] {
            let pierwsze = tekst::skroc(pole, 10);
            if DATA_RE.is_match(&pierwsze) {
                return pierwsze;
            }
        }
        dzis()
    }

    pub(super) fn dawny(&self, szkic: &Szkic, n: &Notatka) -> bool {
        let v =
            n.fm.get("zmieniono")
                .filter(|x| prawdziwa(x))
                .or_else(|| n.fm.get("utworzono").filter(|x| prawdziwa(x)));
        let s = match v {
            Some(x) => tekst_pythona(x),
            None => String::new(),
        };
        let s = tekst::skroc(&s, 10);
        self.data_szkicu(szkic) < s
    }

    /// Szkic nie stoi na słowach właściciela, a notatka to jego decyzja: jej streszczenia taki szkic nie zmienia.
    fn cudze_w_decyzji(&self, stara: &Notatka, szkic: &Szkic, wynik: &Map<String, Value>) -> bool {
        stara.typ() == "decyzja" && !self.od_wlasciciela(szkic, &tekst::tekst_lub_pusty(wynik.get("cytat")))
    }

    pub(super) fn scal_aktualizacje(
        &self,
        stara: &Notatka,
        szkic: &Szkic,
        wynik: &Map<String, Value>,
        streszczenie: &str,
    ) -> Option<(String, String)> {
        let dawny = self.dawny(szkic, stara);
        let koryguje = matches!(wynik.get("koryguje"), Some(Value::Bool(true))) && !dawny;
        let zmiana = koryguje && tekst::zmienia_streszczenie(stara, streszczenie);
        let tresc_modelu = tekst::bez_ramy(&tekst::tekst_lub_pusty(wynik.get("tresc")));
        let t = if tresc_modelu.is_empty() {
            streszczenie.to_owned()
        } else {
            tresc_modelu
        };
        let mut nowe = tekst::nowe_zdania(stara, &t);
        let opis = if zmiana {
            streszczenie.to_owned()
        } else if koryguje {
            // model zgłasza korektę, a w streszczeniu powtórzył stary stan: mówi go zdanie treści o tym samym, czyli z co
            // najmniej trzema wspólnymi słowami (bez liczb i krótkich słówek); gdy takiego nie ma, streszczenie zostaje
            let slowa = |z: &str| -> HashSet<String> {
                tekst::rdzenie(z)
                    .into_iter()
                    .filter(|w| {
                        w.chars().count() >= 4
                            && !w.starts_with(|c: char| c.is_ascii_digit())
                            && !matches!(w.as_str(), "from" | "with" | "will" | "that" | "this" | "have" | "been")
                    })
                    .collect()
            };
            let stare = slowa(&stara.streszczenie);
            nowe.iter()
                .map(|z| (slowa(z).intersection(&stare).count(), z))
                .filter(|(n, _)| *n >= 3)
                .max_by_key(|(n, _)| *n)
                .map(|(_, z)| z.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if nowe.is_empty() && !opis.is_empty() {
            nowe.push(opis.clone());
        }
        if nowe.is_empty() {
            return None;
        }
        let data = format!("{}: ", self.data_szkicu(szkic));
        let cudze = self.cudze_w_decyzji(stara, szkic, wynik);
        Some(tekst::dopisz_zdania(
            stara,
            &nowe,
            &data,
            &opis,
            dawny,
            cudze,
            self.angielski,
        ))
    }

    pub(super) fn zapisz_klucze(&self, rel: &str, wynik: &Map<String, Value>, nowa: bool) -> Result<(), Blad> {
        let Some(klucze) = crate::zapisy::klucze_wpisu(wynik.get("pytania"), wynik.get("slowa")) else {
            return Ok(());
        };
        let wartosc = if nowa {
            Value::Object(klucze)
        } else {
            let nowe_val = Value::Object(klucze);
            let stare = crate::zapisy::czytaj_klucze(&self.sk);
            match crate::zapisy::scal_klucze(Some(&nowe_val), stare.get(rel)) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            }
        };
        let mut zmiany = Map::new();
        zmiany.insert(rel.to_owned(), wartosc);
        crate::zapisy::zapisz_klucze(&self.sk, &zmiany)?;
        Ok(())
    }

    pub(super) fn cele(&self, wyniki: &[Value], szkic: &Szkic) -> Result<HashSet<String>, Blad> {
        let mut cele: HashSet<String> = HashSet::new();
        for w in wyniki {
            let Some(wm) = w.as_object() else {
                continue;
            };
            let decyzja = tekst::tekst_lub_pusty(wm.get("decyzja"));
            // główny temat też jest celem: drugi szkic tej samej fali musi zobaczyć wpis pierwszego, żeby go zastąpić
            if let Some(temat) = self.wynik_tematu(wm)? {
                cele.insert(temat);
            }
            if decyzja == AKTUALIZACJA || decyzja == SPRZECZNOSC {
                cele.insert(tekst::prop_sciezki(wm));
            } else if decyzja == "nowa" {
                let sciezka = self.sciezka_nowej(wm, szkic)?;
                cele.insert(sciezka.clone());
                if let Some(bliska) = self.bliska_notatka(&sciezka)? {
                    cele.insert(bliska);
                }
            }
        }
        cele.extend(szkic.temat_prosby());
        Ok(cele)
    }

    pub(super) fn zastosuj(
        &mut self,
        szkic: &Szkic,
        wynik_we: &Map<String, Value>,
        kandydaci: &[Value],
    ) -> Result<String, BladZapisu> {
        let mut wynik = wynik_we.clone();
        let mut decyzja = wynik.get("decyzja").and_then(Value::as_str).unwrap_or("").to_owned();
        let mut powod = {
            let p = tekst::tekst_lub_pusty(wynik.get("powod"));
            let p = tekst::normalizuj_spacje(&p);
            tekst::skroc(&p, 160)
        };
        if decyzja == "odrzuc" {
            self.ink_raport("odrzucone", 1);
            return Ok(format!(
                "odrzucony ({})",
                if powod.is_empty() { "bez powodu" } else { powod.as_str() }
            ));
        }
        let mut tytul = {
            let t = tekst::tekst_truthy_lub(wynik.get("tytul"), &szkic.tytul);
            let t = tekst::normalizuj_spacje(&t);
            tekst::skroc(&t, 120)
        };
        let mut streszczenie = tekst::tekst_truthy_lub(wynik.get("streszczenie"), &tytul);
        let mut tresc = {
            let t = tekst::bez_ramy(&tekst::tekst_lub_pusty(wynik.get("tresc")));
            if t.is_empty() {
                py_strip(&szkic.tresc).to_owned()
            } else {
                t
            }
        };
        if zawiera_sekret(&format!("{tytul}\n{streszczenie}\n{tresc}")).is_some() {
            self.ink_raport("odrzucone", 1);
            return Err(BladZapisu::Odrzucony("sekret w treści".to_owned()));
        }
        let mut typ = tekst::tekst_truthy_lub(wynik.get("typ"), &szkic.typ);
        if !TYPY.contains(&typ.as_str()) || matches!(typ.as_str(), "hub" | "orzeczenia" | "zrodlo") {
            typ = if TYPY.contains(&szkic.typ.as_str()) {
                szkic.typ.clone()
            } else {
                "fakt".to_owned()
            };
        }
        // ustalenie właściciela stoi tylko na jego słowach: bez zgodnego cytatu to fakt, a jego decyzja się nie zmienia
        if !self.od_wlasciciela(szkic, &tekst::tekst_lub_pusty(wynik.get("cytat"))) {
            let jego_decyzja = self
                .sk
                .wczytaj(&tekst::prop_sciezki(&wynik))
                .is_ok_and(|n| n.typ() == "decyzja");
            if jego_decyzja {
                typ = "decyzja".to_owned();
                wynik.insert("koryguje".to_owned(), Value::Bool(false));
            } else if typ == "decyzja" {
                typ = "fakt".to_owned();
                powod.push_str("; bez słów właściciela, więc nie decyzja");
            }
        }
        let wlasne = self.foldery_marki(szkic)?;
        if szkic.typ == "blad" && wlasne.is_empty() {
            typ = "blad".to_owned();
            wynik.insert("typ".to_owned(), Value::String("blad".to_owned()));
        }
        let syg = self.sygnatury_wyniku(szkic, &wynik);
        let mut wg_klucza: Map<String, Value> = Map::new();
        let mut kandydaci_tagow: Vec<Value> = szkic.tagi.clone();
        kandydaci_tagow.extend(tekst::iter_unpack(wynik.get("tagi")));
        for t in kandydaci_tagow {
            let s = py_strip(&tekst_pythona(&t)).to_owned();
            if !s.is_empty() {
                let klucz = bez_ogonkow(&s).to_lowercase();
                if !wg_klucza.contains_key(&klucz) {
                    wg_klucza.insert(klucz, Value::String(s));
                }
            }
        }
        let tagi: Vec<String> = wg_klucza
            .values()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .take(8)
            .collect();
        let mut aliasy: Vec<String> = Vec::new();
        if let Some(Value::Array(a)) = wynik.get("aliasy") {
            for a_val in a {
                let raw = tekst_pythona(a_val);
                if !py_strip(&raw).is_empty() && zawiera_sekret(&raw).is_none() {
                    let podmienione = raw.replace(',', " ");
                    let zlozone = tekst::normalizuj_spacje(&podmienione);
                    aliasy.push(tekst::skroc(&zlozone, 40));
                    if aliasy.len() >= 8 {
                        break;
                    }
                }
            }
        }
        let wazne_do_tekst = tekst::tekst_lub_pusty(wynik.get("wazne_do"));
        let wazne_do_raw = py_strip(&wazne_do_tekst).to_owned();
        let wazne_do = if DATA_RE.is_match(&wazne_do_raw) {
            wazne_do_raw
        } else {
            String::new()
        };
        let mut cel = tekst::prop_sciezki(&wynik);
        let cel_istnieje = if cel.is_empty() {
            false
        } else {
            self.sk.istnieje(&cel)? && self.cel_kompilacji(&cel) && !KOLEJNOSC_TOZSAMOSCI.contains(&cel.as_str())
        };
        let cel_hub = if cel_istnieje {
            let ostatni = cel.rsplit('/').next().unwrap_or(cel.as_str());
            let mut ch = ostatni.starts_with("_hub-") || cel.starts_with("briefy/");
            if !ch {
                ch = self.wlasny_format(&cel)?;
            }
            if !ch {
                ch = !wlasne.is_empty() && !wlasne.iter().any(|f| cel.starts_with(&format!("{f}/")));
            }
            if !ch {
                ch = typ == "blad" && wlasne.is_empty() && !cel.starts_with(&format!("{KSIEGA}/"));
            }
            ch
        } else {
            false
        };
        if (decyzja == AKTUALIZACJA || decyzja == SPRZECZNOSC) && (!cel_istnieje || cel_hub) {
            decyzja = "nowa".to_owned();
        }
        let zakres = self.zakres(szkic)?;
        let mut dopisane = wynik.get("zastap").is_some_and(prawdziwa);
        let mut nowa_sciezka = String::new();
        if decyzja == "nowa" {
            let mut sc = self.sciezka_nowej(&wynik, szkic)?;
            if self.wlasny_format(&sc)? {
                sc.push_str(" (notatka)");
            }
            if self.sk.istnieje(&sc)? {
                decyzja = "aktualizacja".to_owned();
                cel = sc;
            } else {
                let mut zalatwione = false;
                if (typ == "fakt" || typ == "podmiot")
                    && wlasne.is_empty()
                    && !matches!(wynik.get("o_agencie"), Some(Value::Bool(true)))
                    && !sc.starts_with("user/")
                    // nowy podmiot poznaje się po tytule: w treści konta Devin pada też nazwa karty, którą je opłacono
                    && let Some(podmiot) = self.podmiot_nazwany(
                        &if typ == "podmiot" { tytul.clone() } else { format!("{tytul} {tresc}") },
                        kandydaci,
                    )?
                {
                    let stara_p = self.sk.wczytaj(&podmiot)?;
                    let nowe_zdania = tekst::nowe_zdania(&stara_p, &tresc);
                    if nowe_zdania.is_empty() {
                        self.ink_raport("odrzucone", 1);
                        return Ok(format!("odrzucony (już w notatce podmiotu [[{podmiot}]])"));
                    }
                    decyzja = "aktualizacja".to_owned();
                    cel = podmiot;
                    dopisane = true;
                    tytul = stara_p.tytul.clone();
                    let typ_starej = stara_p.typ();
                    typ = if typ_starej.is_empty() {
                        "podmiot".to_owned()
                    } else {
                        typ_starej
                    };
                    let data = format!("{}: ", self.data_szkicu(szkic));
                    let dawny = self.dawny(szkic, &stara_p);
                    let cudze = self.cudze_w_decyzji(&stara_p, szkic, &wynik);
                    let (ns, nt) =
                        tekst::dopisz_zdania(&stara_p, &nowe_zdania, &data, "", dawny, cudze, self.angielski);
                    streszczenie = ns;
                    tresc = nt;
                    powod = format!("fakt o podmiocie dopisany do jego notatki; {powod}")
                        .trim_end_matches([';', ' '])
                        .to_owned();
                    zalatwione = true;
                }
                if !zalatwione
                    && !sc.starts_with("rozmowy/")
                    && let Some(bliska) = self.bliska_notatka(&sc)?
                {
                    let stara_b = self.sk.wczytaj(&bliska)?;
                    let nowe_zdania = tekst::nowe_zdania(&stara_b, &tresc);
                    if nowe_zdania.is_empty() {
                        self.ink_raport("odrzucone", 1);
                        return Ok(format!("odrzucony (duplikat [[{bliska}]])"));
                    }
                    decyzja = "aktualizacja".to_owned();
                    cel = bliska;
                    dopisane = true;
                    tytul = stara_b.tytul.clone();
                    let typ_starej = stara_b.typ();
                    if TYPY.contains(&typ_starej.as_str()) {
                        typ = typ_starej;
                    }
                    let dawny = self.dawny(szkic, &stara_b);
                    let cudze = self.cudze_w_decyzji(&stara_b, szkic, &wynik);
                    let (ns, nt) = tekst::dopisz_zdania(&stara_b, &nowe_zdania, "", "", dawny, cudze, self.angielski);
                    streszczenie = ns;
                    tresc = nt;
                    powod = format!("prawie ten sam tytuł co istniejąca notatka, dopisane nowe zdania; {powod}")
                        .trim_end_matches([';', ' '])
                        .to_owned();
                }
                if decyzja == "nowa" {
                    nowa_sciezka = sc;
                }
            }
        }
        if decyzja == "nowa" {
            let sciezka_ref = nowa_sciezka.as_str();
            let linki = self.linki(&wynik, sciezka_ref, kandydaci, &[], &zakres)?;
            let mut fm = Map::new();
            fm.insert("typ".to_owned(), Value::String(typ.clone()));
            fm.insert(
                "tagi".to_owned(),
                Value::Array(tagi.iter().cloned().map(Value::String).collect()),
            );
            let dzis1 = dzis();
            let dzis2 = dzis();
            fm.insert("utworzono".to_owned(), Value::String(dzis1));
            fm.insert("zmieniono".to_owned(), Value::String(dzis2));
            fm.insert("status".to_owned(), Value::String("aktualna".to_owned()));
            fm.insert("zrodlo".to_owned(), Value::String(szkic.zrodlo.clone()));
            if !aliasy.is_empty() && (typ == "podmiot" || sciezka_ref.starts_with("user/")) {
                fm.insert(
                    "aliasy".to_owned(),
                    Value::Array(aliasy.iter().cloned().map(Value::String).collect()),
                );
            }
            if !szkic.agent.is_empty() {
                fm.insert("agent".to_owned(), Value::String(szkic.agent.clone()));
            }
            if !wazne_do.is_empty() {
                fm.insert("wazne_do".to_owned(), Value::String(wazne_do.clone()));
            }
            if sciezka_ref.starts_with(&format!("{KSIEGA}/")) {
                typ = "blad".to_owned();
                fm.insert("typ".to_owned(), Value::String("blad".to_owned()));
            }
            if typ == "blad" {
                fm.insert(
                    "sygnatury".to_owned(),
                    Value::Array(syg.iter().cloned().map(Value::String).collect()),
                );
                fm.insert("wystapienia".to_owned(), Value::from(1i64));
            }
            if !self.na_sucho {
                let tekst_notatki = tekst::tresc_notatki(&tytul, &streszczenie, &tresc, &linki, "");
                self.sk.zapisz_plik(sciezka_ref, &sklej(&fm, &tekst_notatki))?;
                self.zapisz_klucze(sciezka_ref, &wynik, true)?;
            }
            self.ink_raport("nowe", 1);
            self.dodaj_notatke(sciezka_ref);
            self._dotkniete += 1;
            return Ok(format!("nowa notatka [[{sciezka_ref}]] ({powod})"));
        }
        let stara = self.sk.wczytaj(&cel)?;
        if decyzja == "aktualizacja" && !dopisane {
            let scalone = self.scal_aktualizacje(&stara, szkic, &wynik, &streszczenie);
            if scalone.is_none() && szkic.typ != "blad" {
                self.ink_raport("odrzucone", 1);
                return Ok(format!("odrzucony (nic nowego ponad [[{cel}]])"));
            }
            tytul = stara.tytul.clone();
            match scalone {
                Some((ns, nt)) => {
                    streszczenie = ns;
                    tresc = nt;
                }
                None => {
                    streszczenie = stara.streszczenie.clone();
                    tresc = tekst::tresc_wlasciwa(&stara);
                }
            }
        }
        let mut fm = stara.fm.clone();
        fm.insert("zmieniono".to_owned(), Value::String(dzis()));
        let zrodlo_tekst = tekst::tekst_lub_pusty(fm.get("zrodlo"));
        let mut zrodla: Vec<String> = zrodlo_tekst
            .split(';')
            .map(|z| py_strip(z).to_owned())
            .filter(|z| !z.is_empty())
            .collect();
        if !zrodla.iter().any(|z| z == &szkic.zrodlo) {
            zrodla.push(szkic.zrodlo.clone());
        }
        fm.insert("zrodlo".to_owned(), Value::String(zrodla.join("; ")));
        let (zbior, znane) = self.sk.mapa();
        let mut stare_linki: Vec<String> = Vec::new();
        for (c, _e, auto) in &stara.linki {
            if !*auto {
                let rozw = self.sk.rozwiaz(c, Some(&znane), Some(&zbior))?;
                stare_linki.push(match rozw {
                    Some(r) if !r.is_empty() => r,
                    _ => c.clone(),
                });
            }
        }
        if decyzja == "aktualizacja" {
            let stara_typ = stara.typ();
            let nowy_typ = if typ != "rozmowa" || stara_typ == "rozmowa" {
                typ.clone()
            } else {
                stara_typ
            };
            fm.insert("typ".to_owned(), Value::String(nowy_typ));
            let status_sprzeczny = matches!(
                stara.fm.get("status"),
                Some(Value::String(s)) if s.as_str() == "sprzeczna"
            );
            if !status_sprzeczny
                || matches!(wynik.get("koryguje"), Some(Value::Bool(true)))
                || wynik.get("zastap").is_some_and(prawdziwa)
            {
                fm.insert("status".to_owned(), Value::String("aktualna".to_owned()));
            }
            if !tagi.is_empty() {
                let nowe_tag_val = if let Some(Value::Array(stare_tag)) = stara.fm.get("tagi") {
                    let mut polaczone: Vec<Value> = stare_tag.clone();
                    for t in &tagi {
                        let v = Value::String(t.clone());
                        if !polaczone.contains(&v) {
                            polaczone.push(v);
                        }
                    }
                    polaczone.truncate(10);
                    Value::Array(polaczone)
                } else {
                    Value::Array(tagi.iter().cloned().map(Value::String).collect())
                };
                fm.insert("tagi".to_owned(), nowe_tag_val);
            }
            if !aliasy.is_empty()
                && (matches!(fm.get("typ"), Some(Value::String(s)) if s.as_str() == "podmiot")
                    || cel.starts_with("user/"))
            {
                let mut polaczone: Vec<Value> = match stara.fm.get("aliasy") {
                    Some(Value::Array(a)) => a.clone(),
                    _ => Vec::new(),
                };
                for a in &aliasy {
                    let v = Value::String(a.clone());
                    if !polaczone.contains(&v) {
                        polaczone.push(v);
                    }
                }
                polaczone.truncate(8);
                fm.insert("aliasy".to_owned(), Value::Array(polaczone));
            }
            if !wazne_do.is_empty() {
                fm.insert("wazne_do".to_owned(), Value::String(wazne_do.clone()));
            }
            if matches!(fm.get("typ"), Some(Value::String(s)) if s.as_str() == "blad")
                || cel.starts_with(&format!("{KSIEGA}/"))
            {
                fm.insert("typ".to_owned(), Value::String("blad".to_owned()));
                let stare_syg = crate::zapisy::sygnatury(&stara.fm);
                if !syg.is_empty() || !stare_syg.is_empty() {
                    let mut polaczone: Vec<Value> = Vec::new();
                    for s in stare_syg.iter().chain(syg.iter()) {
                        let v = Value::String(s.clone());
                        if !polaczone.contains(&v) {
                            polaczone.push(v);
                        }
                    }
                    polaczone.truncate(crate::zapisy::MAX_SYGNATUR);
                    fm.insert("sygnatury".to_owned(), Value::Array(polaczone));
                }
                if szkic.typ == "blad" {
                    let wystapienia = tekst::wystapienia(&stara.fm).max(1) + 1;
                    fm.insert("wystapienia".to_owned(), Value::from(wystapienia));
                }
            }
            let linki = self.linki(&wynik, &cel, kandydaci, &stare_linki, &zakres)?;
            if !self.na_sucho {
                let tekst_notatki = tekst::tresc_notatki(&tytul, &streszczenie, &tresc, &linki, "");
                self.sk.zapisz_plik(&cel, &sklej(&fm, &tekst_notatki))?;
                self.zapisz_klucze(&cel, &wynik, false)?;
            }
            self.ink_raport("aktualizacje", 1);
            self.dodaj_notatke(&cel);
            self._dotkniete += 1;
            return Ok(format!("aktualizacja [[{cel}]] ({powod})"));
        }
        fm.insert("status".to_owned(), Value::String("sprzeczna".to_owned()));
        let streszczenie_norm = tekst::normalizuj_spacje(&streszczenie);
        let streszczenie_bez_kropki = streszczenie_norm.trim_end_matches('.');
        let dodatek = format!(
            "\n## {} ({})\n**{}:** {}.\n{}\n({}: {})\n",
            if self.angielski {
                "Contradiction"
            } else {
                "Sprzeczność"
            },
            dzis(),
            if self.angielski {
                "Another source says"
            } else {
                "Inne źródło twierdzi"
            },
            streszczenie_bez_kropki,
            tresc,
            if self.angielski { "source" } else { "źródło" },
            szkic.zrodlo
        );
        let body = match tekst::znajdz_powiazane(&stara.tresc) {
            Some(pos) => format!(
                "{}\n{}\n{}",
                stara.tresc[..pos].trim_end_matches('\n'),
                dodatek,
                &stara.tresc[pos..]
            ),
            None => format!("{}\n{}", stara.tresc.trim_end_matches('\n'), dodatek),
        };
        if !self.na_sucho {
            self.sk.zapisz_plik(&cel, &sklej(&fm, &body))?;
            self.zapisz_klucze(&cel, &wynik, false)?;
        }
        self.ink_raport("sprzeczne", 1);
        self.dodaj_notatke(&cel);
        self._dotkniete += 1;
        Ok(format!("sprzeczność w [[{cel}]] ({powod})"))
    }
}
