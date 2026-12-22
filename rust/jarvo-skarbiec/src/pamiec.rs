//! Lustro pamięci Hermesa (`synchronizuj_pamiec`, `odchudz_pamiec`, notatki i szkice) z `wiedza/wiedza.py`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, tekst_pythona};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki::WINDOWS;
use jarvo_rdzen::system;

use crate::skarbiec::{
    ARCHIWUM_PAMIECI, DATA_RE, HUB_AGENTA_RE, LIMITY_PAMIECI, NOTATKI_PAMIECI, NOTATKI_PAMIECI_AGENTA,
    PAMIEC_WOLNE_MIN, PAMIEC_WOLNE_PO, PLIKI_PAMIECI, PROFIL_TOZSAMOSCI, SEPARATOR_PAMIECI, STAN_PAMIECI, Skarbiec,
    TOZSAMOSC, ZAMEK_PAMIECI, dzis, folder_info, hub_folder, mtime_f64, nazwa_pliku, podziel, sklej,
    wartosc_str_or_empty, zawiera_sekret,
};

pub fn nazwa_pliku_pamieci(cel: &str) -> Result<&'static str, Blad> {
    PLIKI_PAMIECI.iter().find(|x| x.0 == cel).map(|x| x.1).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana pamięć `{cel}` (memory albo user)"),
        )
    })
}

pub fn plik_pamieci(profil: &Path, cel: &str) -> Result<PathBuf, Blad> {
    Ok(profil.join("memories").join(nazwa_pliku_pamieci(cel)?))
}

pub fn wpisy_z_pamieci(surowy: &str) -> Vec<String> {
    surowy
        .split(SEPARATOR_PAMIECI)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn czas_iso(mtime: f64) -> String {
    if mtime == 0.0 {
        return String::new();
    }
    use chrono::TimeZone;
    let sek = mtime.floor() as i64;
    match chrono::Local.timestamp_opt(sek, 0).single() {
        Some(dt) => dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        None => String::new(),
    }
}

pub fn czytaj_pamiec(plik: &Path) -> Result<Map<String, Value>, Blad> {
    let nazwa = plik.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let (dane, mtime) = match fs::read(plik) {
        Ok(d) => {
            let meta = fs::metadata(plik)
                .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nie czytam {nazwa}: {e}")))?;
            (d, mtime_f64(&meta))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), 0.0),
        Err(e) => {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("nie czytam {nazwa}: {e}")));
        }
    };
    let bez_bom = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(dane.as_slice());
    let surowy = match std::str::from_utf8(bez_bom) {
        Ok(s) => przenosne::nowe_linie(s).into_owned(),
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("{nazwa} nie jest poprawnym UTF-8 (Hermes też go nie zapisze)"),
            ));
        }
    };
    let mut wpisy: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for w in wpisy_z_pamieci(&surowy) {
        if widziane.insert(w.clone()) {
            wpisy.push(w);
        }
    }
    let wersja = jarvo_rdzen::fundament::skrot::sha256_hex(&dane);
    let uzyte = wpisy.join(SEPARATOR_PAMIECI).chars().count() as i64;
    let mut m = Map::new();
    m.insert(
        "wpisy".to_owned(),
        Value::Array(wpisy.into_iter().map(Value::String).collect()),
    );
    m.insert("wersja".to_owned(), Value::String(wersja));
    m.insert("uzyte".to_owned(), Value::from(uzyte));
    m.insert("zmieniono".to_owned(), Value::String(czas_iso(mtime)));
    Ok(m)
}

pub fn skrot_wpisu(w: &str) -> String {
    jarvo_rdzen::fundament::skrot::sha256_hex(w.as_bytes())
}

pub fn formatuj_wpis_listy(w: &str) -> String {
    let w = w.replace("\r\n", "\n").replace('\r', "\n");
    w.replace('\n', "\n  ")
}

pub fn obecne_wpisy_listy(plik: &Path, etykieta: &str) -> HashSet<String> {
    let Ok(dane) = fs::read(plik) else {
        return HashSet::new();
    };
    let tekst = String::from_utf8_lossy(&dane);
    let znormalizowany = przenosne::nowe_linie(&tekst).into_owned();
    let mut bloki: Vec<String> = Vec::new();
    let mut w_bloku = false;
    for linia in znormalizowany.lines() {
        if linia.starts_with("- ") {
            bloki.push(linia.to_owned());
            w_bloku = true;
        } else if w_bloku && linia.starts_with("  ") {
            if let Some(last) = bloki.last_mut() {
                last.push('\n');
                last.push_str(linia);
            }
        } else {
            w_bloku = false;
        }
    }
    let wzor = regex::Regex::new(r"(?s)^- \d{4}-\d{2}-\d{2} · ([^:\n]+): (.*)$").expect("PUNKT_LISTY_RE");
    let mut obecne = HashSet::new();
    for blok in bloki {
        if let Some(c) = wzor.captures(&blok)
            && c.get(1).map_or("", |m| m.as_str()) == etykieta
            && let Some(t) = c.get(2)
        {
            obecne.insert(t.as_str().to_owned());
        }
    }
    obecne
}

pub fn progi_pamieci(limit: i64) -> (i64, i64) {
    let pelna = limit - ((0.15 * limit as f64) as i64).min(PAMIEC_WOLNE_MIN);
    let po = limit - ((0.35 * limit as f64) as i64).min(PAMIEC_WOLNE_PO);
    (pelna, po)
}

pub fn limity_z_configu(profil: &Path) -> Option<HashMap<String, i64>> {
    let tekst = fs::read_to_string(profil.join("config.yaml")).ok()?;
    let mut out: HashMap<String, i64> = HashMap::new();
    let linie: Vec<&str> = tekst.lines().collect();
    let mut i = 0usize;
    while i < linie.len() {
        let linia = linie[i];
        if let Some(wart) = linia.strip_prefix("memory:") {
            let reszta = wart.split('#').next().unwrap_or("").trim();
            if reszta.starts_with('{') && reszta.ends_with('}') {
                for czesc in reszta[1..reszta.len() - 1].split(',') {
                    if let Some((k, v)) = czesc.split_once(':')
                        && let Some(n) = parsuj_limit(v)
                    {
                        match k.trim() {
                            "memory_char_limit" => {
                                out.insert("memory".to_owned(), n);
                            }
                            "user_char_limit" => {
                                out.insert("user".to_owned(), n);
                            }
                            _ => {}
                        }
                    }
                }
            }
            i += 1;
            while i < linie.len() {
                let l = linie[i];
                if !l.trim().is_empty() && !matches!(l.chars().next(), Some(' ' | '\t')) {
                    break;
                }
                if let Some((k, v)) = l.trim().split_once(':')
                    && let Some(n) = parsuj_limit(v)
                {
                    match k.trim() {
                        "memory_char_limit" => {
                            out.insert("memory".to_owned(), n);
                        }
                        "user_char_limit" => {
                            out.insert("user".to_owned(), n);
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    Some(out)
}

fn parsuj_limit(v: &str) -> Option<i64> {
    let v = v.split('#').next().unwrap_or("").trim();
    let v = v.trim_matches(|c| c == '\'' || c == '"');
    let n = v.parse::<i64>().ok()?;
    if n > 0 { Some(n) } else { None }
}

pub fn limity_pamieci(profil: &Path) -> (i64, i64) {
    let mut out = LIMITY_PAMIECI;
    if let Some(odczytane) = limity_z_configu(profil) {
        if let Some(v) = odczytane.get("memory") {
            out.0 = *v;
        }
        if let Some(v) = odczytane.get("user") {
            out.1 = *v;
        }
    }
    out
}

fn meta_agentow(stan: &Path) -> Result<Map<String, Value>, Blad> {
    let plik = stan.join("wiedza-agenci.json");
    let tekst = match fs::read_to_string(&plik) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let Value::Object(mapa) = dane else {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    };
    if !mapa.values().all(Value::is_object) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    }
    Ok(mapa)
}

pub fn nazwy_agenta(agent: &str, meta: Option<&Map<String, Value>>) -> (String, String, String) {
    let m = meta;
    let mut hub = m.and_then(|m| m.get("hub")).map(wartosc_z).unwrap_or_default();
    if !HUB_AGENTA_RE.is_match(&hub) || hub.split('/').nth(1) != Some(agent) {
        let krotka = nazwa_pliku(agent.strip_prefix("jarvo-").unwrap_or(agent)).replace(' ', "-");
        hub = format!("agenci/{agent}/_hub-{krotka}");
    }
    let k = hub.rsplit_once("/_hub-").map_or(hub.as_str(), |(_, k)| k).to_owned();
    let s = m
        .and_then(|m| m.get("short"))
        .filter(|v| jarvo_rdzen::fundament::json::prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| {
            let mut znaki = k.chars();
            match znaki.next() {
                Some(pierwszy) => {
                    let mut out = String::new();
                    out.extend(pierwszy.to_uppercase());
                    out.push_str(&znaki.as_str().to_lowercase());
                    out
                }
                None => String::new(),
            }
        });
    (hub, k, s)
}

fn wartosc_z(v: &Value) -> String {
    if jarvo_rdzen::fundament::json::prawdziwa(v) {
        tekst_pythona(v)
    } else {
        String::new()
    }
}

pub fn notatka_pamieci(
    agent: &str,
    cel: &str,
    meta: Option<&Map<String, Value>>,
) -> Result<(String, String, String, String), Blad> {
    if agent == PROFIL_TOZSAMOSCI {
        let wpis = NOTATKI_PAMIECI.iter().find(|x| x.0 == cel).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznana pamięć `{cel}` (memory albo user)"),
            )
        })?;
        let hub = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
        return Ok((
            wpis.1.to_owned(),
            wpis.2.to_owned(),
            wpis.3.to_owned(),
            format!("[[{TOZSAMOSC}/{hub}|Jarvo]]"),
        ));
    }
    let wpis = NOTATKI_PAMIECI_AGENTA.iter().find(|x| x.0 == cel).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana pamięć `{cel}` (memory albo user)"),
        )
    })?;
    let (hub, k, s) = nazwy_agenta(agent, meta);
    let katalog = hub.rsplit_once('/').map_or("", |(a, _)| a);
    let rel = format!("{katalog}/{}", wpis.1.replace("{k}", &k));
    Ok((
        rel,
        wpis.2.replace("{s}", &s),
        wpis.3.replace("{s}", &s),
        format!("[[{hub}|{s}]]"),
    ))
}

pub fn liczba(n: usize, jeden: &str, kilka: &str, wiele: &str) -> String {
    let forma = if n == 1 {
        jeden
    } else if matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
        kilka
    } else {
        wiele
    };
    format!("{n} {forma}")
}

pub fn hub_frontmatter(typ: &str, zrodlo: &str) -> Map<String, Value> {
    let mut fm = Map::new();
    fm.insert("typ".to_owned(), Value::String(typ.to_owned()));
    fm.insert("tagi".to_owned(), Value::Array(vec![Value::String("hub".to_owned())]));
    fm.insert("utworzono".to_owned(), Value::String(dzis()));
    fm.insert("zmieniono".to_owned(), Value::String(dzis()));
    fm.insert("status".to_owned(), Value::String("aktualna".to_owned()));
    fm.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    fm
}

pub fn zapewnij_hub(sk: &Skarbiec, folder: &str) -> Result<bool, Blad> {
    let Some((hub, tytul)) = hub_folder(folder) else {
        return Ok(false);
    };
    let rel = if folder.is_empty() {
        hub.to_owned()
    } else {
        format!("{folder}/{hub}")
    };
    if sk.istnieje(&rel)? {
        return Ok(false);
    }
    let opis = folder_info(folder)
        .map(|f| f.opis)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| folder_info("").map(|f| f.opis).unwrap_or(""));
    let mut body = format!("# {tytul}\n\n**{opis}**\n\n## Powiązane\n");
    if !folder.is_empty() {
        body.push_str("- hub: [[_hub-skarbiec|Skarbiec wiedzy]]\n");
    }
    sk.zapisz_plik(&rel, &sklej(&hub_frontmatter("hub", "wiedza.py zasiej"), &body))?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub fn zapisz_tozsamosc(
    sk: &Skarbiec,
    rel: &str,
    body: &str,
    zmieniono: &str,
    plik: &str,
    edycja: &str,
    pamiec: &str,
    sekcje: bool,
    profil: &str,
) -> Result<bool, Blad> {
    let zmieniono = if DATA_RE.is_match(zmieniono) {
        zmieniono.to_owned()
    } else {
        dzis()
    };
    let stary = if sk.istnieje(rel)? {
        let p = sk.plik(rel)?;
        crate::skarbiec::czytaj_tekst_zastepczo(&p)?
    } else {
        String::new()
    };
    let stare_fm = if stary.is_empty() {
        Map::new()
    } else {
        podziel(&stary).0
    };
    let utworzono = wartosc_str_or_empty(&stare_fm, "utworzono");
    let dzisiaj = dzis();
    let utworzono = if DATA_RE.is_match(&utworzono) {
        utworzono
    } else if zmieniono < dzisiaj {
        zmieniono.clone()
    } else {
        dzisiaj
    };
    let mut fm = Map::new();
    fm.insert("typ".to_owned(), Value::String("tozsamosc".to_owned()));
    fm.insert(
        "tagi".to_owned(),
        Value::Array(vec![Value::String("tozsamosc".to_owned())]),
    );
    fm.insert("utworzono".to_owned(), Value::String(utworzono));
    fm.insert("zmieniono".to_owned(), Value::String(zmieniono));
    fm.insert("status".to_owned(), Value::String("aktualna".to_owned()));
    fm.insert("zrodlo".to_owned(), Value::String("wiedza.py zasiej".to_owned()));
    fm.insert("plik".to_owned(), Value::String(plik.to_owned()));
    fm.insert("edycja".to_owned(), Value::String(edycja.to_owned()));
    if !pamiec.is_empty() {
        fm.insert("pamiec".to_owned(), Value::String(pamiec.to_owned()));
    }
    if !profil.is_empty() {
        fm.insert("profil".to_owned(), Value::String(profil.to_owned()));
    }
    if sekcje {
        fm.insert("sekcje".to_owned(), Value::Bool(true));
    }
    let tekst = sklej(&fm, body);
    if tekst == stary {
        return Ok(false);
    }
    zapewnij_hub(sk, TOZSAMOSC)?;
    sk.zapisz_plik(rel, &tekst)?;
    Ok(true)
}

pub fn zapisz_notatke_pamieci(
    sk: &Skarbiec,
    profil: &Path,
    cel: &str,
    p: Option<&Map<String, Value>>,
    agent: &str,
    meta: Option<&Map<String, Value>>,
) -> Result<bool, Blad> {
    let (rel, tytul, opis, hub) = notatka_pamieci(agent, cel, meta)?;
    let kto = if agent == PROFIL_TOZSAMOSCI {
        "Jarvo".to_owned()
    } else {
        nazwy_agenta(agent, meta).2
    };
    let p_owned = if p.is_none() {
        Some(czytaj_pamiec(&plik_pamieci(profil, cel)?)?)
    } else {
        None
    };
    let p = p.or(p_owned.as_ref()).expect("pamięć");
    let limity = limity_pamieci(profil);
    let limit = if cel == "memory" { limity.0 } else { limity.1 };
    let nazwa_pliku_mem = nazwa_pliku_pamieci(cel)?;
    let nazwa_profilu = profil.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let plik_rel = format!("profiles/{nazwa_profilu}/memories/{nazwa_pliku_mem}");
    let wpisy: Vec<String> = p
        .get("wpisy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                })
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    let wpisy: Vec<String> = wpisy
        .into_iter()
        .map(|w| {
            if zawiera_sekret(&w).is_some() {
                "(wpis z sekretem: pominięty w skarbcu)".to_owned()
            } else {
                w
            }
        })
        .collect();
    let lista = if wpisy.is_empty() {
        "_Pusto._".to_owned()
    } else {
        wpisy
            .iter()
            .map(|w| format!("- {}", w.replace('\n', "\n  ")))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let uzyte = p.get("uzyte").and_then(Value::as_i64).unwrap_or(0);
    let zmieniono = p
        .get("zmieniono")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(10)
        .collect::<String>();
    let mut body = format!(
        "# {tytul}\n\n**{opis} (`{plik_rel}`): {}, {uzyte} z {limit} znaków. {kto} czyta je na starcie każdej rozmowy; zmiana w Mózgu (Zmień) działa od następnej rozmowy.**\n\n## Wpisy\n{lista}\n\n## Powiązane\n- hub: {hub}\n",
        liczba(wpisy.len(), "wpis", "wpisy", "wpisów")
    );
    if cel == "user" && agent == PROFIL_TOZSAMOSCI {
        let hub_user = hub_folder("user").map(|(h, _)| h).unwrap_or("_hub-ty");
        body.push_str(&format!("- [[user/{hub_user}|Ty]]\n"));
    }
    let profil_fm = if agent == PROFIL_TOZSAMOSCI { "" } else { agent };
    zapisz_tozsamosc(sk, &rel, &body, &zmieniono, &plik_rel, "pamiec", cel, false, profil_fm)
}

pub fn dopisz_szkic_pamieci(
    sk: &Skarbiec,
    agent: &str,
    cel: &str,
    wpisy: &[String],
    marka: &str,
) -> Result<String, Blad> {
    let rel = format!("skrzynka/pamiec-{agent}{}", if cel == "user" { "-user" } else { "" });
    let plik = sk.plik(&rel)?;
    let mut obecne = if plik.exists() {
        obecne_wpisy_listy(&plik, &format!("add {cel}"))
    } else {
        HashSet::new()
    };
    let mut do_dopisania: Vec<String> = Vec::new();
    for w in wpisy {
        let sf = formatuj_wpis_listy(w);
        if obecne.insert(sf.clone()) {
            do_dopisania.push(sf);
        }
    }
    if do_dopisania.is_empty() {
        return Ok(rel);
    }
    if !sk.istnieje(&rel)? {
        let tytul = format!(
            "Pamięć agenta {agent}{}: wpisy",
            if cel == "user" { " o właścicielu" } else { "" }
        );
        let nazwa_pliku = nazwa_pliku_pamieci(cel)?;
        let mut fm = Map::new();
        fm.insert("szkic".to_owned(), Value::Bool(true));
        fm.insert("typ".to_owned(), Value::String("fakt".to_owned()));
        fm.insert("tytul".to_owned(), Value::String(tytul.clone()));
        fm.insert("agent".to_owned(), Value::String(agent.to_owned()));
        fm.insert(
            "zrodlo".to_owned(),
            Value::String(format!("pamięć (memory) agenta {agent}, {nazwa_pliku}")),
        );
        fm.insert("utworzono".to_owned(), Value::String(dzis()));
        fm.insert("skad".to_owned(), Value::String("lustro memory".to_owned()));
        fm.insert(
            "tagi".to_owned(),
            Value::Array(vec![Value::String("pamiec".to_owned())]),
        );
        fm.insert("linki".to_owned(), Value::Array(Vec::new()));
        fm.insert("pamiec".to_owned(), Value::String(cel.to_owned()));
        if !marka.is_empty() {
            fm.insert("marka".to_owned(), Value::String(marka.to_owned()));
        }
        let body = format!(
            "# {tytul}\n\nWpisy `memory` ({nazwa_pliku}) w kolejności zapisu; kompilacja robi z nich notatki.\n"
        );
        sk.zapisz_plik(&rel, &sklej(&fm, &body))?;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&plik)
        .map_err(|e| Blad::systemu(e, &plik))?;
    for sf in do_dopisania {
        let linia = format!("- {} · add {cel}: {sf}\n", dzis());
        f.write_all(linia.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
    }
    drop(f);
    crate::skarbiec::ustaw_czas_proby(&plik);
    Ok(rel)
}

pub fn zapisz_jak_hermes(plik: &Path, tresc: &str) -> Result<(), Blad> {
    let cel = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.to_path_buf());
    let tresc = if WINDOWS {
        tresc.replace('\n', "\r\n")
    } else {
        tresc.to_owned()
    };
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 20)?;
    crate::skarbiec::ustaw_czas_proby(&cel);
    Ok(())
}

#[derive(Debug)]
pub struct ZamekPamieci {
    #[cfg(unix)]
    _plik: fs::File,
    #[cfg(not(unix))]
    _blokada: przenosne::Blokada,
}

pub fn zamek_pamieci(plik: &Path, czekaj_s: f64, wymagaj: bool) -> Option<ZamekPamieci> {
    let lock = plik.with_file_name(format!(
        "{}.lock",
        plik.file_name().and_then(|n| n.to_str()).unwrap_or("")
    ));
    if let Some(parent) = lock.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::io::{AsRawFd, FromRawFd};
        let c = std::ffi::CString::new(lock.as_os_str().as_bytes()).ok()?;
        // SAFETY: ścieżka zakończona zerem; O_NOFOLLOW jak w zamek_pamieci Hermesa.
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW,
                0o600 as libc::mode_t,
            )
        };
        if fd < 0 {
            return None;
        }
        // SAFETY: fchmod na otwartym deskryptorze.
        let _ = unsafe { libc::fchmod(fd, 0o600 as libc::mode_t) };
        // SAFETY: fd z udanego open, przejmowany przez File.
        let file = unsafe { fs::File::from_raw_fd(fd) };
        loop {
            // SAFETY: deskryptor otwartego pliku.
            let wynik = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if wynik == 0 {
                return Some(ZamekPamieci { _plik: file });
            }
            let err = std::io::Error::last_os_error();
            let zajety = err
                .raw_os_error()
                .is_some_and(|k| k == libc::EWOULDBLOCK || k == libc::EAGAIN);
            if !zajety {
                return if wymagaj {
                    None
                } else {
                    Some(ZamekPamieci { _plik: file })
                };
            }
            if Instant::now() >= koniec {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = wymagaj;
        let zamek = przenosne::Zamek::new(&lock, false);
        loop {
            match zamek.zajmij(&mut || Ok::<(), std::io::Error>(())) {
                Ok(b) => return Some(ZamekPamieci { _blokada: b }),
                Err(e) if przenosne::zajety(&e) => {
                    if Instant::now() >= koniec {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return None,
            }
        }
    }
}

#[derive(Debug)]
pub enum ZamekPliku {
    Wziety(Option<przenosne::Blokada>),
    Zajety,
}

pub fn zamek_pliku(p: &Path, czekaj_s: f64) -> Result<ZamekPliku, Blad> {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
    }
    let zamek = przenosne::Zamek::new(p, false);
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    loop {
        match zamek.zajmij(&mut || Ok::<(), std::io::Error>(())) {
            Ok(b) => return Ok(ZamekPliku::Wziety(Some(b))),
            Err(e) if przenosne::zajety(&e) => {
                if Instant::now() >= koniec {
                    return Ok(ZamekPliku::Zajety);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Ok(ZamekPliku::Wziety(None)),
        }
    }
}

/// Wnętrze `odchudz_pamiec` z wstrzykiwanym `os.fsync` i zapisem `_zapisz_jak_hermes` (testy kolejności i awarii).
fn odchudz_pamiec_z(
    profil: &Path,
    cel: &str,
    w_skarbcu: &[String],
    fsync: &mut dyn FnMut(&fs::File) -> std::io::Result<()>,
    zapisz: &mut dyn FnMut(&Path, &str) -> Result<(), Blad>,
) -> (Vec<String>, Option<Map<String, Value>>, bool) {
    let limity = match limity_z_configu(profil) {
        Some(l) => l,
        None => return (Vec::new(), None, false),
    };
    let Some(&limit) = limity.get(cel) else {
        return (Vec::new(), None, false);
    };
    let Ok(plik) = plik_pamieci(profil, cel) else {
        return (Vec::new(), None, true);
    };
    let Some(_zamek) = zamek_pamieci(&plik, 2.0, true) else {
        return (Vec::new(), None, true);
    };
    let Ok(p) = czytaj_pamiec(&plik) else {
        return (Vec::new(), None, true);
    };
    let wpisy: Vec<String> = p
        .get("wpisy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                })
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    let znane: HashSet<String> = w_skarbcu.iter().cloned().collect();
    let (pelna, po) = progi_pamieci(limit);
    let mut uzyte = wpisy.join(SEPARATOR_PAMIECI).chars().count() as i64;
    if uzyte <= pelna {
        return (Vec::new(), None, false);
    }
    let mozg = plik.with_extension("mozg.json");
    let zapis: Vec<String> = match fs::read_to_string(&mozg) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Array(a)) => {
                let wzor = regex::Regex::new(r"^[0-9a-f]{64}$").expect("SHA256_RE");
                let mut mut_wynik: Vec<String> = Vec::new();
                for x in a {
                    match x {
                        Value::String(s) if wzor.is_match(&s) => mut_wynik.push(s),
                        _ => return (Vec::new(), None, true),
                    }
                }
                mut_wynik
            }
            _ => return (Vec::new(), None, true),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return (Vec::new(), None, true),
    };
    let chronione: HashSet<String> = zapis.into_iter().collect();
    let mut zostaja = wpisy.clone();
    let mut zdjete: Vec<String> = Vec::new();
    for w in &wpisy[..wpisy.len().saturating_sub(1)] {
        if uzyte <= po {
            break;
        }
        let skrot = skrot_wpisu(w);
        if znane.contains(w)
            && (chronione.is_empty() || !chronione.contains(&skrot))
            && zawiera_sekret(w).is_none()
            && let Some(pos) = zostaja.iter().position(|x| x == w)
        {
            zostaja.remove(pos);
            uzyte -= w.chars().count() as i64 + SEPARATOR_PAMIECI.chars().count() as i64;
            zdjete.push(w.clone());
        }
    }
    if zdjete.is_empty() {
        return (Vec::new(), None, false);
    }
    let archiwum = profil.join(ARCHIWUM_PAMIECI);
    let mut obecne = if archiwum.exists() {
        obecne_wpisy_listy(&archiwum, cel)
    } else {
        HashSet::new()
    };
    let mut do_dopisania: Vec<String> = Vec::new();
    for w in &zdjete {
        let sf = formatuj_wpis_listy(w);
        if obecne.insert(sf.clone()) {
            do_dopisania.push(sf);
        }
    }
    if !do_dopisania.is_empty() {
        let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&archiwum) else {
            return (Vec::new(), None, true);
        };
        for sf in do_dopisania {
            let linia = format!("- {} · {cel}: {sf}\n", dzis());
            if f.write_all(linia.as_bytes()).is_err() {
                return (Vec::new(), None, true);
            }
        }
        if f.flush().is_err() || fsync(&f).is_err() {
            return (Vec::new(), None, true);
        }
    }
    if zapisz(&plik, &zostaja.join(SEPARATOR_PAMIECI)).is_err() {
        return (Vec::new(), None, true);
    }
    match czytaj_pamiec(&plik) {
        Ok(po_map) => (zdjete, Some(po_map), false),
        Err(_) => (Vec::new(), None, true),
    }
}

pub fn odchudz_pamiec(
    profil: &Path,
    cel: &str,
    w_skarbcu: &[String],
) -> (Vec<String>, Option<Map<String, Value>>, bool) {
    let mut fsync = |f: &fs::File| f.sync_all();
    let mut zapisz = |p: &Path, t: &str| zapisz_jak_hermes(p, t);
    odchudz_pamiec_z(profil, cel, w_skarbcu, &mut fsync, &mut zapisz)
}

fn dodaj_do_listy(mapa: &mut Map<String, Value>, klucz: &str, wartosc: Value) {
    if let Some(Value::Array(a)) = mapa.get_mut(klucz) {
        a.push(wartosc);
    }
}

fn dodaj_liczbe(mapa: &mut Map<String, Value>, klucz: &str, ile: i64) {
    let stara = mapa.get(klucz).and_then(Value::as_i64).unwrap_or(0);
    mapa.insert(klucz.to_owned(), Value::from(stara + ile));
}

fn lista_ma(mapa: &Map<String, Value>, klucz: &str, szukany: &str) -> bool {
    mapa.get(klucz)
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(szukany)))
}

fn synchronizuj_pamiec_z(
    sk: &Skarbiec,
    profil: &Path,
    agent: &str,
    marka: &str,
    fsync: &mut dyn FnMut(&fs::File) -> std::io::Result<()>,
    zapisz: &mut dyn FnMut(&Path, &str) -> Result<(), Blad>,
) -> Result<Map<String, Value>, Blad> {
    let mut wynik = Map::new();
    wynik.insert("zmienione".to_owned(), Value::Array(Vec::new()));
    wynik.insert("wpisow".to_owned(), Value::from(0i64));
    wynik.insert("notatki".to_owned(), Value::Array(Vec::new()));
    if !(profil.join("memories").is_dir()) || agent.is_empty() {
        return Ok(wynik);
    }
    let zamek = zamek_pliku(&sk.stan.join(ZAMEK_PAMIECI), 5.0)?;
    let _zamek = match zamek {
        ZamekPliku::Wziety(b) => b,
        ZamekPliku::Zajety => {
            wynik.insert("zajete".to_owned(), Value::Bool(true));
            return Ok(wynik);
        }
    };
    let plik_stanu = sk.stan.join(STAN_PAMIECI);
    let mut stan: Map<String, Value> = match fs::read_to_string(&plik_stanu) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut zapisz_stan = false;
    for a_stan in stan.values_mut() {
        if let Value::Object(ma) = a_stan {
            for c_stan in ma.values_mut() {
                if let Value::Object(mc) = c_stan
                    && mc.contains_key("wpisy")
                {
                    let surowe = mc.remove("wpisy");
                    if !mc.contains_key("skroty") {
                        let skroty: Vec<Value> = match surowe {
                            Some(Value::Array(a)) => a
                                .iter()
                                .filter_map(|v| v.as_str().map(|s| Value::String(skrot_wpisu(s))))
                                .collect(),
                            _ => Vec::new(),
                        };
                        mc.insert("skroty".to_owned(), Value::Array(skroty));
                    }
                    zapisz_stan = true;
                }
            }
        }
    }
    if !matches!(stan.get(agent), Some(Value::Object(_))) {
        stan.insert(agent.to_owned(), Value::Object(Map::new()));
    }
    let meta_map = if agent == PROFIL_TOZSAMOSCI {
        Map::new()
    } else {
        meta_agentow(&sk.stan)?
    };
    let meta = if agent == PROFIL_TOZSAMOSCI {
        None
    } else {
        meta_map.get(agent).and_then(Value::as_object)
    };
    {
        let moj = stan
            .get_mut(agent)
            .and_then(Value::as_object_mut)
            .expect("obiekt pamięci agenta");
        for (cel, _) in PLIKI_PAMIECI.iter().copied() {
            let Ok(poczatek) = czytaj_pamiec(&plik_pamieci(profil, cel)?) else {
                continue;
            };
            let mut p = poczatek;
            let stary = moj.get(cel).and_then(Value::as_object);
            let p_wersja = p.get("wersja").and_then(Value::as_str).unwrap_or("").to_owned();
            let stara_wersja = stary
                .and_then(|s| s.get("wersja"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if stara_wersja.as_deref() != Some(p_wersja.as_str()) {
                let znane: HashSet<String> = stary
                    .and_then(|s| s.get("skroty"))
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect::<HashSet<String>>()
                    })
                    .unwrap_or_default();
                let wpisy_p: Vec<String> = p
                    .get("wpisy")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default();
                let nowe: Vec<String> = wpisy_p
                    .iter()
                    .filter(|w| !znane.contains(&skrot_wpisu(w.as_str())) && zawiera_sekret(w.as_str()).is_none())
                    .cloned()
                    .collect();
                if !nowe.is_empty() {
                    dopisz_szkic_pamieci(sk, agent, cel, &nowe, marka)?;
                    dodaj_liczbe(&mut wynik, "wpisow", nowe.len() as i64);
                }
                dodaj_do_listy(&mut wynik, "zmienione", Value::String(cel.to_owned()));
                let skroty: Vec<Value> = wpisy_p.iter().map(|w| Value::String(skrot_wpisu(w.as_str()))).collect();
                let mut wpis = Map::new();
                wpis.insert("wersja".to_owned(), Value::String(p_wersja.clone()));
                wpis.insert("skroty".to_owned(), Value::Array(skroty));
                moj.insert(cel.to_owned(), Value::Object(wpis));
            }
            let limity_cfg = limity_z_configu(profil);
            let limit_cfg = limity_cfg.as_ref().and_then(|m| m.get(cel).copied());
            let uzyte = p.get("uzyte").and_then(Value::as_i64).unwrap_or(0);
            if let Some(limit_cfg) = limit_cfg
                && uzyte > progi_pamieci(limit_cfg).0
            {
                let wpisy_p: Vec<String> = p
                    .get("wpisy")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default();
                let znane_przed: HashSet<String> = wpisy_p.iter().map(|w| skrot_wpisu(w.as_str())).collect();
                let (zdjete, po, nieudane) = odchudz_pamiec_z(profil, cel, &wpisy_p, &mut *fsync, &mut *zapisz);
                if nieudane {
                    wynik.insert("ponow".to_owned(), Value::Bool(true));
                } else if !zdjete.is_empty()
                    && let Some(po) = po
                {
                    let po_wpisy: Vec<String> = po
                        .get("wpisy")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect::<Vec<String>>()
                        })
                        .unwrap_or_default();
                    let dodatkowe: Vec<String> = po_wpisy
                        .iter()
                        .filter(|w| {
                            !znane_przed.contains(&skrot_wpisu(w.as_str())) && zawiera_sekret(w.as_str()).is_none()
                        })
                        .cloned()
                        .collect();
                    if !dodatkowe.is_empty() {
                        dopisz_szkic_pamieci(sk, agent, cel, &dodatkowe, marka)?;
                        dodaj_liczbe(&mut wynik, "wpisow", dodatkowe.len() as i64);
                    }
                    let po_wersja = po.get("wersja").and_then(Value::as_str).unwrap_or("").to_owned();
                    let skroty: Vec<Value> = po_wpisy
                        .iter()
                        .map(|w| Value::String(skrot_wpisu(w.as_str())))
                        .collect();
                    let mut wpis = Map::new();
                    wpis.insert("wersja".to_owned(), Value::String(po_wersja));
                    wpis.insert("skroty".to_owned(), Value::Array(skroty));
                    moj.insert(cel.to_owned(), Value::Object(wpis));
                    dodaj_liczbe(&mut wynik, "archiwum", zdjete.len() as i64);
                    if !lista_ma(&wynik, "zmienione", cel) {
                        dodaj_do_listy(&mut wynik, "zmienione", Value::String(cel.to_owned()));
                    }
                    p = po;
                }
            }
            if zapisz_notatke_pamieci(sk, profil, cel, Some(&p), agent, meta)? {
                let (rel, _, _, _) = notatka_pamieci(agent, cel, meta)?;
                dodaj_do_listy(&mut wynik, "notatki", Value::String(rel));
            }
        }
    }
    let zmienione_puste = wynik
        .get("zmienione")
        .and_then(Value::as_array)
        .is_some_and(|a| a.is_empty());
    if !zmienione_puste || zapisz_stan {
        let tresc = format!("{}\n", dumps(&Value::Object(stan), false, false, Some(1)));
        przenosne::zapisz_tekst(&plik_stanu, &tresc, None)?;
    }
    Ok(wynik)
}

pub fn synchronizuj_pamiec(sk: &Skarbiec, profil: &Path, agent: &str, marka: &str) -> Result<Map<String, Value>, Blad> {
    let mut fsync = |f: &fs::File| f.sync_all();
    let mut zapisz = |p: &Path, t: &str| zapisz_jak_hermes(p, t);
    synchronizuj_pamiec_z(sk, profil, agent, marka, &mut fsync, &mut zapisz)
}

#[cfg(test)]
#[path = "pamiec_testy.rs"]
mod pamiec_testy;
