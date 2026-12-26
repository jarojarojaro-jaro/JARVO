//! Zasiew skarbca wiedzy (`wiedza/wiedza.py` `zasiej` i powiązane funkcje z commita c69cbc2b,
//! bez zmian do 15860eb5: linie 2337–2391, 2496–2610, 3151–3356 i 3678–3865).

use crate::panel::ZASIANE_BLEDY;
use jarvo_fundament::wspolne::{NOTATKI_TOZSAMOSCI, NOTATKI_TOZSAMOSCI_AGENTA};
use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_build::mapa;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_logika_panelu::hq_wzmianki::kapitalizuj;

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::pamiec::{hub_frontmatter, synchronizuj_pamiec, zapewnij_hub, zapisz_tozsamosc};
use jarvo_skarbiec::skarbiec::{
    DATA_RE, FOLDERY_SKARBCA, HUB_AGENTA_RE, KOLEJNOSC_TOZSAMOSCI, KSIEGA, LUSTRO_REPO, PROFIL_TOZSAMOSCI, SKILLE,
    Skarbiec, TOZSAMOSC, as_posix, czytaj_tekst_zastepczo, dzis, hub_folder, nazwa_pliku, podziel, sklej, zastap_blok,
};

use crate::szukanie::sprawdz_marke_wartosc;

const FOLDERY_DODATKOWE: [&str; 7] = [
    "zrodla/rozmowy",
    "zrodla/karty",
    "zrodla/pliki",
    LUSTRO_REPO,
    "skrzynka/zrobione",
    "inspiracje/strony",
    "orzeczenia/marki",
];
const LUSTRO_KATALOGI: [&str; 3] = ["profiles", "shared", "vendor"];
pub(crate) const MAPA_NOTATKA: &str = "jarvo/jak działa jarvo";

static TYTUL_HUB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(# .+\n\n)\*\*(.+)\*\*$").expect("TYTUL_HUB_RE"));
pub(crate) static NAGLOWEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,5}) ").expect("NAGLOWEK_RE"));

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn lustro(rel_repo: &str) -> String {
    let bez = rel_repo.strip_suffix(".md").unwrap_or(rel_repo);
    format!("{LUSTRO_REPO}/{bez}")
}

pub(crate) fn hub_marki(marka: &str) -> String {
    format!("brands/{marka}/_hub-{marka}")
}

fn podstaw_szablon(szablon: &str, s: &str, plik: &str) -> String {
    let mut out = String::with_capacity(szablon.len());
    let mut reszta = szablon;
    while let Some(i) = reszta.find('{') {
        out.push_str(&reszta[..i]);
        let po = &reszta[i..];
        if let Some(dalsza) = po.strip_prefix("{s}") {
            out.push_str(s);
            reszta = dalsza;
        } else if let Some(dalsza) = po.strip_prefix("{plik}") {
            out.push_str(plik);
            reszta = dalsza;
        } else {
            out.push('{');
            reszta = &po[1..];
        }
    }
    out.push_str(reszta);
    out
}

/// Agenci z `fleet.json`: wpisy, które są słownikami.
fn agenci_floty(fleet: Option<&Map<String, Value>>) -> Vec<&Map<String, Value>> {
    fleet.map(|f| obiekty(f, "agents")).unwrap_or_default()
}

/// Pole wpisu z `fleet.json`; brak albo zły typ to pusta wartość, bo zasiew nie może przez to zatrzymać instalacji.
fn napis<'a>(m: &'a Map<String, Value>, klucz: &str) -> &'a str {
    m.get(klucz).and_then(Value::as_str).unwrap_or("")
}

fn obiekty<'a>(m: &'a Map<String, Value>, klucz: &str) -> Vec<&'a Map<String, Value>> {
    let lista = m.get(klucz).and_then(Value::as_array);
    lista.into_iter().flatten().filter_map(Value::as_object).collect()
}

/// Skille z listy `klucz`: wpis bez nazwy dałby martwy link i notatkę bez nazwy.
fn skille_z_nazwa<'a>(m: &'a Map<String, Value>, klucz: &str) -> Vec<&'a Map<String, Value>> {
    let mut lista = obiekty(m, klucz);
    lista.retain(|s| !napis(s, "name").is_empty());
    lista
}

/// Pole wpisu jako tekst; `None`, gdy go nie ma albo jest puste.
fn tekst_pola(m: &Map<String, Value>, klucz: &str) -> Option<String> {
    m.get(klucz)
        .filter(|v| !v.is_null())
        .map(tekst_pythona)
        .filter(|t| !t.is_empty())
}

fn teksty(m: &Map<String, Value>, klucz: &str) -> Vec<String> {
    let lista = m.get(klucz).and_then(Value::as_array);
    lista.into_iter().flatten().map(tekst_pythona).collect()
}

fn w_kodzie(lista: &[String]) -> String {
    lista.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ")
}

/// Wpisy katalogu; to, czego nie da się przeczytać, trafia do ostrzeżeń i zasiew idzie dalej.
fn wpisy_katalogu(katalog: &Path, ostrzezenia: &mut Vec<String>) -> Vec<PathBuf> {
    czytaj_katalog(katalog, ostrzezenia).0
}

/// Wpisy katalogu i czy to na pewno wszystkie: po niepełnym odczycie źródła nie wolno sprzątać jego kopii w skarbcu.
fn czytaj_katalog(katalog: &Path, ostrzezenia: &mut Vec<String>) -> (Vec<PathBuf>, bool) {
    let mut out = Vec::new();
    let przed = ostrzezenia.len();
    let mut nie_czytam = |e: std::io::Error| ostrzezenia.push(format!("! nie czytam {}: {e}", katalog.display()));
    match fs::read_dir(katalog) {
        Ok(wpisy) => {
            for w in wpisy {
                match w {
                    Ok(w) => out.push(w.path()),
                    Err(e) => nie_czytam(e),
                }
            }
        }
        Err(e) => nie_czytam(e),
    }
    (out, ostrzezenia.len() == przed)
}

/// Dane wpisu (za dowiązaniem); `None` dla wpisu, którego nie ma albo nie da się sprawdzić (wtedy `caly` gaśnie).
fn dane_wpisu(p: &Path, caly: &mut bool, ostrzezenia: &mut Vec<String>) -> Option<fs::Metadata> {
    match fs::metadata(p) {
        Ok(m) => Some(m),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                ostrzezenia.push(format!("! nie czytam {}: {e}", p.display()));
                *caly = false;
            }
            None
        }
    }
}

fn nazwa(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn tytul_huba_agenta(a: &Map<String, Value>) -> String {
    let name = napis(a, "name");
    let srodek = ["short", "title"]
        .map(|k| napis(a, k))
        .into_iter()
        .find(|x| !x.is_empty())
        .unwrap_or(name);
    let czesci = [napis(a, "emoji").to_owned(), srodek.to_owned(), format!("({name})")];
    czesci
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Hub agenta i jego krótka nazwa.
fn hub_agenta(name: &str, a: &Map<String, Value>) -> (String, String) {
    let bez = name.replace("jarvo-", "");
    let baza = [napis(a, "short"), bez.as_str()]
        .into_iter()
        .find(|x| !x.is_empty())
        .unwrap_or(name);
    let krotki = nazwa_pliku(baza).replace(' ', "-");
    (format!("agenci/{name}/_hub-{krotki}"), krotki)
}

fn dla_czytelnika(tekst: &str) -> String {
    let przyciete = tekst.trim_matches('\n');
    let mut out: Vec<String> = Vec::new();
    let mut w_kodzie = false;
    let mut w_krytycznym = false;
    for linia in linie(przyciete) {
        let s = system::py_strip(linia);
        if s.starts_with("```") {
            w_kodzie = !w_kodzie;
        }
        if !w_kodzie && (s == "<critical>" || s == "</critical>") {
            w_krytycznym = s == "<critical>";
            continue;
        }
        let mut linia_out = linia.to_owned();
        if !w_kodzie && NAGLOWEK_RE.is_match(linia) {
            linia_out = format!("#{linia_out}");
        }
        if w_krytycznym {
            if linia_out.is_empty() {
                out.push(">".to_owned());
            } else {
                out.push(format!("> {linia_out}"));
            }
        } else {
            out.push(linia_out);
        }
    }
    out.join("\n")
}

fn data_pliku(p: &Path) -> String {
    use chrono::{Local, TimeZone};
    let Ok(meta) = fs::metadata(p) else {
        return dzis();
    };
    let Ok(czas) = meta.modified() else {
        return dzis();
    };
    let sek = match czas.duration_since(std::time::UNIX_EPOCH) {
        Ok(od) => od.as_secs() as i64,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs() as i64) - if d.subsec_nanos() > 0 { 1 } else { 0 }
        }
    };
    Local
        .timestamp_opt(sek, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(dzis)
}

fn nietknieta_ze_starego_zasiewu(obecna: &str, nowa: &str) -> bool {
    let (fm, _) = podziel(obecna);
    let (fm_nowa, _) = podziel(nowa);
    let utworzono = fm.get("utworzono");
    let zmieniono = fm.get("zmieniono");
    let zrodlo = fm.get("zrodlo");
    let wystapienia = fm.get("wystapienia");
    utworzono.is_some_and(prawdziwa)
        && zmieniono == utworzono
        && zrodlo == fm_nowa.get("zrodlo")
        && wystapienia == fm_nowa.get("wystapienia")
}

/// `zasiej_bledy`: notatki księgi błędów z repo do `bledy/`, ze stanem skrótów w `state/bledy-zasiane.json`.
pub(crate) fn zasiej_bledy(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    ostrzezenia: &mut Vec<String>,
) -> Result<usize, Blad> {
    let Some(katalog) = katalog.filter(|k| k.is_dir()) else {
        return Ok(0);
    };
    let plik = zlacz(&sk.stan, ZASIANE_BLEDY);
    let mut zasiane: Map<String, Value> = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            Ok(Value::Array(a)) => {
                let mut m = Map::new();
                for v in a {
                    if let Value::String(k) = v {
                        m.insert(k, Value::Null);
                    }
                }
                m
            }
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut zmienione = 0usize;
    let mut pliki = wpisy_katalogu(katalog, ostrzezenia);
    pliki.retain(|p| p.is_file() && p.extension().is_some_and(|e| e == "md"));
    pliki.sort();
    for p in pliki {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = format!("{KSIEGA}/{}", nfc(&stem));
        let nowa = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let skrot = sha256_hex(nowa.as_bytes());
        if !zasiane.contains_key(&rel) {
            if sk.istnieje(&rel)? {
                zasiane.insert(rel, Value::String(String::new()));
                continue;
            }
        } else {
            let zapisany_val = zasiane.get(&rel).cloned().unwrap_or(Value::Null);
            let zapisany = match &zapisany_val {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            };
            let pusty = matches!(&zapisany_val, Value::String(s) if s.is_empty());
            if pusty || zapisany.as_deref() == Some(skrot.as_str()) || !sk.istnieje(&rel)? {
                continue;
            }
            let obecna = czytaj_tekst_zastepczo(&sk.plik(&rel)?)?;
            if obecna == nowa {
                zasiane.insert(rel, Value::String(skrot));
                continue;
            }
            let nietknieta = if zapisany_val.is_string() {
                match &zapisany {
                    Some(z) => sha256_hex(obecna.as_bytes()) == z.as_str(),
                    None => false,
                }
            } else if prawdziwa(&zapisany_val) {
                false
            } else {
                nietknieta_ze_starego_zasiewu(&obecna, &nowa)
            };
            if !nietknieta {
                continue;
            }
        }
        sk.zapisz_plik(&rel, &nowa)?;
        zasiane.insert(rel, Value::String(skrot));
        zmienione += 1;
    }
    fs::create_dir_all(&sk.stan).map_err(|e| Blad::systemu(e, &sk.stan))?;
    let mut posortowane: Vec<(&String, &Value)> = zasiane.iter().collect();
    posortowane.sort_by(|a, b| a.0.cmp(b.0));
    let mut m = Map::new();
    for (k, v) in posortowane {
        m.insert(k.clone(), v.clone());
    }
    let tresc = format!("{}\n", dumps(&Value::Object(m), false, false, Some(1)));
    if plik.is_file() {
        let zapisana = czytaj_tekst_zastepczo(&plik).unwrap_or_default();
        if zapisana == tresc {
            return Ok(zmienione);
        }
    }
    fs::write(&plik, tresc.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
    Ok(zmienione)
}

/// `notatka_skilla`: notatka-węzeł skilla floty (opis, agenci, powiązane skille, skrypty, materiały).
pub(crate) fn notatka_skilla(
    s: &Map<String, Value>,
    agenci: &[(String, String, String)],
    znane: &HashSet<String>,
    w_lustrze: Option<&HashSet<String>>,
) -> String {
    let nazwa_s = napis(s, "name");
    let mut powiazane: Vec<String> = Vec::new();
    for klucz in ["related", "mentions"] {
        if let Some(Value::Array(a)) = s.get(klucz) {
            for v in a {
                if let Some(n) = v.as_str()
                    && znane.contains(n)
                    && n != nazwa_s
                    && !powiazane.iter().any(|x| x == n)
                {
                    powiazane.push(n.to_owned());
                }
            }
        }
    }
    let obce: Vec<String> = match s.get("related") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|n| !znane.contains(*n))
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    let mut wiersze: Vec<String> = vec![format!(
        "- agent: {}",
        agenci
            .iter()
            .map(|(hub, nazwa, _)| format!("[[{hub}|{nazwa}]]"))
            .collect::<Vec<_>>()
            .join(", ")
    )];
    let mut czesci_wersji: Vec<String> = Vec::new();
    if let Some(v) = s.get("version").filter(|v| prawdziwa(v)) {
        czesci_wersji.push(format!("wersja {}", tekst_pythona(v)));
    }
    if let Some(v) = s.get("reviewed").filter(|v| prawdziwa(v)) {
        czesci_wersji.push(format!("przejrzany {}", tekst_pythona(v)));
    }
    let wersja = czesci_wersji.join(" · ");
    let plik = match s.get("path").filter(|v| prawdziwa(v)) {
        Some(v) => format!("plik w repo: `{}`", tekst_pythona(v)),
        None => String::new(),
    };
    if !wersja.is_empty() || !plik.is_empty() {
        let czesci: Vec<&str> = [wersja.as_str(), plik.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect();
        wiersze.push(format!("- {}", czesci.join(" · ")));
    }
    let skrypty = teksty(s, "scripts");
    if !skrypty.is_empty() {
        wiersze.push(format!("- skrypty: {}", w_kodzie(&skrypty)));
    }
    if !powiazane.is_empty() || !obce.is_empty() {
        let mut czesci: Vec<String> = powiazane.iter().map(|n| format!("[[{SKILLE}/{n}|{n}]]")).collect();
        czesci.extend(obce.iter().map(|n| format!("`{n}`")));
        wiersze.push(format!("- powiązane skille: {}", czesci.join(", ")));
    }
    let sekcje = teksty(s, "sections");
    if !sekcje.is_empty() {
        wiersze.push(format!("- sekcje: {}", sekcje.join(" · ")));
    }
    let sciezka_s = napis(s, "path");
    let katalog = sciezka_s.rsplit_once('/').map_or(sciezka_s, |(a, _)| a);
    if let Some(Value::Array(referencje)) = s.get("references").filter(|v| prawdziwa(v)) {
        let materialy: Vec<String> = referencje
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|r| {
                let l = lustro(&format!("{katalog}/references/{r}"));
                w_lustrze
                    .is_some_and(|z| z.contains(&l))
                    .then(|| format!("[[{l}|{r}]]"))
            })
            .collect();
        if !materialy.is_empty() {
            wiersze.push(format!("- materiały (references): {}", materialy.join(", ")));
        }
    }
    let opis = match s.get("description").filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => "(skill bez opisu)".to_owned(),
    };
    let blok = zastap_blok(
        "",
        "skill",
        &format!("## Z repo (SKILL.md i fleet.yaml)\n{}", wiersze.join("\n")),
    );
    format!("# {nazwa_s}\n\n**{opis}**\n\n{}\n", system::py_strip(&blok))
}

type SkilleFloty = BTreeMap<String, (Map<String, Value>, Vec<(String, String, String)>)>;

/// `zasiej_skille`: węzły grafu `fleet/skille/<nazwa>.md` z danych floty; usunięte skille znikają.
pub(crate) fn zasiej_skille(
    sk: &Skarbiec,
    skille: &SkilleFloty,
    w_lustrze: Option<&HashSet<String>>,
    ostrzezenia: &mut Vec<String>,
) -> Result<usize, Blad> {
    let katalog = zlacz(&sk.root, SKILLE);
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let znane: HashSet<String> = skille.keys().cloned().collect();
    let mut zmienione = 0usize;
    for (nazwa, (s, agenci)) in skille {
        let rel = format!("{SKILLE}/{nazwa}");
        let tresc = notatka_skilla(s, agenci, &znane, w_lustrze);
        let (stare_fm, stara) = if sk.istnieje(&rel)? {
            let p = sk.plik(&rel)?;
            let tekst = czytaj_tekst_zastepczo(&p)?;
            let (fm, body) = podziel(&tekst);
            (fm, Some(body))
        } else {
            (Map::new(), None)
        };
        if let Some(b) = &stara
            && system::py_strip(b) == system::py_strip(&tresc)
        {
            continue;
        }
        let zrodlo = match s.get("path").filter(|v| prawdziwa(v)) {
            Some(v) => tekst_pythona(v),
            None => "fleet.yaml".to_owned(),
        };
        let mut fm = hub_frontmatter("skill", &zrodlo);
        fm.insert("tagi".to_owned(), Value::Array(vec![Value::String("skill".to_owned())]));
        fm.insert("status".to_owned(), Value::String("generowane".to_owned()));
        let utworzono = match stare_fm.get("utworzono").filter(|v| prawdziwa(v)) {
            Some(v) => tekst_pythona(v),
            None => dzis(),
        };
        fm.insert("utworzono".to_owned(), Value::String(utworzono));
        if agenci.len() == 1 {
            fm.insert("agent".to_owned(), Value::String(agenci[0].2.clone()));
        }
        sk.zapisz_plik(&rel, &sklej(&fm, &tresc))?;
        zmienione += 1;
    }
    for p in wpisy_katalogu(&katalog, ostrzezenia) {
        if nazwa(&p)
            .strip_suffix(".md")
            .is_some_and(|stem| !skille.contains_key(stem))
        {
            fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
            zmienione += 1;
        }
    }
    Ok(zmienione)
}

/// Pliki `*.md` drzewa jako ścieżki względem `baza`; `false`, gdy części drzewa nie dało się przeczytać.
fn zbierz_md(katalog: &Path, baza: &Path, out: &mut Vec<String>, ostrzezenia: &mut Vec<String>) -> bool {
    let (mut wpisy, mut caly) = czytaj_katalog(katalog, ostrzezenia);
    wpisy.sort();
    for p in wpisy {
        if dane_wpisu(&p, &mut caly, ostrzezenia).is_some_and(|m| m.is_dir()) {
            caly &= zbierz_md(&p, baza, out, ostrzezenia);
        } else if nazwa(&p).ends_with(".md") {
            out.push(p.strip_prefix(baza).map(as_posix).unwrap_or_else(|_| as_posix(&p)));
        }
    }
    caly
}

fn zbierz_katalogi(katalog: &Path, baza: &Path, out: &mut Vec<String>) -> Result<(), Blad> {
    let czytanie = match fs::read_dir(katalog) {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };
    let mut wpisy: Vec<(OsString, PathBuf)> = Vec::new();
    for w in czytanie {
        let w = w.map_err(|e| Blad::systemu(e, katalog))?;
        wpisy.push((w.file_name(), w.path()));
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, p) in wpisy {
        if p.is_dir() {
            let rel = p.strip_prefix(baza).map(as_posix).unwrap_or_default();
            out.push(rel);
            zbierz_katalogi(&p, baza, out)?;
        }
    }
    Ok(())
}

/// `zasiej_lustro`: pliki profili z buildu (`wiedza/repo`) do `zrodla/jarvo-repo/` w układzie repo. Gdy części źródła
/// nie da się przeczytać, dawne kopie zostają.
pub(crate) fn zasiej_lustro(
    sk: &Skarbiec,
    repo: &Path,
    ostrzezenia: &mut Vec<String>,
) -> Result<(usize, HashSet<String>), Blad> {
    let cel = zlacz(&sk.root, LUSTRO_REPO);
    let mut pliki: Vec<String> = Vec::new();
    let mut caly = zbierz_md(repo, repo, &mut pliki, ostrzezenia);
    pliki.sort();
    let mut nowe: HashSet<String> = HashSet::new();
    let mut zmienione = 0usize;
    for rel in pliki {
        if !LUSTRO_KATALOGI.contains(&rel.split('/').next().unwrap_or("")) {
            continue;
        }
        let src = zlacz(repo, rel.as_str());
        let dst = zlacz(&cel, rel.as_str());
        let dane = match fs::read(&src) {
            Ok(dane) => dane,
            Err(e) => {
                ostrzezenia.push(format!("! nie czytam {}: {e}", src.display()));
                caly = false;
                continue;
            }
        };
        nowe.insert(rel);
        if !fs::read(&dst).is_ok_and(|obecne| obecne == dane) {
            if let Some(rodzic) = dst.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
            }
            fs::write(&dst, &dane).map_err(|e| Blad::systemu(e, &dst))?;
            zmienione += 1;
        }
    }
    for katalog in LUSTRO_KATALOGI {
        let baza = zlacz(&cel, katalog);
        if !baza.is_dir() {
            continue;
        }
        let mut stare_md = Vec::new();
        zbierz_md(&baza, &cel, &mut stare_md, ostrzezenia);
        stare_md.sort();
        for rel in stare_md {
            if !caly {
                nowe.insert(rel);
            } else if !nowe.contains(&rel) {
                let p = zlacz(&cel, rel.as_str());
                fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
                zmienione += 1;
            }
        }
        let mut katalogi = Vec::new();
        zbierz_katalogi(&baza, &cel, &mut katalogi)?;
        katalogi.sort_by(|a, b| b.cmp(a));
        for rel in katalogi {
            let p = zlacz(&cel, rel.as_str());
            if p.is_dir() && fs::read_dir(&p).is_ok_and(|mut r| r.next().is_none()) {
                let _ = fs::remove_dir(&p);
            }
        }
    }
    let w_lustrze: HashSet<String> = nowe.iter().map(|r| lustro(r.as_str())).collect();
    Ok((zmienione, w_lustrze))
}

/// Dokumenty repo (`docs/*.md`) do `katalog_docs`; zwraca liczbę skopiowanych. Kopie dokumentów, których nie ma już
/// w repo, znikają tylko po pełnym odczycie źródła.
fn kopiuj_docs(docs: &Path, katalog_docs: &Path, ostrzezenia: &mut Vec<String>) -> usize {
    let (mut pliki, mut caly) = czytaj_katalog(docs, ostrzezenia);
    pliki.retain(|p| nazwa(p).ends_with(".md") && dane_wpisu(p, &mut caly, ostrzezenia).is_some_and(|m| m.is_file()));
    pliki.sort();
    let mut nazwy: HashSet<String> = HashSet::new();
    for src in pliki {
        let nazwa = nazwa(&src);
        if let Err(e) = fs::copy(&src, zlacz(katalog_docs, nazwa.as_str())) {
            ostrzezenia.push(format!("! nie kopiuję {}: {e}", src.display()));
            caly = false;
            continue;
        }
        nazwy.insert(nazwa);
    }
    if caly {
        for p in wpisy_katalogu(katalog_docs, ostrzezenia) {
            let nazwa = nazwa(&p);
            if nazwa.ends_with(".md") && !nazwy.contains(&nazwa) {
                let _ = fs::remove_file(p);
            }
        }
    }
    nazwy.len()
}

/// `zasiej_marke`: hub marki i plik orzeczeń marki, gdy ich nie ma.
pub(crate) fn zasiej_marke(
    sk: &Skarbiec,
    marka: &str,
    a: &Map<String, Value>,
    hub_agenta_rel: &str,
) -> Result<(), Blad> {
    let name = napis(a, "name");
    let short_txt = [napis(a, "short"), name]
        .into_iter()
        .find(|x| !x.is_empty())
        .unwrap_or("");
    let hub = hub_marki(marka);
    let orz = format!("orzeczenia/marki/{marka}");
    if !sk.istnieje(&hub)? {
        let mut fm = hub_frontmatter("hub", "fleet.yaml");
        fm.insert("agent".to_owned(), Value::String(name.to_owned()));
        let body = format!(
            "# Marka {marka}\n\n**Wiedza marki `{marka}`: brand kit i notatki z pracy agenta `{name}`; kompilacja kładzie tu notatki z jego szkiców.**\n\n## Powiązane\n- hub: [[brands/_hub-marki|Marki]]\n- [[{hub_agenta_rel}|{short_txt}]]\n- [[{orz}|Orzeczenia marki {marka}]]\n"
        );
        sk.zapisz_plik(&hub, &sklej(&fm, &body))?;
    }
    if !sk.istnieje(&orz)? {
        let fm = hub_frontmatter("orzeczenia", "człowiek");
        let body = format!(
            "# Orzeczenia: {marka}\n\n**Korekty od użytkownika dla marki `{marka}`, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[{hub}|Marka {marka}]]\n\n## Linie\n"
        );
        sk.zapisz_plik(&orz, &sklej(&fm, &body))?;
    }
    Ok(())
}

fn czytaj_albo_ostrzez(p: &Path, ostrzezenia: &mut Vec<String>) -> Option<String> {
    czytaj_tekst_zastepczo(p)
        .map_err(|e| ostrzezenia.push(format!("! notatka zostaje jak była: {e}")))
        .ok()
}

/// `zasiej_tozsamosc`: notatki `jarvo/*` z plików tożsamości buildu; zwraca zapisane ścieżki.
pub(crate) fn zasiej_tozsamosc(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    ostrzezenia: &mut Vec<String>,
) -> Result<Vec<String>, Blad> {
    let Some(katalog) = katalog else {
        return Ok(Vec::new());
    };
    let katalog = if katalog.as_os_str().is_empty() {
        Path::new(".")
    } else {
        katalog
    };
    if !katalog.is_dir() {
        return Ok(Vec::new());
    }
    let daty: Map<String, Value> = match przenosne::czytaj_tekst(&zlacz(katalog, "zrodla.json"), Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let hub_jarvo = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
    let mut out: Vec<String> = Vec::new();
    for (rel, nazwa, plik_repo, tytul, opis) in NOTATKI_TOZSAMOSCI {
        let src = zlacz(katalog, nazwa);
        if !src.is_file() {
            continue;
        }
        let info = daty.get(nazwa).and_then(Value::as_object);
        let zmieniono_info = info
            .and_then(|m| m.get("zmieniono"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let zmieniono = if DATA_RE.is_match(&zmieniono_info) {
            zmieniono_info
        } else {
            data_pliku(&src)
        };
        let plik = info
            .and_then(|m| m.get("plik"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| plik_repo.to_owned());
        let Some(tresc) = czytaj_albo_ostrzez(&src, ostrzezenia) else {
            continue;
        };
        let body = format!(
            "# {tytul}\n\n**{opis}. Zmiana przez repo: w Mózgu „Edytuj”.**\n\n{}\n\n## Powiązane\n- hub: [[{TOZSAMOSC}/{hub_jarvo}|Jarvo]]\n",
            dla_czytelnika(&tresc)
        );
        if zapisz_tozsamosc(sk, rel, &body, &zmieniono, &plik, "repo", "", false, "")? {
            out.push(rel.to_owned());
        }
    }
    Ok(out)
}

fn sciezki_jarva(sk: &Skarbiec, profil: Option<&Path>) -> Vec<(String, String)> {
    let dane = rodzic_pathlib(&sk.root);
    let mut kandydaci: Vec<(&str, PathBuf)> = vec![
        ("dane Jarva", dane.clone()),
        ("skarbiec", sk.root.clone()),
        ("misje", zlacz(&dane, "missions")),
        ("robocze", zlacz(&dane, "workspaces")),
        ("od właściciela", zlacz(&dane, "inbox")),
        ("stan (indeks, rozmowy panelu, raporty)", sk.stan.clone()),
    ];
    if let Some(p) = profil {
        kandydaci.push(("mój profil", p.to_path_buf()));
        kandydaci.push(("pamięć (MEMORY.md, USER.md)", zlacz(p, "memories")));
        kandydaci.push(("skrypty", zlacz(p, "scripts")));
        kandydaci.push(("rutyny (jobs.json, raporty)", zlacz(p, "cron")));
    }
    kandydaci
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(k, p)| (k.to_owned(), as_posix(&p)))
        .collect()
}

/// `zasiej_mape`: notatka `jarvo/jak działa jarvo` z MAPA.md, nakładki i bloków GEN.
pub(crate) fn zasiej_mape(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    fleet: Option<&Map<String, Value>>,
    profile: Option<&Path>,
    agenci_meta: Option<&Map<String, Value>>,
) -> Result<bool, Blad> {
    let Some(katalog) = katalog else {
        return Ok(false);
    };
    let katalog = if katalog.as_os_str().is_empty() {
        Path::new(".")
    } else {
        katalog
    };
    let mapa_md = zlacz(katalog, "MAPA.md");
    if !mapa_md.is_file() {
        return Ok(false);
    }
    let repo = czytaj_tekst_zastepczo(&mapa_md)?;
    let nakl_path = zlacz(katalog, "MAPA-nakladka.md");
    let nakl = if nakl_path.is_file() {
        czytaj_tekst_zastepczo(&nakl_path)?
    } else {
        String::new()
    };
    let mut agenci: Vec<Map<String, Value>> = Vec::new();
    for obj in agenci_floty(fleet) {
        let mut kopia = obj.clone();
        let hub = agenci_meta
            .and_then(|m| m.get(napis(obj, "name")))
            .and_then(Value::as_object)
            .and_then(|m| m.get("hub"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        kopia.insert("hub".to_owned(), hub);
        agenci.push(kopia);
    }
    let profil = profile.map(|p| zlacz(p, PROFIL_TOZSAMOSCI));
    let cron = match profile {
        Some(p) if p.is_dir() => mapa::zadania_cron_profili(p),
        _ => Vec::new(),
    };
    let arsenal = if sk.istnieje("fleet/arsenal")? {
        czytaj_tekst_zastepczo(&sk.plik("fleet/arsenal")?)?
    } else {
        String::new()
    };
    let d = dzis();
    let mut generowane: BTreeMap<String, String> = BTreeMap::new();
    generowane.insert("agenci".to_owned(), mapa::render_agenci(&agenci));
    generowane.insert("skille".to_owned(), mapa::render_skille(&agenci));
    generowane.insert("arsenal".to_owned(), mapa::render_arsenal(&arsenal));
    let profil_dir = profil.as_deref().filter(|p| p.is_dir());
    generowane.insert(
        "sciezki".to_owned(),
        mapa::render_sciezki(&sciezki_jarva(sk, profil_dir), false),
    );
    let timery = mapa::timery_systemd(None);
    generowane.insert(
        "harmonogram".to_owned(),
        mapa::render_harmonogram(&cron, Some(timery.as_slice()), false),
    );
    let mut zrodla: BTreeMap<String, String> = BTreeMap::new();
    zrodla.insert("agenci".to_owned(), format!("fleet.yaml, {d}"));
    zrodla.insert("skille".to_owned(), format!("fleet.yaml i skille profili, {d}"));
    zrodla.insert("arsenal".to_owned(), format!("`fleet/arsenal`, {d}"));
    zrodla.insert("sciezki".to_owned(), format!("tej instalacji, {d}"));
    zrodla.insert(
        "harmonogram".to_owned(),
        format!("rutyn Hermesa (cron/jobs.json) i timerów systemd, {d}"),
    );
    let daty: Map<String, Value> = match przenosne::czytaj_tekst(&zlacz(katalog, "zrodla.json"), Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut zmiany: Vec<String> = Vec::new();
    for nazwa in ["MAPA.md", "MAPA-nakladka.md"] {
        let zmiana = daty
            .get(nazwa)
            .and_then(Value::as_object)
            .and_then(|m| m.get("zmieniono"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        zmiany.push(zmiana);
    }
    let mut daty_zmian: Vec<String> = zmiany.into_iter().filter(|z| DATA_RE.is_match(z)).collect();
    let zmieniono = if daty_zmian.is_empty() {
        data_pliku(&mapa_md)
    } else {
        daty_zmian.sort();
        daty_zmian.pop().unwrap_or_default()
    };
    let hub_jarvo = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
    let body = format!(
        "{}\n## Powiązane\n- hub: [[{TOZSAMOSC}/{hub_jarvo}|Jarvo]]\n",
        mapa::notatka(&repo, Some(nakl.as_str()), &generowane, Some(&zrodla), mapa::TYTUL)
    );
    zapisz_tozsamosc(
        sk,
        MAPA_NOTATKA,
        &body,
        &zmieniono,
        "profiles/jarvo/MAPA.md",
        "repo",
        "",
        true,
        "",
    )
}

fn nazwy_agenta(agent: &str, meta: Option<&Map<String, Value>>) -> (String, String, String) {
    let hub_raw = meta
        .and_then(|m| m.get("hub"))
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let hub = if !HUB_AGENTA_RE.is_match(&hub_raw) || hub_raw.split('/').nth(1) != Some(agent) {
        let baza = agent.strip_prefix("jarvo-").unwrap_or(agent);
        format!("agenci/{agent}/_hub-{}", nazwa_pliku(baza).replace(' ', "-"))
    } else {
        hub_raw
    };
    let k = hub.rsplit_once("/_hub-").map_or(hub.as_str(), |(_, k)| k).to_owned();
    let s = match meta.and_then(|m| m.get("short")).filter(|v| prawdziwa(v)) {
        Some(v) => tekst_pythona(v),
        None => kapitalizuj(&k),
    };
    (hub, k, s)
}

/// `zasiej_tozsamosc_agentow`: tożsamość i mapa każdego agenta floty w `agenci/<agent>/`.
pub(crate) fn zasiej_tozsamosc_agentow(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    profile: Option<&Path>,
    agenci_meta: Option<&Map<String, Value>>,
    ostrzezenia: &mut Vec<String>,
) -> Result<Vec<String>, Blad> {
    let Some(katalog) = katalog else {
        return Ok(Vec::new());
    };
    let katalog = if katalog.as_os_str().is_empty() {
        Path::new(".")
    } else {
        katalog
    };
    let baza = zlacz(katalog, "agenci");
    if !baza.is_dir() {
        return Ok(Vec::new());
    }
    let profile_dir = profile.filter(|p| p.is_dir());
    let cron = profile_dir.map(mapa::zadania_cron_profili).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    let mut katalogi = wpisy_katalogu(&baza, ostrzezenia);
    katalogi.retain(|p| p.is_dir());
    katalogi.sort();
    for kat in katalogi {
        let agent = nazwa(&kat);
        if agent == PROFIL_TOZSAMOSCI {
            continue;
        }
        let pusta = Map::new();
        let meta = match agenci_meta.and_then(|m| m.get(&agent)) {
            Some(Value::Object(m)) => m,
            Some(v) if !prawdziwa(v) => &pusta,
            _ => continue,
        };
        let (hub, k, s) = nazwy_agenta(&agent, Some(meta));
        let folder = hub.rsplit_once('/').map_or(hub.as_str(), |(a, _)| a);
        let powiazane = format!("\n## Powiązane\n- hub: [[{hub}|{s}]]\n");
        let daty: Map<String, Value> = match przenosne::czytaj_tekst(&zlacz(&kat, "zrodla.json"), Kodowanie::Utf8, 10) {
            Ok(t) => match serde_json::from_str::<Value>(&t) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
        let zmiana = |nazwa: &str| -> (String, String) {
            let info = daty.get(nazwa).and_then(Value::as_object);
            let data = info
                .and_then(|m| m.get("zmieniono"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let zmieniono = if DATA_RE.is_match(&data) {
                data
            } else {
                data_pliku(&zlacz(&kat, nazwa))
            };
            let plik = info
                .and_then(|m| m.get("plik"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| format!("profiles/{agent}/{nazwa}"));
            (zmieniono, plik)
        };
        for (wzor, nazwa, tytul, opis) in NOTATKI_TOZSAMOSCI_AGENTA {
            let zrodlo = zlacz(&kat, nazwa);
            if !zrodlo.is_file() {
                continue;
            }
            let (zmieniono, plik) = zmiana(nazwa);
            let tytul_f = tytul.replace("{s}", &s);
            let opis_f = podstaw_szablon(opis, &s, &plik);
            let Some(tresc) = czytaj_albo_ostrzez(&zrodlo, ostrzezenia) else {
                continue;
            };
            let body = format!(
                "# {tytul_f}\n\n**{opis_f}. Zmiana przez repo: w Mózgu „Edytuj”.**\n\n{}\n{powiazane}",
                dla_czytelnika(&tresc)
            );
            let rel = format!("{folder}/{}", wzor.replace("{k}", &k));
            if zapisz_tozsamosc(sk, &rel, &body, &zmieniono, &plik, "repo", "", false, "")? {
                out.push(rel);
            }
        }
        let mapa_md = zlacz(&kat, "MAPA.md");
        if !mapa_md.is_file() {
            continue;
        }
        let nakl_path = zlacz(&kat, "MAPA-nakladka.md");
        let nakl = if nakl_path.is_file() {
            czytaj_tekst_zastepczo(&nakl_path)?
        } else {
            String::new()
        };
        let profil = profile_dir.map(|p| zlacz(p, agent.as_str())).filter(|p| p.is_dir());
        let d = dzis();
        let mut generowane: BTreeMap<String, String> = BTreeMap::new();
        generowane.insert(
            "sciezki".to_owned(),
            mapa::render_sciezki(&sciezki_jarva(sk, profil.as_deref()), false),
        );
        let cron_agenta: Vec<Map<String, Value>> = cron
            .iter()
            .filter(|z| z.get("agent").and_then(Value::as_str) == Some(agent.as_str()))
            .cloned()
            .collect();
        generowane.insert(
            "harmonogram".to_owned(),
            mapa::render_harmonogram(&cron_agenta, None, false),
        );
        let mut zrodla: BTreeMap<String, String> = BTreeMap::new();
        zrodla.insert("sciezki".to_owned(), format!("tej instalacji, {d}"));
        zrodla.insert("harmonogram".to_owned(), format!("rutyn Hermesa (cron/jobs.json), {d}"));
        let (zmieniono, plik) = zmiana("MAPA.md");
        let repo = czytaj_tekst_zastepczo(&mapa_md)?;
        let tytul = format!("{s} od A do Z");
        let body = format!(
            "{}{powiazane}",
            mapa::notatka(&repo, Some(nakl.as_str()), &generowane, Some(&zrodla), &tytul)
        );
        let rel = format!("{folder}/jak działa {k}");
        if zapisz_tozsamosc(sk, &rel, &body, &zmieniono, &plik, "repo", "", true, "")? {
            out.push(rel);
        }
    }
    Ok(out)
}

/// `odswiez_hub_jarva`: blok GEN `tozsamosc` w hubie `jarvo/_hub-jarvo`.
pub(crate) fn odswiez_hub_jarva(sk: &Skarbiec, orzeczenia_jarva: &str) -> Result<(), Blad> {
    zapewnij_hub(sk, TOZSAMOSC)?;
    let hub = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
    let rel = format!("{TOZSAMOSC}/{hub}");
    let mut linie_out: Vec<String> = Vec::new();
    for s in KOLEJNOSC_TOZSAMOSCI {
        if sk.istnieje(s)? {
            let n = sk.wczytaj(s)?;
            let krotkie: String = n.streszczenie.chars().take(110).collect();
            if krotkie.is_empty() {
                linie_out.push(format!("- [[{s}|{}]]", n.tytul));
            } else {
                linie_out.push(format!("- [[{s}|{}]] · {krotkie}", n.tytul));
            }
        }
    }
    for (s, etykieta) in [
        (orzeczenia_jarva, "Twoje poprawki dla Jarva (orzeczenia)"),
        ("orzeczenia/wszyscy", "Poprawki dla całej floty (orzeczenia)"),
    ] {
        if !s.is_empty() && sk.istnieje(s)? {
            linie_out.push(format!("- [[{s}|{etykieta}]]"));
        }
    }
    let p = sk.plik(&rel)?;
    let tekst = czytaj_tekst_zastepczo(&p)?;
    let tresc = if linie_out.is_empty() {
        "_jeszcze pusto_".to_owned()
    } else {
        linie_out.join("\n")
    };
    let nowy = zastap_blok(&tekst, "tozsamosc", &format!("## Tożsamość i pamięć\n{tresc}"));
    if nowy != tekst {
        sk.zapisz_plik(&rel, &nowy)?;
    }
    Ok(())
}

fn serwer_mcp(m: &Map<String, Value>) -> Option<String> {
    let nazwa = tekst_pola(m, "name")?;
    let mut czesci: Vec<String> = Vec::new();
    if let Some(trust) = m.get("trust").filter(|v| prawdziwa(v)) {
        czesci.push(format!("trust: {}", tekst_pythona(trust)));
    }
    if let Some(tools) = m.get("tools").filter(|v| prawdziwa(v)) {
        czesci.push(match tools {
            Value::Array(_) => teksty(m, "tools").join(", "),
            inne => tekst_pythona(inne),
        });
    }
    Some(if czesci.is_empty() {
        format!("`{nazwa}`")
    } else {
        format!("`{nazwa}` ({})", czesci.join(" · "))
    })
}

fn sciezka_arg(args: &Map<String, Value>, klucz: &str) -> Result<Option<PathBuf>, Blad> {
    match args.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(system::pathlib(OsStr::new(s.as_str())))),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(v)),
        )),
    }
}

/// `zasiej` (wdrożenie, `jarvo wiedza zasiej`): foldery i huby z FOLDERY_SKARBCA, huby agentów z fleet.json
/// (agent spoza floty: cały katalog i jego orzeczenia do archiwum), skille, kopia repo, księga błędów, tożsamość
/// Jarva i lustra pamięci profili floty, LOG i punkt zapisu git. Zwraca raport jak oryginał.
pub fn zasiej(sk: &Skarbiec, args: &Value) -> Result<Value, Blad> {
    let mapa_args = match args {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "zasiej() argument after ** must be a mapping, not {}",
                    typ_pythona(inne)
                ),
            ));
        }
    };
    let fleet = match mapa_args.get("fleet") {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(m),
        Some(v) if !prawdziwa(v) => None,
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(v)),
            ));
        }
    };
    let docs = sciezka_arg(mapa_args, "docs")?;
    let schema = sciezka_arg(mapa_args, "schema")?;
    let repo = sciezka_arg(mapa_args, "repo")?;
    let bledy = sciezka_arg(mapa_args, "bledy")?;
    let tozsamosc = sciezka_arg(mapa_args, "tozsamosc")?;
    let profile = sciezka_arg(mapa_args, "profile")?;

    let agenci = agenci_floty(fleet);
    let mut ostrzezenia: Vec<String> = Vec::new();
    for a in agenci.iter() {
        sprawdz_marke_wartosc(a.get("marka"))?;
    }
    fs::create_dir_all(&sk.root).map_err(|e| Blad::systemu(e, &sk.root))?;
    for f in FOLDERY_SKARBCA
        .iter()
        .map(|f| f.nazwa)
        .filter(|n| !n.is_empty())
        .chain(FOLDERY_DODATKOWE)
    {
        let d = zlacz(&sk.root, f);
        fs::create_dir_all(&d).map_err(|e| Blad::systemu(e, &d))?;
    }
    let mut raport_huby = 0usize;
    let mut raport_agenci = 0usize;
    let mut raport_skille = 0usize;
    let mut raport_docs = 0usize;
    let mut raport_repo = 0usize;
    let mut raport_archiwum: Vec<String> = Vec::new();
    let mut raport_pamiec = 0usize;
    let mut w_lustrze: HashSet<String> = HashSet::new();
    if let Some(repo) = repo.as_deref().filter(|p| p.is_dir()) {
        let (ile, zbior) = zasiej_lustro(sk, repo, &mut ostrzezenia)?;
        raport_repo = ile;
        w_lustrze = zbior;
    }
    if let Some(schema) = schema.as_deref().filter(|p| p.exists()) {
        let cel = zlacz(&sk.root, "SCHEMA.md");
        fs::copy(schema, &cel).map_err(|e| Blad::systemu(e, schema))?;
    }
    for folder in FOLDERY_SKARBCA.iter().map(|f| f.nazwa) {
        if hub_folder(folder).is_some() && zapewnij_hub(sk, folder)? {
            raport_huby += 1;
        }
    }
    let mut linie: Vec<String> = Vec::new();
    for f in FOLDERY_SKARBCA.iter() {
        if !f.nazwa.is_empty() && !f.hub.is_empty() {
            linie.push(format!("- [[{}/{}|{}]] · {}", f.nazwa, f.hub, f.tytul, f.opis));
        }
    }
    linie.push("- [[INDEX|Indeks]] · każda notatka jedną linią".to_owned());
    linie.push("- [[LOG|Dziennik]] · co się działo ze skarbcem".to_owned());
    linie.push("- [[LINT|Lint]] · ostatni raport zdrowia".to_owned());
    linie.push("- [[SCHEMA|Schemat]] · zasady skarbca".to_owned());
    let hub_main = hub_folder("").map(|(h, _)| h).unwrap_or("_hub-skarbiec");
    let p_main = sk.plik(hub_main)?;
    let tekst_main = czytaj_tekst_zastepczo(&p_main)?;
    let nowy_main = zastap_blok(&tekst_main, "huby", &format!("## Foldery\n{}", linie.join("\n")));
    sk.zapisz_plik(hub_main, &nowy_main)?;

    let poprzednie: Map<String, Value> =
        match przenosne::czytaj_tekst(&zlacz(&sk.stan, "wiedza-agenci.json"), Kodowanie::Utf8, 10) {
            Ok(t) => match serde_json::from_str::<Value>(&t) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
    let mut agenci_meta: Map<String, Value> = Map::new();
    let mut skille_floty = SkilleFloty::new();
    let fleet_prawdziwa = fleet.is_some_and(|m| !m.is_empty());
    if fleet_prawdziwa {
        for a in agenci.iter().copied() {
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "agent bez nazwy w fleet.json"))?
                .to_owned();
            let (rel, krotki) = hub_agenta(&name, a);
            let orz = format!("orzeczenia/{krotki}");
            let description = napis(a, "description");
            let opis = system::py_split(description).collect::<Vec<_>>().join(" ");
            let marka = sprawdz_marke_wartosc(a.get("marka"))?;
            let short_txt = match napis(a, "short") {
                "" => krotki,
                short => short.to_owned(),
            };
            let mut meta = Map::new();
            meta.insert("hub".to_owned(), Value::String(rel.clone()));
            meta.insert("orzeczenia".to_owned(), Value::String(orz.clone()));
            meta.insert("short".to_owned(), Value::String(short_txt.clone()));
            meta.insert(
                "title".to_owned(),
                a.get("title").cloned().unwrap_or_else(|| Value::String(String::new())),
            );
            meta.insert("opis".to_owned(), Value::String(opis.clone()));
            if !marka.is_empty() {
                meta.insert("marka".to_owned(), Value::String(marka.clone()));
            }
            agenci_meta.insert(name.clone(), Value::Object(meta));
            let tytul = tytul_huba_agenta(a);
            if !sk.istnieje(&rel)? {
                let body = format!(
                    "# {tytul}\n\n**{}**\n\n## Powiązane\n- hub: [[agenci/_hub-agenci|Agenci]]\n- [[{orz}|Orzeczenia: {short_txt}]]\n- [[fleet/lekcje|Księga lekcji floty]]\n",
                    system::py_strip(description)
                );
                let mut fm = hub_frontmatter("agent", "fleet.yaml");
                fm.insert("agent".to_owned(), Value::String(name.clone()));
                sk.zapisz_plik(&rel, &sklej(&fm, &body))?;
                raport_agenci += 1;
            }
            let skille = skille_z_nazwa(a, "skills");
            let skille_txt = if skille.is_empty() {
                "_brak_".to_owned()
            } else {
                skille
                    .iter()
                    .map(|s| {
                        let n = napis(s, "name");
                        format!("- [[{SKILLE}/{n}|{n}]]: {}", system::py_strip(napis(s, "description")))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let skrypty = match teksty(a, "scripts") {
                lista if lista.is_empty() => "_brak_".to_owned(),
                lista => w_kodzie(&lista),
            };
            let mut mcp_linia = String::new();
            let mcp: Vec<String> = obiekty(a, "mcp").into_iter().filter_map(serwer_mcp).collect();
            if !mcp.is_empty() {
                mcp_linia.push_str(&format!("\n- serwery MCP: {}", mcp.join("; ")));
            }
            let env = teksty(a, "env");
            if !env.is_empty() {
                mcp_linia.push_str(&format!(
                    "\n- zmienne środowiska (same nazwy, wartości w .env): {}",
                    w_kodzie(&env)
                ));
            }
            let narzedzia = teksty(a, "tools");
            if !narzedzia.is_empty() {
                mcp_linia.push_str(&format!(
                    "\n- narzędzia (toolbox.yaml, {}): {}",
                    narzedzia.len(),
                    w_kodzie(&narzedzia)
                ));
            }
            let evals: Vec<String> = obiekty(a, "evals")
                .into_iter()
                .filter_map(|e| tekst_pola(e, "id"))
                .collect();
            if !evals.is_empty() {
                mcp_linia.push_str(&format!("\n- evals ({}): {}", evals.len(), w_kodzie(&evals)));
            }
            let pliki_repo = [
                ("SOUL.md", "postać (SOUL)"),
                ("ZASADY.md", "zasady pracy"),
                ("README.md", "README"),
                ("quality/rubric.md", "rubryka"),
                ("CHANGELOG.md", "wszystkie zmiany"),
            ];
            let z_repo: Vec<String> = pliki_repo
                .iter()
                .filter_map(|(r, etykieta)| {
                    let l = lustro(&format!("profiles/{name}/{r}"));
                    w_lustrze.contains(&l).then(|| format!("[[{l}|{etykieta}]]"))
                })
                .collect();
            if !z_repo.is_empty() {
                mcp_linia.push_str(&format!("\n- z repo: {}", z_repo.join(" · ")));
            }
            let zewnetrzne = teksty(a, "external_skills");
            let mut zewn_linia = String::new();
            let wspolne = skille_z_nazwa(a, "shared_skills");
            if !wspolne.is_empty() {
                let linki: Vec<String> = wspolne
                    .iter()
                    .map(|s| format!("[[{SKILLE}/{0}|{0}]]", napis(s, "name")))
                    .collect();
                zewn_linia.push_str(&format!(
                    "\n- skille wspólne floty ({}): {}",
                    wspolne.len(),
                    linki.join(", ")
                ));
            }
            if !zewnetrzne.is_empty() {
                zewn_linia.push_str(&format!(
                    "\n- skille zewnętrzne ({}): {}",
                    zewnetrzne.len(),
                    w_kodzie(&zewnetrzne)
                ));
            }
            for s in skille.iter().chain(&wspolne).copied() {
                let wejscie = skille_floty
                    .entry(napis(s, "name").to_owned())
                    .or_insert_with(|| (s.clone(), Vec::new()));
                wejscie.1.push((rel.clone(), short_txt.clone(), name.clone()));
            }
            let zmiany = teksty(a, "changes");
            let zmiany_linia = if zmiany.is_empty() {
                String::new()
            } else {
                let sekcja = match a.get("changes_section").filter(|v| prawdziwa(v)) {
                    Some(v) => tekst_pythona(v),
                    None => "najnowsze".to_owned(),
                };
                format!(
                    "\n- ostatnie zmiany (CHANGELOG profilu, {sekcja}):\n  - {}",
                    zmiany.join("\n  - ")
                )
            };
            let mut uchwyt = match a.get("handle").filter(|v| prawdziwa(v)) {
                Some(v) => format!("uchwyt: @{} · ", tekst_pythona(v)),
                None => String::new(),
            };
            if !marka.is_empty() {
                uchwyt.push_str(&format!("marka: [[{}|{marka}]] · ", hub_marki(&marka)));
            }
            let rozmowa = if name == "jarvo" || !marka.is_empty() || a.get("wlasny").is_some_and(prawdziwa) {
                " · rozmowa w panelu"
            } else {
                ""
            };
            let rola = match a.get("kind") {
                Some(v) => tekst_pythona(v),
                None => String::new(),
            };
            let autonomia = match a.get("autonomy_max") {
                Some(v) => tekst_pythona(v),
                None => String::new(),
            };
            let pokoj = match a.get("label") {
                Some(v) => tekst_pythona(v),
                None => match a.get("room") {
                    Some(v) => tekst_pythona(v),
                    None => String::new(),
                },
            };
            let room = match a.get("room") {
                Some(v) => tekst_pythona(v),
                None => String::new(),
            };
            let generuj = format!(
                "## Z rejestru floty (fleet.yaml)\n- rola: {rola} · autonomia: {autonomia} · {uchwyt}pokój HQ: {pokoj} (`{room}`){rozmowa}\n- skille ({}):\n{skille_txt}{zewn_linia}\n- skrypty: {skrypty}{mcp_linia}{zmiany_linia}",
                skille.len()
            );
            let plik_hub = sk.plik(&rel)?;
            let mut tekst = czytaj_tekst_zastepczo(&plik_hub)?;
            let stary = poprzednie
                .get(&name)
                .and_then(Value::as_object)
                .and_then(|m| m.get("opis"))
                .and_then(Value::as_str);
            if let Some(m) = TYTUL_HUB_RE.captures(&tekst) {
                let obecny = m.get(2).map_or("", |x| x.as_str());
                if !opis.is_empty() && obecny != opis && stary.is_none_or(|s| s == obecny) {
                    let start = m.get(2).map_or(0, |x| x.start());
                    let end = m.get(2).map_or(0, |x| x.end());
                    tekst = format!("{}**{opis}**{}", &tekst[..start.saturating_sub(2)], &tekst[end + 2..]);
                }
            }
            let wzor_tytul = Regex::new(&format!(r"(?m)^# .*\({}\)[ \t]*$", regex::escape(&name))).expect("tytul huba");
            tekst = wzor_tytul
                .replacen(&tekst, 1, |_: &regex::Captures<'_>| format!("# {tytul}"))
                .into_owned();
            tekst = zastap_blok(&tekst, "fleet", &generuj);
            sk.zapisz_plik(&rel, &tekst)?;
            if !sk.istnieje(&orz)? {
                let mut fm = hub_frontmatter("orzeczenia", "człowiek");
                fm.insert("agent".to_owned(), Value::String(name.clone()));
                let body = format!(
                    "# Orzeczenia: {short_txt}\n\n**Korekty od użytkownika dla `{name}`, jedna datowana linia każda; agent czyta je przed każdą turą.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[{rel}|{short_txt}]]\n\n## Linie\n"
                );
                sk.zapisz_plik(&orz, &sklej(&fm, &body))?;
            }
            if !marka.is_empty() {
                zasiej_marke(sk, &marka, a, &rel)?;
            }
        }
        let w_flocie: HashSet<&str> = agenci.iter().map(|a| napis(a, "name")).collect();
        let agenci_dir = zlacz(&sk.root, "agenci");
        let mut huby_agentow: Vec<PathBuf> = Vec::new();
        for p in wpisy_katalogu(&agenci_dir, &mut ostrzezenia) {
            if p.is_dir() {
                huby_agentow.extend(wpisy_katalogu(&p, &mut ostrzezenia).into_iter().filter(|h| {
                    let nazwa = nazwa(h);
                    nazwa.starts_with("_hub-") && nazwa.ends_with(".md")
                }));
            }
        }
        huby_agentow.sort();
        for hub_path in huby_agentow {
            let rel_h = sk.rel(&hub_path);
            let agent = match sk.wczytaj(&rel_h) {
                Ok(n) => match n.fm.get("agent") {
                    Some(v) if prawdziwa(v) => tekst_pythona(v),
                    _ => String::new(),
                },
                Err(e) => {
                    ostrzezenia.push(format!("! nie czytam huba {rel_h}: {e}"));
                    continue;
                }
            };
            if agent.is_empty() || w_flocie.contains(agent.as_str()) || rel_h.split('/').nth(1) != Some(agent.as_str())
            {
                continue;
            }
            let tekst = czytaj_tekst_zastepczo(&hub_path)?;
            let nowy = zastap_blok(
                &tekst,
                "fleet",
                &format!(
                    "## Z rejestru floty (fleet.yaml)\n- `{agent}` nie ma już we flocie (zasiew {}): hub i notatki to historia w archiwum",
                    dzis()
                ),
            );
            sk.zapisz_plik(&rel_h, &nowy)?;
            let nazwa_hub = hub_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let stem = Path::new(&nazwa_hub)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let krotki = stem.strip_prefix("_hub-").unwrap_or(stem.as_str()).to_owned();
            let orz = format!("orzeczenia/{krotki}");
            let mut sciezki = vec![format!("agenci/{agent}")];
            if sk.istnieje(&orz)? && orz != "orzeczenia/wszyscy" {
                sciezki.push(orz);
            }
            crate::porzadki::archiwizuj(sk, &sciezki, "agent wycofany z floty", "")?;
            raport_archiwum.extend(sciezki);
        }
        fs::create_dir_all(&sk.stan).map_err(|e| Blad::systemu(e, &sk.stan))?;
        let tresc_meta = dumps(&Value::Object(agenci_meta.clone()), false, false, Some(1));
        przenosne::zapisz_tekst(&zlacz(&sk.stan, "wiedza-agenci.json"), &tresc_meta, None)?;
        let mut znane_skrypty: Vec<String> = agenci.iter().flat_map(|a| teksty(a, "scripts")).collect();
        znane_skrypty.extend(fleet.map(|f| teksty(f, "repo_scripts")).unwrap_or_default());
        znane_skrypty.sort();
        znane_skrypty.dedup();
        let mut kod_m = Map::new();
        kod_m.insert(
            "skrypty".to_owned(),
            Value::Array(znane_skrypty.into_iter().map(Value::String).collect()),
        );
        let tresc_kod = dumps(&Value::Object(kod_m), false, false, Some(1));
        let plik_kod = zlacz(&sk.stan, "wiedza-kod.json");
        przenosne::zapisz_tekst(&plik_kod, &tresc_kod, None)?;
        raport_skille = zasiej_skille(sk, &skille_floty, Some(&w_lustrze), &mut ostrzezenia)?;
    }
    if !sk.istnieje("orzeczenia/wszyscy")? {
        let fm = hub_frontmatter("orzeczenia", "człowiek");
        let body = "# Orzeczenia: wszyscy\n\n**Korekty od użytkownika dla całej floty, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n\n## Linie\n";
        sk.zapisz_plik("orzeczenia/wszyscy", &sklej(&fm, body))?;
    }
    if !sk.istnieje("fleet/lekcje")? {
        let fm = hub_frontmatter("lekcja", "przegląd tygodnia (skill fleet-improvement)");
        let body = "# Księga lekcji floty\n\n**Obserwacje z pracy floty: jedna linia = jedna sprawdzalna reguła z licznikiem potwierdzeń.**\n\n## Powiązane\n- hub: [[agenci/_hub-agenci|Agenci]]\n";
        sk.zapisz_plik("fleet/lekcje", &sklej(&fm, body))?;
    }
    let raport_bledy = zasiej_bledy(sk, bledy.as_deref(), &mut ostrzezenia)?;
    let katalog_docs = zlacz(&sk.root, LUSTRO_REPO);
    if let Some(docs) = docs.as_deref().filter(|p| p.is_dir()) {
        raport_docs = kopiuj_docs(docs, &katalog_docs, &mut ostrzezenia);
    }
    let mut docs_w: Vec<String> = Vec::new();
    if katalog_docs.is_dir() {
        for p in wpisy_katalogu(&katalog_docs, &mut ostrzezenia) {
            if let Some(stem) = nazwa(&p).strip_suffix(".md") {
                docs_w.push(stem.to_owned());
            }
        }
    }
    docs_w.sort();
    let mut linie_repo: Vec<String> = docs_w.iter().map(|n| format!("- [[{LUSTRO_REPO}/{n}|{n}]]")).collect();
    if w_lustrze.contains(&format!("{LUSTRO_REPO}/vendor/zrodla")) {
        linie_repo.push(format!(
            "- [[{LUSTRO_REPO}/vendor/zrodla|Źródła zewnętrzne]] · repo, z których bierzemy, i ich status"
        ));
    }
    if !linie_repo.is_empty() {
        let p = sk.plik(hub_main)?;
        let tekst = czytaj_tekst_zastepczo(&p)?;
        let nowy = zastap_blok(
            &tekst,
            "repo",
            &format!("## Z repo (kopia przy wdrożeniu)\n{}", linie_repo.join("\n")),
        );
        sk.zapisz_plik(hub_main, &nowy)?;
    }
    let lista_toz = zasiej_tozsamosc(sk, tozsamosc.as_deref(), &mut ostrzezenia)?;
    let mapa_zapisana = zasiej_mape(sk, tozsamosc.as_deref(), fleet, profile.as_deref(), Some(&agenci_meta))?;
    let lista_agentow_toz = zasiej_tozsamosc_agentow(
        sk,
        tozsamosc.as_deref(),
        profile.as_deref(),
        Some(&agenci_meta),
        &mut ostrzezenia,
    )?;
    let mut raport_tozsamosc = lista_toz.len() + if mapa_zapisana { 1 } else { 0 } + lista_agentow_toz.len();
    if let Some(profile) = profile.as_deref().filter(|p| p.is_dir()) {
        let lista: Vec<String> = if agenci.is_empty() {
            vec![PROFIL_TOZSAMOSCI.to_owned()]
        } else {
            agenci.iter().map(|a| napis(a, "name").to_owned()).collect()
        };
        for agent in lista {
            let marka = agenci_meta
                .get(&agent)
                .and_then(Value::as_object)
                .and_then(|m| m.get("marka"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let wynik = synchronizuj_pamiec(sk, &zlacz(profile, agent.as_str()), &agent, &marka)?;
            raport_pamiec += wynik.get("wpisow").and_then(Value::as_i64).unwrap_or(0) as usize;
            raport_tozsamosc += wynik.get("notatki").and_then(Value::as_array).map_or(0, |a| a.len());
        }
    }
    let orzeczenia_jarva = agenci_meta
        .get(PROFIL_TOZSAMOSCI)
        .and_then(Value::as_object)
        .and_then(|m| m.get("orzeczenia"))
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    odswiez_hub_jarva(sk, &orzeczenia_jarva)?;
    for (nazwa, tresc) in [
        (
            "INDEX.md",
            "# Indeks skarbca\n\n_Pusty do pierwszego `jarvo wiedza indeksuj`._\n",
        ),
        (
            "LINT.md",
            "# Lint skarbca\n\n_Jeszcze nie uruchomiono `jarvo wiedza lint`._\n",
        ),
    ] {
        let p = zlacz(&sk.root, nazwa);
        if !p.exists() {
            fs::write(&p, tresc.as_bytes()).map_err(|e| Blad::systemu(e, &p))?;
        }
    }
    let archiwum_txt = if raport_archiwum.is_empty() {
        "nic".to_owned()
    } else {
        raport_archiwum.join(", ")
    };
    sk.dopisz_log(
        "zasiew",
        &format!(
            "huby: {raport_huby} folderów, {raport_agenci} agentów; skille: {raport_skille} zmienionych; docs repo: {raport_docs} plików; pliki profili: {raport_repo} zmienionych; księga błędów: {raport_bledy} nowych albo wymienionych; tożsamość: {raport_tozsamosc} notatek zmienionych; pamięć: {raport_pamiec} nowych wpisów do kompilacji{}",
            if raport_archiwum.is_empty() {
                String::new()
            } else {
                format!("; do archiwum (agent wycofany z floty): {archiwum_txt}")
            }
        ),
    )?;
    let git = sk.git_init()? && sk.punkt_zapisu("zasiew skarbca");
    let mut raport = Map::new();
    raport.insert("huby".to_owned(), Value::from(raport_huby as i64));
    raport.insert("agenci".to_owned(), Value::from(raport_agenci as i64));
    raport.insert("skille".to_owned(), Value::from(raport_skille as i64));
    raport.insert("docs".to_owned(), Value::from(raport_docs as i64));
    raport.insert("repo".to_owned(), Value::from(raport_repo as i64));
    raport.insert("bledy".to_owned(), Value::from(raport_bledy as i64));
    raport.insert(
        "archiwum".to_owned(),
        Value::Array(raport_archiwum.into_iter().map(Value::String).collect()),
    );
    raport.insert("tozsamosc".to_owned(), Value::from(raport_tozsamosc as i64));
    raport.insert("pamiec".to_owned(), Value::from(raport_pamiec as i64));
    raport.insert("git".to_owned(), Value::Bool(git));
    if !ostrzezenia.is_empty() {
        raport.insert(
            "ostrzezenia".to_owned(),
            Value::Array(ostrzezenia.into_iter().map(Value::String).collect()),
        );
    }
    Ok(Value::Object(raport))
}

/// Indeks po zasiewie: pełne odświeżenie, `INDEX.md`, listy hubów i drugi punkt zapisu. Zwraca wiersz podsumowania
/// z `raport` zasiewu. Ostrzeżenia zasiewu i pierwszego przejścia idą do `ostrzezenia`; drugie przejście czyta te same
/// pliki, więc milczy.
pub fn zaindeksuj(
    sk: &Skarbiec,
    ix: &mut Indeks,
    raport: &Value,
    ostrzezenia: &mut dyn FnMut(&str),
) -> Result<String, Blad> {
    for o in raport
        .get("ostrzezenia")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        ostrzezenia(&tekst_pythona(o));
    }
    ix.odswiez(true, ostrzezenia)?;
    let n = indeks::zbuduj_index(sk, ix)?;
    let _ = indeks::odswiez_listy_hubow(sk, ix)?;
    ix.odswiez(false, &mut |_| {})?;
    let _ = sk.punkt_zapisu("zasiew skarbca: indeks");
    let pole = |klucz: &str| raport.get(klucz).map(tekst_pythona).unwrap_or_default();
    let archiwum: Vec<&str> = raport
        .get("archiwum")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Ok(format!(
        "✓ zasiew: {} hubów folderów, {} hubów agentów, {} skilli zmienionych, {} docs, księga błędów {} nowych albo wymienionych, tożsamość {} notatek, pamięć {} nowych wpisów, do archiwum: {}, indeks {n} notatek, git: {}",
        pole("huby"),
        pole("agenci"),
        pole("skille"),
        pole("docs"),
        pole("bledy"),
        pole("tozsamosc"),
        pole("pamiec"),
        if archiwum.is_empty() {
            "nic".to_owned()
        } else {
            archiwum.join(", ")
        },
        if raport.get("git").is_some_and(prawdziwa) {
            "tak"
        } else {
            "nie"
        }
    ))
}

#[cfg(test)]
pub(crate) mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;

    pub(crate) fn skarbiec_testowy(jd: &Path) -> Skarbiec {
        let root = jd.join("knowledge");
        let stan = jd.join("state");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&stan).unwrap();
        Skarbiec::nowy(&root, &stan).unwrap()
    }
    pub(crate) fn zapisz_plik(root: &Path, rel: &str, tekst: &str) {
        let p = root.join(rel);
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(&p, tekst).unwrap();
    }
    fn objekt(pary: &[(&str, Value)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        m
    }
    #[test]
    fn sciezki_jarva_istniejace_katalogi() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        for rel in ["missions", "workspaces", "inbox"] {
            fs::create_dir_all(jd.join(rel)).unwrap();
        }
        let profil = jd.join("profiles").join("jarvo");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil.join(rel)).unwrap();
        }
        let sciezki = sciezki_jarva(&sk, Some(profil.as_path()));
        let etykiety: Vec<&str> = sciezki.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(
            etykiety,
            vec![
                "dane Jarva",
                "skarbiec",
                "misje",
                "robocze",
                "od właściciela",
                "stan (indeks, rozmowy panelu, raporty)",
                "mój profil",
                "pamięć (MEMORY.md, USER.md)",
                "skrypty",
                "rutyny (jobs.json, raporty)",
            ]
        );
        assert!(
            sciezki
                .iter()
                .any(|(e, p)| e.as_str() == "skarbiec" && p == &as_posix(&sk.root))
        );
        let bez_profilu = sciezki_jarva(&sk, None);
        assert_eq!(bez_profilu.len(), 6);
    }
    #[test]
    fn zasiej_mape_jarva_i_idempotencja() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        for rel in ["missions", "workspaces", "inbox"] {
            fs::create_dir_all(jd.join(rel)).unwrap();
        }
        fs::create_dir_all(jd.join("inbox")).unwrap();
        let profil = jd.join("profiles").join("jarvo");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil.join(rel)).unwrap();
        }
        zapisz_plik(
            jd,
            "profiles/jarvo/cron/jobs.json",
            r#"{"jobs":[{"name":"Jarvo job","schedule":{"kind":"cron","expr":"50 7 * * *"},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            jd,
            "profiles/web/cron/jobs.json",
            r#"{"jobs":[{"name":"Web job","schedule":{"kind":"interval","minutes":10},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            &sk.root,
            "fleet/arsenal.md",
            "## Zasoby\n- GPU\n- Konto\n\n## Inne\n- Nie\n",
        );
        let katalog = jd.join("build/wiedza/tozsamosc");
        zapisz_plik(
            &katalog,
            "MAPA.md",
            "# Mapa\n## Kim jestem\n<!-- Jarvo:RDZEN -->\n- rdzeń Jarva\n<!-- /Jarvo:RDZEN -->\ntekst repo\n\
## Zespół\nopis zespołu\n## Co mogę\nopis\n## Gdzie co jest\nopis\n## Kiedy\nopis\n",
        );
        zapisz_plik(&katalog, "MAPA-nakladka.md", "## Kim jestem\nnakładka Jarva\n");
        zapisz_plik(
            &katalog,
            "zrodla.json",
            r#"{"MAPA.md":{"zmieniono":"2026-01-02"},"MAPA-nakladka.md":{"zmieniono":"2026-01-03"}}"#,
        );
        let fleet = objekt(&[(
            "agents",
            json!([{
                "name": "jarvo-web",
                "short": "Web",
                "handle": "web",
                "description": "  Agent   web ",
                "emoji": "🌐",
                "skills": [{"name": "intake"}],
                "shared_skills": [{"name": "graf"}],
                "external_skills": ["ext"]
            }]),
        )]);
        let agenci_meta = objekt(&[("jarvo-web", json!({"hub": "agenci/jarvo-web/_hub-web", "short": "Web"}))]);
        let profile = jd.join("profiles");
        assert!(
            zasiej_mape(
                &sk,
                Some(katalog.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
        let n = sk.wczytaj("jarvo/jak działa jarvo").unwrap();
        assert_eq!(n.fm.get("typ"), Some(&Value::String("tozsamosc".to_owned())));
        assert_eq!(n.fm.get("sekcje"), Some(&Value::Bool(true)));
        assert_eq!(
            n.fm.get("plik"),
            Some(&Value::String("profiles/jarvo/MAPA.md".to_owned()))
        );
        assert_eq!(n.fm.get("zmieniono"), Some(&Value::String("2026-01-03".to_owned())));
        let d = dzis();
        let tresc = &n.tresc;
        assert!(tresc.starts_with("# Jarvo od A do Z\n"));
        assert!(tresc.contains("- rdzeń Jarva"));
        assert!(!tresc.contains("Jarvo:RDZEN"));
        assert!(tresc.contains("tekst repo\n\nnakładka Jarva"));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN agenci -->\n_Stan z fleet.yaml, {d}._\n- 🌐 [[agenci/jarvo-web/_hub-web|Web]] (`jarvo-web`, `@web`): Agent web\n<!-- /Jarvo:GEN agenci -->"
        )));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN skille -->\n_Stan z fleet.yaml i skille profili, {d}._\n- Web (3): własne: `intake`; wspólne: `graf`; zewnętrzne: `ext`\n<!-- /Jarvo:GEN skille -->"
        )));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN arsenal -->\n_Stan z `fleet/arsenal`, {d}._\n- GPU\n- Konto\n<!-- /Jarvo:GEN arsenal -->"
        )));
        assert!(tresc.contains(&format!("_Stan z tej instalacji, {d}._")));
        assert!(tresc.contains(&format!("- skarbiec: `{}`", as_posix(&sk.root))));
        let profil_rzecz = sk.root.parent().unwrap().join("profiles").join("jarvo");
        assert!(tresc.contains(&format!("- mój profil: `{}`", as_posix(&profil_rzecz))));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN harmonogram -->\n_Stan z rutyn Hermesa (cron/jobs.json) i timerów systemd, {d}._\n- co 10 min: Web job (`web`, panel)\n- codziennie 07:50: Jarvo job (`jarvo`, panel)\n"
        )));
        assert!(tresc.ends_with("\n## Powiązane\n- hub: [[jarvo/_hub-jarvo|Jarvo]]\n"));
        assert!(
            !zasiej_mape(
                &sk,
                Some(katalog.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
        let brak = jd.join("brak");
        assert!(
            !zasiej_mape(
                &sk,
                Some(brak.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
    }
    #[test]
    fn zasiej_mape_agentow_i_pomijanie_spoza_floty() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        let katalog = jd.join("build/wiedza/tozsamosc");
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/MAPA.md",
            "## Kim jestem\n<!-- Jarvo:RDZEN -->\n- rdzeń web\n<!-- /Jarvo:RDZEN -->\n## Gdzie co jest\nopis\n## Kiedy\nopis\n",
        );
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/MAPA-nakladka.md",
            "## Kim jestem\nnakładka web\n",
        );
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/zrodla.json",
            r#"{"MAPA.md":{"zmieniono":"2026-02-03","plik":"profiles/jarvo-web/MAPA.md"}}"#,
        );
        zapisz_plik(&katalog, "agenci/jarvo-inny/MAPA.md", "## Kim jestem\nobcy\n");
        let profil_web = jd.join("profiles/jarvo-web");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil_web.join(rel)).unwrap();
        }
        zapisz_plik(
            jd,
            "profiles/jarvo-web/cron/jobs.json",
            r#"{"jobs":[{"name":"Web job","schedule":{"kind":"interval","minutes":5},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            jd,
            "profiles/jarvo-inny/cron/jobs.json",
            r#"{"jobs":[{"name":"Inny job","schedule":{"kind":"interval","minutes":1},"enabled":true,"deliver":"local"}]}"#,
        );
        let agenci_meta = objekt(&[("jarvo-web", json!({"hub": "agenci/jarvo-web/_hub-web", "short": "Web"}))]);
        let profile = jd.join("profiles");
        assert_eq!(
            zasiej_tozsamosc_agentow(
                &sk,
                Some(katalog.as_path()),
                Some(profile.as_path()),
                Some(&agenci_meta),
                &mut Vec::new()
            )
            .unwrap()
            .len(),
            1
        );
        let n = sk.wczytaj("agenci/jarvo-web/jak działa web").unwrap();
        assert_eq!(n.fm.get("sekcje"), Some(&Value::Bool(true)));
        assert_eq!(
            n.fm.get("plik"),
            Some(&Value::String("profiles/jarvo-web/MAPA.md".to_owned()))
        );
        assert_eq!(n.fm.get("zmieniono"), Some(&Value::String("2026-02-03".to_owned())));
        let d = dzis();
        assert!(n.tresc.starts_with("# Web od A do Z\n"));
        assert!(n.tresc.contains("- rdzeń web\n\nnakładka web"));
        assert!(n.tresc.contains(&format!("_Stan z tej instalacji, {d}._")));
        let profil_web_rzecz = sk.root.parent().unwrap().join("profiles").join("jarvo-web");
        assert!(
            n.tresc
                .contains(&format!("- mój profil: `{}`", as_posix(&profil_web_rzecz)))
        );
        assert!(n.tresc.contains(&format!(
            "<!-- Jarvo:GEN harmonogram -->\n_Stan z rutyn Hermesa (cron/jobs.json), {d}._\n- co 5 min: Web job (`jarvo-web`, panel)\n<!-- /Jarvo:GEN harmonogram -->"
        )));
        assert!(!n.tresc.contains("Inny job"));
        assert!(n.tresc.ends_with("- hub: [[agenci/jarvo-web/_hub-web|Web]]\n"));
        assert!(!sk.istnieje("agenci/jarvo-inny/jak działa inny").unwrap());
        assert_eq!(
            zasiej_tozsamosc_agentow(
                &sk,
                Some(katalog.as_path()),
                Some(profile.as_path()),
                Some(&agenci_meta),
                &mut Vec::new()
            )
            .unwrap()
            .len(),
            0
        );
    }
    #[test]
    fn zasiew_przechodzi_przez_notatke_ze_zlym_utf8() {
        let temp = Katalog::nowy();
        let sk = skarbiec_testowy(temp.sciezka());
        let args = json!({"fleet": {"agents": [{"name": "jarvo-web", "short": "Web", "description": "Agent web."}]}});
        zasiej(&sk, &args).unwrap();
        for rel in ["_hub-skarbiec", "agenci/jarvo-web/_hub-web", "jarvo/_hub-jarvo"] {
            let p = sk.plik(rel).unwrap();
            let mut dane = fs::read(&p).unwrap();
            dane.extend(b"\nr\xeaczny dopisek\n");
            fs::write(&p, dane).unwrap();
        }
        zasiej(&sk, &args).unwrap();
        let hub = czytaj_tekst_zastepczo(&sk.plik("agenci/jarvo-web/_hub-web").unwrap()).unwrap();
        assert!(hub.contains("czny dopisek"), "{hub}");
    }

    fn md(katalog: &Path) -> Vec<String> {
        let mut out = Vec::new();
        zbierz_md(katalog, katalog, &mut out, &mut Vec::new());
        out
    }

    #[test]
    fn nieczytelne_docs_nie_kasuja_kopii_w_skarbcu() {
        let temp = Katalog::nowy();
        let (docs, cel) = (temp.sciezka().join("docs"), temp.sciezka().join("cel"));
        zapisz_plik(&cel, "OPIS.md", "# Dawny\n");
        // plik w miejscu katalogu: `read_dir` się nie udaje
        fs::write(&docs, "x").unwrap();
        let mut ostrzezenia = Vec::new();
        assert_eq!(kopiuj_docs(&docs, &cel, &mut ostrzezenia), 0);
        assert_eq!(
            (md(&cel), ostrzezenia.len()),
            (vec!["OPIS.md".to_owned()], 1),
            "{ostrzezenia:?}"
        );
        fs::remove_file(&docs).unwrap();
        zapisz_plik(&docs, "NOWY.md", "# Nowy\n");
        #[cfg(unix)]
        {
            // wpis, którego nie da się sprawdzić (pętla dowiązań): kopiuje resztę, niczego nie kasuje
            std::os::unix::fs::symlink("OPIS.md", docs.join("OPIS.md")).unwrap();
            assert_eq!(kopiuj_docs(&docs, &cel, &mut Vec::new()), 1);
            assert_eq!(md(&cel), ["NOWY.md", "OPIS.md"]);
            fs::remove_file(docs.join("OPIS.md")).unwrap();
        }
        assert_eq!(kopiuj_docs(&docs, &cel, &mut Vec::new()), 1);
        assert_eq!(md(&cel), ["NOWY.md"], "po pełnym odczycie dawny dokument znika");
    }

    #[test]
    fn nieczytelne_repo_nie_kasuje_lustra() {
        let temp = Katalog::nowy();
        let sk = skarbiec_testowy(temp.sciezka());
        let lustro = sk.root.join(LUSTRO_REPO);
        let repo = temp.sciezka().join("repo");
        zapisz_plik(&repo, "profiles/jarvo-web/SOUL.md", "# Web\n");
        zapisz_plik(&repo, "shared/zasady.md", "# Zasady\n");
        zasiej_lustro(&sk, &repo, &mut Vec::new()).unwrap();
        let wszystkie = ["profiles/jarvo-web/SOUL.md", "shared/zasady.md"];
        assert_eq!(md(&lustro), wszystkie);

        let plik = temp.sciezka().join("plik");
        fs::write(&plik, "x").unwrap();
        for zle in [temp.sciezka().join("nie-ma"), plik] {
            let mut ostrzezenia = Vec::new();
            let (zmienione, w_lustrze) = zasiej_lustro(&sk, &zle, &mut ostrzezenia).unwrap();
            assert_eq!(
                (zmienione, w_lustrze.len(), ostrzezenia.len()),
                (0, 2, 1),
                "{ostrzezenia:?}"
            );
            assert_eq!(md(&lustro), wszystkie);
        }
        #[cfg(unix)]
        {
            fs::remove_dir_all(repo.join("profiles")).unwrap();
            std::os::unix::fs::symlink("profiles", repo.join("profiles")).unwrap();
            zasiej_lustro(&sk, &repo, &mut Vec::new()).unwrap();
            assert_eq!(md(&lustro), wszystkie);
            fs::remove_file(repo.join("profiles")).unwrap();
        }
        let _ = fs::remove_dir_all(repo.join("profiles"));
        zasiej_lustro(&sk, &repo, &mut Vec::new()).unwrap();
        assert_eq!(
            md(&lustro),
            ["shared/zasady.md"],
            "po pełnym odczycie dawna kopia znika"
        );
    }

    #[test]
    fn wpisy_floty_bez_nazwy_sa_pomijane() {
        let temp = Katalog::nowy();
        let sk = skarbiec_testowy(temp.sciezka());
        let args = json!({"fleet": {"agents": [{
            "name": "jarvo-web",
            "skills": [{"description": "bez nazwy"}, {"name": 5}, {"name": "", "path": "x"}, {"name": "intake"}],
            "shared_skills": [{"description": "bez nazwy"}],
            "mcp": [{"trust": "low"}, {"name": null}, {"name": "github"}],
            "evals": [{"bez": "id"}, {"id": "e1"}, {"id": 7}],
        }]}});
        zasiej(&sk, &args).unwrap();
        let hub = czytaj_tekst_zastepczo(&sk.plik("agenci/jarvo-web/_hub-web").unwrap()).unwrap();
        assert!(
            hub.contains("- skille (1):\n- [[fleet/skille/intake|intake]]: \n- skrypty:"),
            "{hub}"
        );
        assert!(hub.contains("- serwery MCP: `github`\n"), "{hub}");
        assert!(hub.contains("- evals (2): `e1`, `7`"), "{hub}");
        assert_eq!(md(&sk.root.join(SKILLE)), ["intake.md"]);
    }

    #[test]
    fn tozsamosc_agenta_z_pustym_wpisem_stanu_powstaje() {
        for (wpis, ile) in [(Value::Null, 1), (json!(false), 1), (json!(""), 1), (json!(5), 0)] {
            let temp = Katalog::nowy();
            let sk = skarbiec_testowy(temp.sciezka());
            let katalog = temp.sciezka().join("tozsamosc");
            zapisz_plik(&katalog, "agenci/jarvo-web/MAPA.md", "## Kim jestem\nweb\n");
            let meta = objekt(&[("jarvo-web", wpis.clone())]);
            let zapisane = zasiej_tozsamosc_agentow(&sk, Some(&katalog), None, Some(&meta), &mut Vec::new()).unwrap();
            assert_eq!(zapisane.len(), ile, "{wpis}: {zapisane:?}");
        }
    }
}
