//! Porządki skarbca (`archiwizuj`, `przenies`, `streszczenie`, `napraw-huby`) i domyślny katalog skarbca
//! z `wiedza/wiedza.py`.

use jarvo_fundament::wspolne::HUB_LINIA_RE;
pub(crate) use jarvo_fundament::wspolne::{norm, zbierz_pliki};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;

use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, Blokada, FOLDERY_SKARBCA, KOLEJNOSC_TOZSAMOSCI, LUSTRO_REPO, MAX_STRESZCZENIA_HUBA, SUROWE, Skarbiec,
    TOZSAMOSC, WEKTORY_CZAS_ZAPISU_S, as_posix, bez_gen, czytaj_tekst_zastepczo, dzis, folder_info, hub_folder,
    podziel, sklej, wartosc_str_or_empty, wstaw_streszczenie, zamien_plik, zawiera_sekret,
};
use jarvo_skarbiec::wektory::KlientWektorow;

static POWIAZANE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## Powiązane[ \t]*\n").expect("POWIAZANE_RE"));

#[derive(Debug, Clone)]
pub(crate) struct WynikPorzadkow {
    pub pola: Map<String, Value>,
    pub mapa: Vec<(String, String)>,
}

pub(crate) fn przepisz_linki<F: Fn(&str) -> Option<String>>(
    text: &str,
    cele: &HashMap<String, String>,
    rozwiaz: F,
    znane_po: &HashMap<String, String>,
) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut ostatni = 0usize;
    let mut ile = 0usize;
    for caps in jarvo_skarbiec::skarbiec::LINK_RE.captures_iter(text) {
        let Some(cale) = caps.get(0) else {
            continue;
        };
        out.push_str(&text[ostatni..cale.start()]);
        let cel_raw = caps.get(1).map_or("", |m| m.as_str()).trim();
        let cel = cel_raw.strip_suffix(".md").unwrap_or(cel_raw);
        let stara = rozwiaz(cel);
        let nowa = stara.as_ref().and_then(|s| cele.get(s));
        let mut zmieniono = false;
        if let Some(nowa) = nowa {
            let zostaw = !cel.contains('/') && znane_po.get(cel) == Some(nowa);
            if !zostaw {
                ile += 1;
                let anchor = caps.get(2).map_or("", |m| m.as_str());
                let etykieta = match caps.get(3) {
                    Some(m) => format!("|{}", m.as_str()),
                    None => String::new(),
                };
                out.push_str(&format!("[[{nowa}{anchor}{etykieta}]]"));
                zmieniono = true;
            }
        }
        if !zmieniono {
            out.push_str(cale.as_str());
        }
        ostatni = cale.end();
    }
    out.push_str(&text[ostatni..]);
    (out, ile)
}

pub(crate) fn hub_notatki(sk: &Skarbiec, rel: &str) -> Result<Option<String>, Blad> {
    let Some((katalog, _)) = rel.rsplit_once('/') else {
        return Ok(None);
    };
    let gora = rel.split('/').next().unwrap_or(rel);
    let d = sk.root.join(katalog);
    if d.is_dir()
        && let Ok(wpisy) = fs::read_dir(&d)
    {
        let mut huby: Vec<String> = wpisy
            .flatten()
            .filter_map(|w| {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with("_hub-") && nazwa.ends_with(".md") {
                    Some(nazwa[..nazwa.len() - 3].to_owned())
                } else {
                    None
                }
            })
            .collect();
        huby.sort();
        if let Some(h) = huby.first() {
            return Ok(Some(format!("{katalog}/{h}")));
        }
    }
    if let Some((hub, _)) = hub_folder(gora) {
        let rel_hub = format!("{gora}/{hub}");
        if sk.istnieje(&rel_hub)? {
            return Ok(Some(rel_hub));
        }
    }
    Ok(None)
}

pub(crate) fn popraw_hub(
    sk: &Skarbiec,
    rel: &str,
    tekst: &str,
    znane: Option<&HashMap<String, String>>,
    zbior: Option<&HashSet<String>>,
    stary_hub: &str,
) -> Result<String, Blad> {
    let gora = rel.split('/').next().unwrap_or(rel);
    if rel.rsplit('/').next().unwrap_or(rel).starts_with("_hub-")
        || SUROWE.iter().any(|p| rel.starts_with(p))
        || rel.starts_with(&format!("{TOZSAMOSC}/"))
        || KOLEJNOSC_TOZSAMOSCI.contains(&rel)
    {
        return Ok(tekst.to_owned());
    }
    let Some(hub) = hub_notatki(sk, rel)? else {
        return Ok(tekst.to_owned());
    };
    let (_fm, body) = podziel(tekst);
    let naglowek = &tekst[..tekst.len() - body.len()];
    let lokalne = if zbior.is_none() || znane.is_none() {
        Some(sk.mapa())
    } else {
        None
    };
    let (zb, zn) = match (zbior, znane, lokalne.as_ref()) {
        (Some(z), Some(k), _) => (z, k),
        (_, _, Some((z, k))) => (z, k),
        _ => unreachable!(),
    };
    let rozw = |c: &str| -> String {
        let cel = c.trim();
        let cel_bez = cel.strip_suffix(".md").unwrap_or(cel);
        sk.rozwiaz(cel_bez, Some(zn), Some(zb))
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| c.trim().to_owned())
    };
    let body_bez_gen = bez_gen(&body);
    let reczne: Vec<String> = jarvo_skarbiec::skarbiec::LINK_RE
        .captures_iter(&body_bez_gen)
        .map(|c| rozw(c.get(1).map_or("", |m| m.as_str())))
        .collect();
    if reczne
        .iter()
        .any(|c| c.starts_with(&format!("{gora}/")) && c.rsplit('/').next().unwrap_or(c.as_str()).starts_with("_hub-"))
    {
        return Ok(tekst.to_owned());
    }
    type LiniaHuba = (usize, usize, String, String, Option<String>, Option<String>);
    let linie: Vec<LiniaHuba> = HUB_LINIA_RE
        .captures_iter(&body)
        .filter_map(|c| {
            let m = c.get(0)?;
            Some((
                m.start(),
                m.end(),
                c.get(1).map_or("", |x| x.as_str()).to_owned(),
                c.get(2).map_or("", |x| x.as_str()).to_owned(),
                c.get(3).map(|x| x.as_str().to_owned()),
                c.get(4).map(|x| x.as_str().to_owned()),
            ))
        })
        .collect();
    let wybrany = (if !stary_hub.is_empty() {
        linie.iter().find(|x| rozw(&x.3).as_str() == stary_hub)
    } else {
        None
    })
    .or_else(|| linie.first());
    let Some(m) = wybrany else {
        if let Some(pow) = POWIAZANE_RE.find(&body) {
            let mut out = String::new();
            out.push_str(naglowek);
            out.push_str(&body[..pow.end()]);
            out.push_str(&format!("- hub: [[{hub}]]\n"));
            out.push_str(&body[pow.end()..]);
            return Ok(out);
        }
        return Ok(tekst.to_owned());
    };
    let dawny = rozw(&m.3);
    let etykieta = if m.5.is_some() {
        format!("|{}", sk.wczytaj(&hub)?.tytul)
    } else {
        String::new()
    };
    let anchor = m.4.as_deref().unwrap_or("");
    let mut linia = format!("{}[[{hub}{anchor}{etykieta}]]", m.2);
    let inne = reczne
        .iter()
        .filter(|c| c.split('/').next() != Some(gora) && c.as_str() != dawny.as_str())
        .count();
    if inne == 0 && dawny.split('/').next() != Some(gora) {
        linia.push_str(&format!("\n- [[{dawny}]]"));
    }
    let mut out = String::new();
    out.push_str(naglowek);
    out.push_str(&body[..m.0]);
    out.push_str(&linia);
    out.push_str(&body[m.1..]);
    Ok(out)
}

pub(crate) fn napraw_huby(sk: &Skarbiec) -> Result<WynikPorzadkow, Blad> {
    let (zbior, znane) = sk.mapa();
    let mut rels: Vec<String> = zbior.iter().cloned().collect();
    rels.sort();
    let mut sprawdzone = 0i64;
    let mut poprawione = 0i64;
    let mut notatki: Vec<Value> = Vec::new();
    for rel in rels {
        if SUROWE.iter().any(|p| rel.starts_with(p))
            || rel.rsplit('/').next().unwrap_or(rel.as_str()).starts_with("_hub-")
        {
            continue;
        }
        let p = sk.plik(&rel)?;
        let tekst = czytaj_tekst_zastepczo(&p)?;
        sprawdzone += 1;
        let nowy = popraw_hub(sk, &rel, &tekst, Some(&znane), Some(&zbior), "")?;
        if nowy != tekst {
            sk.zapisz_plik(&rel, &nowy)?;
            poprawione += 1;
            notatki.push(Value::String(rel));
        }
    }
    let mut pola = Map::new();
    pola.insert("sprawdzone".to_owned(), Value::from(sprawdzone));
    pola.insert("poprawione".to_owned(), Value::from(poprawione));
    pola.insert("notatki".to_owned(), Value::Array(notatki));
    Ok(WynikPorzadkow { pola, mapa: Vec::new() })
}

pub(crate) fn przenies_notatki(
    sk: &Skarbiec,
    mapa: &[(String, String)],
    fm_dodaj: Option<&HashMap<String, Map<String, Value>>>,
    przekieruj: Option<&HashMap<String, String>>,
    pliki: Option<&HashMap<String, String>>,
) -> Result<WynikPorzadkow, Blad> {
    let (zbior, znane) = sk.mapa();
    let mut bledy: Vec<String> = Vec::new();
    let mut liczba_nowych: HashMap<&str, usize> = HashMap::new();
    for (_, nowa) in mapa {
        *liczba_nowych.entry(nowa.as_str()).or_insert(0) += 1;
    }
    for (stara, nowa) in mapa {
        if !zbior.contains(stara) {
            bledy.push(format!("nie ma notatki `{stara}`"));
        } else if sk.istnieje(nowa)? || liczba_nowych.get(nowa.as_str()).copied().unwrap_or(0) > 1 {
            bledy.push(format!("`{nowa}` już istnieje"));
        } else if let Err(e) = sk.plik(nowa) {
            bledy.push(format!("{e}"));
        }
    }
    if !bledy.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nic nie przeniesione: {}", bledy.join("; ")),
        ));
    }
    let mut cele: HashMap<String, String> = HashMap::new();
    for (stara, nowa) in mapa {
        let cel = przekieruj
            .and_then(|p| p.get(stara))
            .cloned()
            .unwrap_or_else(|| nowa.clone());
        cele.insert(stara.clone(), cel);
    }
    let mut stare_huby: HashMap<String, String> = HashMap::new();
    for (stara, nowa) in mapa {
        stare_huby.insert(nowa.clone(), hub_notatki(sk, stara)?.unwrap_or_default());
    }
    for (stara, nowa) in mapa {
        let p = sk.plik(stara)?;
        let mut tekst = czytaj_tekst_zastepczo(&p)?;
        if let Some(dodaj) = fm_dodaj.and_then(|m| m.get(stara))
            && !dodaj.is_empty()
        {
            let (mut fm, body) = podziel(&tekst);
            for (k, v) in dodaj {
                fm.insert(k.clone(), v.clone());
            }
            tekst = sklej(&fm, &body);
        }
        sk.zapisz_plik(nowa, &tekst)?;
    }
    if let Some(pliki) = pliki {
        for (stara, nowa) in pliki {
            let cel = sk.root.join(nowa);
            if let Some(parent) = cel.parent() {
                fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
            }
            zamien_plik(&sk.root.join(stara), &cel)?;
        }
    }
    let mut katalogi: HashSet<PathBuf> = HashSet::new();
    let mut stare_nazwy: Vec<&String> = mapa.iter().map(|(s, _)| s).collect();
    if let Some(pliki) = pliki {
        stare_nazwy.extend(pliki.keys());
    }
    for stara in stare_nazwy {
        let baza = stara.strip_suffix(".md").unwrap_or(stara.as_str());
        let p = sk.root.join(format!("{baza}.md"));
        if p.is_file() {
            let _ = fs::remove_file(&p);
        }
        if let Some(parent) = p.parent() {
            katalogi.insert(parent.to_path_buf());
        }
    }
    let mut kats: Vec<PathBuf> = katalogi.into_iter().collect();
    kats.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for mut d in kats {
        while d != sk.root && d.is_dir() && fs::read_dir(&d).map(|mut it| it.next().is_none()).unwrap_or(false) {
            if fs::remove_dir(&d).is_err() {
                break;
            }
            match d.parent() {
                Some(p) => d = p.to_path_buf(),
                None => break,
            }
        }
    }
    let klucze: HashSet<&str> = mapa.iter().map(|(s, _)| s.as_str()).collect();
    let mut po: BTreeSet<String> = zbior.iter().filter(|r| !klucze.contains(r.as_str())).cloned().collect();
    for (_, nowa) in mapa {
        po.insert(nowa.clone());
    }
    let mut znane_po: HashMap<String, String> = HashMap::new();
    for rel in &po {
        let nazwa = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
        znane_po.entry(nazwa).or_insert_with(|| rel.clone());
    }
    let mapa_lookup: HashMap<&str, &str> = mapa.iter().map(|(s, n)| (s.as_str(), n.as_str())).collect();
    let po_zbior: HashSet<String> = po.iter().cloned().collect();
    let rozwiaz = |c: &str| -> Option<String> {
        if mapa_lookup.contains_key(c) {
            Some(c.to_owned())
        } else {
            sk.rozwiaz(c, Some(&znane), Some(&zbior)).ok().flatten()
        }
    };
    let przeniesione: HashSet<&str> = mapa.iter().map(|(_, n)| n.as_str()).collect();
    let mut notatek_z_linkami = 0i64;
    let mut linkow = 0i64;
    let mut huby = 0i64;
    for rel in &po {
        if rel.starts_with(&format!("{LUSTRO_REPO}/")) {
            continue;
        }
        let p = sk.plik(rel)?;
        let tekst = czytaj_tekst_zastepczo(&p)?;
        let (mut nowy, mut ile) = przepisz_linki(&tekst, &cele, rozwiaz, &znane_po);
        if przeniesione.contains(rel.as_str()) {
            let stary_hub = stare_huby.get(rel).cloned().unwrap_or_default();
            let stary_hub_cel = cele.get(&stary_hub).cloned().unwrap_or(stary_hub);
            let poprawiona = popraw_hub(sk, rel, &nowy, Some(&znane_po), Some(&po_zbior), &stary_hub_cel)?;
            if poprawiona != nowy {
                nowy = poprawiona;
                ile += 1;
                huby += 1;
            }
        }
        let (mut fm, body) = podziel(&nowy);
        let zast = norm(&wartosc_str_or_empty(&fm, "zastapiona_przez"));
        if let Some(nowa_cel) = cele.get(&zast) {
            fm.insert("zastapiona_przez".to_owned(), Value::String(nowa_cel.clone()));
            nowy = sklej(&fm, &body);
            ile += 1;
        }
        if nowy != tekst {
            sk.zapisz_plik(rel, &nowy)?;
            notatek_z_linkami += 1;
            linkow += ile as i64;
        }
    }
    let mut pola = Map::new();
    pola.insert(
        "przeniesione".to_owned(),
        Value::from((mapa.len() + pliki.map_or(0, |p| p.len())) as i64),
    );
    pola.insert("notatek_z_linkami".to_owned(), Value::from(notatek_z_linkami));
    pola.insert("linkow".to_owned(), Value::from(linkow));
    pola.insert("huby".to_owned(), Value::from(huby));
    Ok(WynikPorzadkow {
        pola,
        mapa: mapa.to_vec(),
    })
}

pub(crate) fn chronione(rel: &str) -> Option<&'static str> {
    let gora = rel.split('/').next().unwrap_or(rel);
    if folder_info(rel).is_some()
        || hub_folder(gora).is_some_and(|(hub, _)| rel == format!("{gora}/{hub}").as_str())
        || rel == "_hub-skarbiec"
    {
        return Some("folderu skarbca ani jego huba nie ruszam (foldery są stałe)");
    }
    if rel.starts_with("zrodla/") || rel.starts_with("skrzynka/") || gora == "zrodla" || gora == "skrzynka" {
        return Some("źródła i szkice nie są wiedzą (archiwizuję notatki)");
    }
    if gora == TOZSAMOSC {
        return Some("tożsamość Jarva generuje zasiew (zmiana przez repo albo pamięć)");
    }
    if gora == ARCHIWUM {
        return Some("już w archiwum");
    }
    None
}

pub(crate) fn archiwizuj(
    sk: &Skarbiec,
    sciezki: &[String],
    powod: &str,
    zastapiona_przez: &str,
) -> Result<WynikPorzadkow, Blad> {
    let powod = powod.split_whitespace().collect::<Vec<_>>().join(" ");
    if powod.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "podaj powód (--powod)"));
    }
    let nastepca = norm(zastapiona_przez);
    let mut notatki: Vec<String> = Vec::new();
    let mut zalaczniki: HashMap<String, String> = HashMap::new();
    let wszystkie = sk.pliki();
    let mut bledy: Vec<String> = Vec::new();
    for s_raw in sciezki {
        let s = norm(s_raw);
        if let Some(blad) = chronione(&s) {
            bledy.push(format!("`{s}`: {blad}"));
            continue;
        }
        let katalog = sk.root.join(&s);
        if katalog.is_dir() {
            let prefiks = format!("{s}/");
            for r in &wszystkie {
                if r.starts_with(&prefiks) {
                    notatki.push(r.clone());
                }
            }
            let mut pliki = Vec::new();
            zbierz_pliki(&katalog, &mut pliki)?;
            pliki.sort_by_key(|p| tekst_sciezki(p));
            for p in pliki {
                let nazwa = p.file_name().and_then(OsStr::to_str).unwrap_or("");
                if nazwa.ends_with(".md") {
                    continue;
                }
                let r = as_posix(p.strip_prefix(&sk.root).unwrap_or(p.as_path()));
                zalaczniki.insert(r.clone(), format!("{ARCHIWUM}/{r}"));
            }
        } else if sk.istnieje(&s)? {
            notatki.push(s);
        } else {
            bledy.push(format!("`{s}`: nie ma takiej notatki ani katalogu"));
        }
    }
    let mut widziane: HashSet<String> = HashSet::new();
    notatki.retain(|n| widziane.insert(n.clone()));
    if !nastepca.is_empty()
        && (notatki.contains(&nastepca) || nastepca.starts_with(&format!("{ARCHIWUM}/")) || !sk.istnieje(&nastepca)?)
    {
        bledy.push(format!(
            "następca `{nastepca}` musi być istniejącą notatką spoza archiwum i spoza archiwizowanych"
        ));
    }
    if !bledy.is_empty() {
        let razem = sciezki.len() + usize::from(!nastepca.is_empty());
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "nic nie zarchiwizowane, popraw {} z {razem}: {}",
                bledy.len(),
                bledy.join("; ")
            ),
        ));
    }
    if notatki.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "nic do archiwizacji (katalog bez notatek)",
        ));
    }
    let mut fm = Map::new();
    fm.insert("status".to_owned(), Value::String("wycofana".to_owned()));
    fm.insert("wycofano".to_owned(), Value::String(dzis()));
    fm.insert("powod".to_owned(), Value::String(powod));
    if !nastepca.is_empty() {
        fm.insert("zastapiona_przez".to_owned(), Value::String(nastepca.clone()));
    }
    let mapa: Vec<(String, String)> = notatki.iter().map(|s| (s.clone(), format!("{ARCHIWUM}/{s}"))).collect();
    let mut fm_dodaj: HashMap<String, Map<String, Value>> = HashMap::new();
    for s in &notatki {
        fm_dodaj.insert(s.clone(), fm.clone());
    }
    let przekieruj: Option<HashMap<String, String>> = if nastepca.is_empty() {
        None
    } else {
        let mut m = HashMap::new();
        for s in &notatki {
            m.insert(s.clone(), nastepca.clone());
        }
        Some(m)
    };
    przenies_notatki(sk, &mapa, Some(&fm_dodaj), przekieruj.as_ref(), Some(&zalaczniki))
}

pub(crate) fn przenies(sk: &Skarbiec, sciezka: &str, folder: &str) -> Result<WynikPorzadkow, Blad> {
    let s = norm(sciezka);
    let folder = norm(folder);
    if let Some(blad) = chronione(&s) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("`{s}`: {blad}")));
    }
    if !sk.istnieje(&s)? {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("nie ma notatki `{s}`")));
    }
    if s.rsplit('/').next().unwrap_or(s.as_str()).starts_with("_hub-") {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "hubów nie przenoszę (hub agenta przenosi zasiew razem z jego katalogiem)",
        ));
    }
    let gora = folder.split('/').next().unwrap_or(folder.as_str());
    let zabronione = [ARCHIWUM, TOZSAMOSC, "zrodla", "skrzynka"];
    let dozwolone = folder_info(gora).is_some()
        && !gora.is_empty()
        && !zabronione.contains(&gora)
        && (!folder.contains('/') || sk.root.join(&folder).is_dir());
    if !dozwolone {
        let lista = FOLDERY_SKARBCA
            .iter()
            .map(|f| f.nazwa)
            .filter(|f| !f.is_empty() && !zabronione.contains(f))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "`{folder}` nie jest folderem notatek (dozwolone: {lista} albo istniejący podkatalog, np. agenci/jarvo-web)"
            ),
        ));
    }
    let nowa = format!("{folder}/{}", s.rsplit('/').next().unwrap_or(s.as_str()));
    if nowa == s {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("`{s}` już jest w `{folder}/`"),
        ));
    }
    przenies_notatki(sk, &[(s, nowa)], None, None, None)
}

pub(crate) fn hub_do_streszczenia(sk: &Skarbiec, hub: &str) -> Result<String, Blad> {
    let s = norm(hub);
    if let Some((h, _)) = hub_folder(&s) {
        return Ok(if s.is_empty() { h.to_owned() } else { format!("{s}/{h}") });
    }
    if sk.istnieje(&s)? && s.rsplit('/').next().unwrap_or(s.as_str()).starts_with("_hub-") {
        return Ok(s);
    }
    if !s.is_empty() && sk.root.join(&s).is_dir() {
        let mut huby: Vec<String> = Vec::new();
        if let Ok(wpisy) = fs::read_dir(sk.root.join(&s)) {
            for w in wpisy.flatten() {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with("_hub-") && nazwa.ends_with(".md") {
                    huby.push(sk.rel(&w.path()));
                }
            }
        }
        huby.sort();
        if huby.len() == 1 {
            return Ok(huby.remove(0));
        }
    }
    if !s.contains('/') && s.starts_with("_hub-") {
        let (_, znane) = sk.mapa();
        if let Some(r) = znane.get(&s) {
            return Ok(r.clone());
        }
    }
    let lista = FOLDERY_SKARBCA
        .iter()
        .filter(|f| !f.nazwa.is_empty() && !f.hub.is_empty())
        .map(|f| f.nazwa)
        .collect::<Vec<_>>()
        .join(", ");
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("nie znam huba `{hub}` (podaj ścieżkę huba albo folder: {lista})"),
    ))
}

pub(crate) fn streszczenie(sk: &Skarbiec, hub: &str, tekst: &str) -> Result<String, Blad> {
    let rel = hub_do_streszczenia(sk, hub)?;
    let surowy = tekst.replace("\r\n", "\n");
    let surowy = surowy.trim();
    let tekst = jarvo_fundament::tekst::linie(surowy)
        .into_iter()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n");
    if tekst.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "streszczenie jest puste"));
    }
    let dl = tekst.chars().count();
    if dl > MAX_STRESZCZENIA_HUBA {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("streszczenie ma {dl} znaków, limit {MAX_STRESZCZENIA_HUBA}: skróć do najważniejszego"),
        ));
    }
    if tekst.contains("<!--") {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "streszczenie bez komentarzy HTML (znaczniki bloków skarbca)",
        ));
    }
    if let Some(sekret) = zawiera_sekret(&tekst) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("streszczenie zawiera sekret ({sekret})"),
        ));
    }
    let p = sk.plik(&rel)?;
    let stary = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)?;
    let (mut fm, body) = podziel(&stary);
    fm.insert("streszczono".to_owned(), Value::String(dzis()));
    let nowy = sklej(&fm, &wstaw_streszczenie(&body, &tekst));
    sk.zapisz_plik(&rel, &nowy)?;
    Ok(rel)
}

pub(crate) fn porzadki<F>(
    sk: &Skarbiec,
    rodzaj: &str,
    opis: &str,
    operacja: F,
    czekaj_s: f64,
) -> Result<WynikPorzadkow, Blad>
where
    F: FnOnce(&Skarbiec) -> Result<WynikPorzadkow, Blad>,
{
    let mut blok = Blokada::nowa(&sk.stan, czekaj_s);
    if !blok.wez()? {
        return Err(Blad::komunikat(
            Rodzaj::System,
            format!("skarbiec zajęty: {}", blok.powod()),
        ));
    }
    let rezultat = (|| -> Result<WynikPorzadkow, Blad> {
        let _ = sk.punkt_zapisu(&format!("przed: {opis}"));
        let mut wynik = operacja(sk)?;
        let mapa = std::mem::take(&mut wynik.mapa);
        let mut ix = Indeks::nowy(sk.clone())?;
        let rez = (|| -> Result<(), Blad> {
            if !mapa.is_empty() {
                ix.przenies_wektory(&mapa)?;
            }
            let mut ostrz = |t: &str| eprintln!("{t}");
            ix.odswiez(false, &mut ostrz)?;
            let _ = jarvo_skarbiec::indeks::zbuduj_index(sk, &mut ix)?;
            let _ = jarvo_skarbiec::indeks::odswiez_listy_hubow(sk, &mut ix)?;
            ix.odswiez(false, &mut ostrz)?;
            if !mapa.is_empty() {
                let klient = KlientWektorow::nowy(&sk.stan, Some(WEKTORY_CZAS_ZAPISU_S));
                let _ = ix.odswiez_wektory(&klient, Some(WEKTORY_CZAS_ZAPISU_S), 0.0)?;
            }
            Ok(())
        })();
        ix.zamknij();
        rez?;
        if wynik.pola.get("poprawione").is_some_and(|v| v.as_i64() == Some(0)) {
            return Ok(wynik);
        }
        let szczegoly: Vec<String> = if !mapa.is_empty() {
            mapa.iter().map(|(s, n)| format!("{s} → {n}")).collect()
        } else {
            wynik
                .pola
                .get("notatki")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(tekst_pythona).collect::<Vec<String>>())
                .unwrap_or_default()
        };
        let wpis = format!(
            "{opis}{}",
            szczegoly.iter().map(|x| format!("\n- {x}")).collect::<String>()
        );
        sk.dopisz_log(rodzaj, &wpis)?;
        wynik.pola.insert("git".to_owned(), Value::Bool(sk.punkt_zapisu(opis)));
        Ok(wynik)
    })();
    let zwolnienie = blok.zwolnij();
    match (rezultat, zwolnienie) {
        (Err(e), _) => Err(e),
        (Ok(_), Err(e)) => Err(e),
        (Ok(w), Ok(())) => Ok(w),
    }
}

pub(crate) fn domyslny_skarbiec() -> PathBuf {
    if let Ok(v) = std::env::var("JARVO_KNOWLEDGE_DIR")
        && !v.is_empty()
    {
        return PathBuf::from(v);
    }
    let dane = if let Ok(h) = std::env::var("HERMES_HOME")
        && !h.is_empty()
    {
        let p = PathBuf::from(h);
        if p.parent()
            .and_then(|x| x.file_name())
            .is_some_and(|n| n == OsStr::new("profiles"))
        {
            p.parent().and_then(|x| x.parent()).map(Path::to_path_buf).unwrap_or(p)
        } else {
            p
        }
    } else if let Ok(r) = std::env::var("JARVO_ROOT")
        && !r.is_empty()
    {
        PathBuf::from(jarvo_fundament::system::rozwin_dom_os(OsStr::new(&r))).join("dane")
    } else if cfg!(windows) {
        let baza = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                jarvo_fundament::system::dom()
                    .unwrap_or_default()
                    .join("AppData")
                    .join("Local")
            });
        baza.join("Jarvo").join("dane")
    } else if cfg!(target_os = "macos") {
        jarvo_fundament::system::dom()
            .unwrap_or_default()
            .join(".jarvo")
            .join("dane")
    } else {
        let baza = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                jarvo_fundament::system::dom()
                    .unwrap_or_default()
                    .join(".local")
                    .join("share")
            });
        baza.join("jarvo").join("dane")
    };
    dane.join("jarvo").join("knowledge")
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::zasiew::testy::{skarbiec_testowy, zapisz_plik};
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn przepisz_linki_przypadki_brzegowe() {
        let mut cele = HashMap::new();
        cele.insert("stara/notatka".to_owned(), "archiwum/stara/notatka".to_owned());
        cele.insert("stara/zastepca".to_owned(), "nowa/zastepca".to_owned());
        let rozwiaz = |c: &str| -> Option<String> {
            match c {
                "stara/notatka" | "stara/zastepca" => Some(c.to_owned()),
                "plik" => Some("stara/notatka".to_owned()),
                "inny" => Some("gdzie/indziej".to_owned()),
                _ => None,
            }
        };
        let mut znane_po = HashMap::new();
        znane_po.insert("plik".to_owned(), "archiwum/stara/notatka".to_owned());
        let tekst = "A [[stara/notatka]] B [[stara/notatka#Sekcja|Etykieta]] C [[stara/notatka.md|Z .md]] D [[ stara/notatka ]] E [[stara/notatka|]] F [[plik]] G [[inny]] H [[stara/notatka#]] I [[zgoda-platnosc: 5 zł | a.pl]] J [[#kotwica]] K [[|etykieta]] L [[stara/zastepca|Następca]]";
        let (nowy, ile) = przepisz_linki(tekst, &cele, rozwiaz, &znane_po);
        assert_eq!(
            nowy,
            "A [[archiwum/stara/notatka]] B [[archiwum/stara/notatka#Sekcja|Etykieta]] C [[archiwum/stara/notatka|Z .md]] D [[archiwum/stara/notatka]] E [[archiwum/stara/notatka|]] F [[plik]] G [[inny]] H [[archiwum/stara/notatka#]] I [[zgoda-platnosc: 5 zł | a.pl]] J [[#kotwica]] K [[|etykieta]] L [[nowa/zastepca|Następca]]"
        );
        assert_eq!(ile, 7);
    }
    #[test]
    fn archiwizuj_przepisuje_linki_i_zalaczniki() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "archiwum/_hub-archiwum.md", "# Archiwum\n");
        zapisz_plik(&sk.root, "agenci/_hub-agenci.md", "# Agenci\n");
        zapisz_plik(&sk.root, "orzeczenia/_hub-orzeczenia.md", "# Orzeczenia\n");
        zapisz_plik(
            &sk.root,
            "agenci/stary/_hub-stary.md",
            "# Stary (jarvo-stary)\n\n**Był agent.** Ręczny opis zostaje.\n\n## Powiązane\n\
- hub: [[agenci/_hub-agenci|Agenci]]\n\
- [[orzeczenia/stary|Orzeczenia: Stary]]\n\n\
- pełny: [[agenci/stary/stary na serwerze]]\n\
- nazwa: [[stary na serwerze]]\n\
- zrodlo: [[zrodla/jarvo-repo/profiles/jarvo-stary/SOUL|zasady (SOUL)]]\n\
- md: [[agenci/stary/stary na serwerze.md|z .md]]\n\
- kotwica: [[agenci/stary/stary na serwerze#Sekcja|Etykieta]]\n\
- spacje: [[ agenci/stary/stary na serwerze ]]\n\
- panel: [[zgoda-platnosc: 5 zł | a.pl]]\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/stary/stary na serwerze.md",
            "# Stary na serwerze\n\nPracował: [[agenci/stary/_hub-stary|Stary]] i [[agenci/stary/drugi#H|Drugi]].\n",
        );
        zapisz_plik(&sk.root, "agenci/stary/drugi.md", "# Drugi\n\nTreść.\n");
        let zalacznik = sk.root.join("agenci/stary/obraz.png");
        fs::create_dir_all(zalacznik.parent().unwrap()).unwrap();
        fs::write(&zalacznik, b"\x89PNG\r\n").unwrap();
        zapisz_plik(
            &sk.root,
            "orzeczenia/stary.md",
            "# Orzeczenia: stary\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[agenci/stary/_hub-stary|Stary]]\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/jarvo/notatka.md",
            "# Notatka\n\n- pełny: [[agenci/stary/stary na serwerze]]\n\
- nazwa: [[stary na serwerze]]\n\
- md: [[agenci/stary/stary na serwerze.md]]\n\
- kotwica: [[agenci/stary/stary na serwerze#S|E]]\n\
- spacje: [[ agenci/stary/stary na serwerze ]]\n\
- orz: [[orzeczenia/stary|Orzeczenia: Stary]]\n\
- panel: [[zgoda-platnosc: 5 zł | a.pl]]\n\
- zal: [[agenci/stary/obraz.png]]\n",
        );
        zapisz_plik(
            &sk.root,
            "zrodla/jarvo-repo/profiles/jarvo-stary/SOUL.md",
            "# SOUL\n\n[[agenci/stary/stary na serwerze]]\n",
        );
        archiwizuj(
            &sk,
            &["agenci/stary".to_owned(), "orzeczenia/stary".to_owned()],
            "agent wycofany z floty",
            "",
        )
        .unwrap();
        assert!(!sk.root.join("agenci/stary").exists());
        assert!(!sk.root.join("orzeczenia/stary.md").exists());
        assert!(sk.istnieje("archiwum/agenci/stary/_hub-stary").unwrap());
        assert!(sk.istnieje("archiwum/orzeczenia/stary").unwrap());
        assert!(sk.istnieje("archiwum/agenci/stary/stary na serwerze").unwrap());
        assert!(sk.istnieje("archiwum/agenci/stary/drugi").unwrap());
        let tekst = czytaj_tekst_zastepczo(&sk.plik("archiwum/agenci/stary/_hub-stary").unwrap()).unwrap();
        let (fm, body) = podziel(&tekst);
        assert_eq!(fm.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert_eq!(
            fm.get("powod"),
            Some(&Value::String("agent wycofany z floty".to_owned()))
        );
        assert_eq!(fm.get("wycofano"), Some(&Value::String(dzis())));
        for oczekiwane in [
            "- hub: [[agenci/_hub-agenci|Agenci]]",
            "- [[archiwum/orzeczenia/stary|Orzeczenia: Stary]]",
            "- pełny: [[archiwum/agenci/stary/stary na serwerze]]",
            "- nazwa: [[stary na serwerze]]",
            "- zrodlo: [[zrodla/jarvo-repo/profiles/jarvo-stary/SOUL|zasady (SOUL)]]",
            "- md: [[archiwum/agenci/stary/stary na serwerze|z .md]]",
            "- kotwica: [[archiwum/agenci/stary/stary na serwerze#Sekcja|Etykieta]]",
            "- spacje: [[archiwum/agenci/stary/stary na serwerze]]",
            "- panel: [[zgoda-platnosc: 5 zł | a.pl]]",
        ] {
            assert!(body.contains(oczekiwane), "brak: {oczekiwane}\n{body}");
        }
        let tekst2 = czytaj_tekst_zastepczo(&sk.plik("archiwum/agenci/stary/stary na serwerze").unwrap()).unwrap();
        let (fm2, body2) = podziel(&tekst2);
        assert_eq!(fm2.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert!(body2.contains("[[archiwum/agenci/stary/_hub-stary|Stary]]"));
        assert!(body2.contains("[[archiwum/agenci/stary/drugi#H|Drugi]]"));
        let tekst3 = czytaj_tekst_zastepczo(&sk.plik("archiwum/orzeczenia/stary").unwrap()).unwrap();
        let (fm3, body3) = podziel(&tekst3);
        assert_eq!(fm3.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert!(body3.contains("[[archiwum/agenci/stary/_hub-stary|Stary]]"));
        assert!(body3.contains("[[orzeczenia/_hub-orzeczenia|Orzeczenia]]"));
        let tekst4 = czytaj_tekst_zastepczo(&sk.plik("agenci/jarvo/notatka").unwrap()).unwrap();
        for oczekiwane in [
            "- pełny: [[archiwum/agenci/stary/stary na serwerze]]",
            "- nazwa: [[stary na serwerze]]",
            "- md: [[archiwum/agenci/stary/stary na serwerze]]",
            "- kotwica: [[archiwum/agenci/stary/stary na serwerze#S|E]]",
            "- spacje: [[archiwum/agenci/stary/stary na serwerze]]",
            "- orz: [[archiwum/orzeczenia/stary|Orzeczenia: Stary]]",
            "- panel: [[zgoda-platnosc: 5 zł | a.pl]]",
            "- zal: [[agenci/stary/obraz.png]]",
        ] {
            assert!(tekst4.contains(oczekiwane), "brak: {oczekiwane}\n{tekst4}");
        }
        let zrodlo = czytaj_tekst_zastepczo(&sk.plik("zrodla/jarvo-repo/profiles/jarvo-stary/SOUL").unwrap()).unwrap();
        assert!(zrodlo.contains("[[agenci/stary/stary na serwerze]]"));
        assert!(!zrodlo.contains("archiwum/"));
        assert_eq!(
            fs::read(sk.root.join("archiwum/agenci/stary/obraz.png")).unwrap(),
            b"\x89PNG\r\n".to_vec()
        );
        assert!(!sk.root.join("agenci/stary/obraz.png").exists());
        assert!(archiwizuj(&sk, &["jarvo/notatka".to_owned()], "x", "").is_err());
        assert!(archiwizuj(&sk, &["nie/ma".to_owned()], "x", "").is_err());
        assert!(archiwizuj(&sk, &[], "x", "").is_err());
        assert!(archiwizuj(&sk, &["agenci/jarvo/notatka".to_owned()], "   ", "").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn archiwizuj_zabiera_zalacznik_bedacy_dowiazaniem() {
        let temp = Katalog::nowy();
        let sk = skarbiec_testowy(temp.sciezka());
        zapisz_plik(&sk.root, "agenci/stary/notatka.md", "# Notatka\n");
        let obraz = temp.sciezka().join("obraz.png");
        fs::write(&obraz, b"x").unwrap();
        std::os::unix::fs::symlink(&obraz, sk.root.join("agenci/stary/obraz.png")).unwrap();
        archiwizuj(&sk, &["agenci/stary".to_owned()], "koniec", "").unwrap();
        assert!(sk.root.join("archiwum/agenci/stary/obraz.png").is_symlink());
        assert!(!sk.root.join("agenci/stary/obraz.png").is_symlink());
    }

    #[test]
    fn archiwizuj_nazwa_pliku_niejednoznaczna_po_przeniesieniu() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "0/dup.md", "# Dup\n");
        zapisz_plik(&sk.root, "A/dup.md", "# Dup A\n");
        zapisz_plik(&sk.root, "agenci/notatka.md", "# Notatka\n\n[[dup]]\n");
        archiwizuj(&sk, &["0/dup".to_owned()], "test", "").unwrap();
        let tekst = czytaj_tekst_zastepczo(&sk.plik("agenci/notatka").unwrap()).unwrap();
        assert!(tekst.contains("[[archiwum/0/dup]]"), "{tekst}");
        assert!(sk.istnieje("A/dup").unwrap());
        assert!(sk.istnieje("archiwum/0/dup").unwrap());
    }
    #[test]
    fn archiwizuj_ze_stepcem_przepisuje_linki_i_pole() {
        let temp = Katalog::nowy();
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "a/nowa.md", "# Nowa\n");
        zapisz_plik(
            &sk.root,
            "a/stara.md",
            "# Stara\n\nWraca do [[a/stara]] i [[a/nowa]].\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/notatka.md",
            "---\ntyp: fakt\nzastapiona_przez: a/stara\n---\n# Notatka\n\nLink: [[a/stara#S|E]].\n",
        );
        archiwizuj(&sk, &["a/stara".to_owned()], "zastąpiona", "a/nowa").unwrap();
        let (fm_starej, body_starej) = podziel(&czytaj_tekst_zastepczo(&sk.plik("archiwum/a/stara").unwrap()).unwrap());
        assert_eq!(fm_starej.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert_eq!(
            fm_starej.get("zastapiona_przez"),
            Some(&Value::String("a/nowa".to_owned()))
        );
        assert!(body_starej.contains("[[a/nowa]]"));
        let (fm_notatki, body_notatki) = podziel(&czytaj_tekst_zastepczo(&sk.plik("agenci/notatka").unwrap()).unwrap());
        assert_eq!(
            fm_notatki.get("zastapiona_przez"),
            Some(&Value::String("a/nowa".to_owned()))
        );
        assert!(body_notatki.contains("[[a/nowa#S|E]]"));
    }
}
