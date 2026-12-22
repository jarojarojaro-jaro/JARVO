//! Porządki skarbca (`archiwizuj`, `przenies`, `streszczenie`, `napraw-huby`) i `wiedza.py main` natywnie.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::tekst_pythona;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::przenosne::{self, Kodowanie};

use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, Blokada, FOLDERY_SKARBCA, KOLEJNOSC_TOZSAMOSCI, LUSTRO_REPO, MAX_STRESZCZENIA_HUBA, SUROWE, Skarbiec,
    TOZSAMOSC, WEKTORY_CZAS_ZAPISU_S, as_posix, bez_gen, czytaj_tekst_zastepczo, dzis, folder_info, hub_folder,
    podziel, sklej, wartosc_str_or_empty, wstaw_streszczenie, zamien_plik, zawiera_sekret,
};
use jarvo_skarbiec::wektory::KlientWektorow;

static HUB_LINIA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(- hub: )\[\[([^\]\|#]+)(#[^\]\|]*)?(?:\|([^\]]*))?\]\][ \t]*$").expect("HUB_LINIA_RE")
});
static POWIAZANE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## Powiązane[ \t]*\n").expect("POWIAZANE_RE"));

pub(crate) struct WynikPorzadkow {
    pub pola: Map<String, Value>,
    pub mapa: Vec<(String, String)>,
}

fn norm(rel: &str) -> String {
    let s = rel.trim().trim_matches('/');
    let s = s.strip_suffix(".md").unwrap_or(s);
    s.nfc().collect()
}

fn przepisz_linki<F: Fn(&str) -> Option<String>>(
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

fn hub_notatki(sk: &Skarbiec, rel: &str) -> Result<Option<String>, Blad> {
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

fn popraw_hub(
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
    let linie: Vec<(usize, usize, String, String, Option<String>, Option<String>)> = HUB_LINIA_RE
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

fn napraw_huby(sk: &Skarbiec) -> Result<WynikPorzadkow, Blad> {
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

fn przenies_notatki(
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
        let (mut nowy, mut ile) = przepisz_linki(&tekst, &cele, &rozwiaz, &znane_po);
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

fn chronione(rel: &str) -> Option<&'static str> {
    let gora = rel.split('/').next().unwrap_or(rel);
    if folder_info(rel).is_some()
        || hub_folder(gora).is_some_and(|(hub, _)| rel == format!("{gora}/{hub}").as_str())
        || rel == "_hub-skarbiec"
    {
        return Some("folderu skarbca ani jego huba nie ruszam (zmień FOLDERY_SKARBCA w wiedza.py)");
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

fn zbierz_pliki(katalog: &Path, out: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Ok(());
    };
    for w in wpisy.flatten() {
        let p = w.path();
        let Ok(ft) = w.file_type() else {
            continue;
        };
        if ft.is_dir() {
            zbierz_pliki(&p, out)?;
        } else if ft.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn archiwizuj(sk: &Skarbiec, sciezki: &[String], powod: &str, zastapiona_przez: &str) -> Result<WynikPorzadkow, Blad> {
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

fn przenies(sk: &Skarbiec, sciezka: &str, folder: &str) -> Result<WynikPorzadkow, Blad> {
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

fn hub_do_streszczenia(sk: &Skarbiec, hub: &str) -> Result<String, Blad> {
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

fn streszczenie(sk: &Skarbiec, hub: &str, tekst: &str) -> Result<String, Blad> {
    let rel = hub_do_streszczenia(sk, hub)?;
    let surowy = tekst.replace("\r\n", "\n");
    let surowy = surowy.trim();
    let tekst = jarvo_rdzen::fundament::tekst::linie(surowy)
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

fn porzadki<F>(sk: &Skarbiec, rodzaj: &str, opis: &str, operacja: F, czekaj_s: f64) -> Result<WynikPorzadkow, Blad>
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

fn domyslny_skarbiec() -> PathBuf {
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
        PathBuf::from(r).join("dane")
    } else if cfg!(windows) {
        let baza = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| {
            jarvo_rdzen::system::dom()
                .unwrap_or_default()
                .join("AppData")
                .join("Local")
        });
        baza.join("Jarvo").join("dane")
    } else if cfg!(target_os = "macos") {
        jarvo_rdzen::system::dom()
            .unwrap_or_default()
            .join(".jarvo")
            .join("dane")
    } else {
        let baza = std::env::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|_| {
            jarvo_rdzen::system::dom()
                .unwrap_or_default()
                .join(".local")
                .join("share")
        });
        baza.join("jarvo").join("dane")
    };
    dane.join("jarvo").join("knowledge")
}

fn drukuj_wynik(pola: &Map<String, Value>) {
    let tekst = pola
        .iter()
        .map(|(k, v)| format!("{k}: {}", tekst_pythona(v)))
        .collect::<Vec<_>>()
        .join(" · ");
    println!("✓ {tekst}");
}

fn main_wiedza_impl(argv: &[String]) -> Result<i32, Blad> {
    let mut skarbiec_path: Option<PathBuf> = None;
    let mut stan_path: Option<PathBuf> = None;
    let mut reszta: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--skarbiec" {
            i += 1;
            if i < argv.len() {
                skarbiec_path = Some(PathBuf::from(&argv[i]));
            }
        } else if let Some(v) = a.strip_prefix("--skarbiec=") {
            skarbiec_path = Some(PathBuf::from(v));
        } else if a == "--stan" {
            i += 1;
            if i < argv.len() {
                stan_path = Some(PathBuf::from(&argv[i]));
            }
        } else if let Some(v) = a.strip_prefix("--stan=") {
            stan_path = Some(PathBuf::from(v));
        } else {
            reszta.push(a.clone());
        }
        i += 1;
    }
    let cmd = reszta.first().cloned().unwrap_or_default();
    let args: &[String] = if reszta.is_empty() { &[] } else { &reszta[1..] };
    let root = skarbiec_path.unwrap_or_else(domyslny_skarbiec);
    let stan = stan_path.unwrap_or_else(|| {
        std::env::var("JARVO_STATE_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                root.parent()
                    .map(|p| p.join("state"))
                    .unwrap_or_else(|| root.join("state"))
            })
    });
    let sk = Skarbiec::nowy(&root, &stan)?;
    if !sk.root.is_dir() {
        eprintln!("✗ brak skarbca {} (najpierw `zasiej`)", tekst_sciezki(&sk.root));
        return Ok(2);
    }
    match cmd.as_str() {
        "archiwizuj" => {
            let mut sciezki: Vec<String> = Vec::new();
            let mut powod: Option<String> = None;
            let mut zastap: String = String::new();
            let mut j = 0usize;
            while j < args.len() {
                let a = &args[j];
                if a == "--powod" {
                    j += 1;
                    if j < args.len() {
                        powod = Some(args[j].clone());
                    }
                } else if let Some(v) = a.strip_prefix("--powod=") {
                    powod = Some(v.to_owned());
                } else if a == "--zastapiona-przez" {
                    j += 1;
                    if j < args.len() {
                        zastap = args[j].clone();
                    }
                } else if let Some(v) = a.strip_prefix("--zastapiona-przez=") {
                    zastap = v.to_owned();
                } else {
                    sciezki.push(a.clone());
                }
                j += 1;
            }
            let Some(powod) = powod else {
                eprintln!("jarvo wiedza archiwizuj: brak --powod");
                return Ok(2);
            };
            if sciezki.is_empty() {
                eprintln!("jarvo wiedza archiwizuj: brak ścieżek");
                return Ok(2);
            }
            let opis = format!(
                "archiwum: {} ({})",
                sciezki.join(", "),
                powod
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(120)
                    .collect::<String>()
            );
            let wynik = porzadki(
                &sk,
                "archiwum",
                &opis,
                |sk| archiwizuj(sk, &sciezki, &powod, &zastap),
                60.0,
            );
            match wynik {
                Ok(w) => {
                    drukuj_wynik(&w.pola);
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    Ok(3)
                }
            }
        }
        "przenies" => {
            if args.len() < 2 {
                eprintln!("jarvo wiedza przenies: brak ścieżki albo folderu");
                return Ok(2);
            }
            let sciezka = args[0].clone();
            let folder = args[1].clone();
            let opis = format!("przeniesienie: {sciezka} → {folder}/");
            let wynik = porzadki(&sk, "przeniesienie", &opis, |sk| przenies(sk, &sciezka, &folder), 60.0);
            match wynik {
                Ok(w) => {
                    drukuj_wynik(&w.pola);
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    Ok(3)
                }
            }
        }
        "streszczenie" => {
            let mut hub: Option<String> = None;
            let mut plik: Option<String> = None;
            let mut tekst: Option<String> = None;
            let mut j = 0usize;
            while j < args.len() {
                let a = &args[j];
                if a == "--plik" {
                    j += 1;
                    if j < args.len() {
                        plik = Some(args[j].clone());
                    }
                } else if let Some(v) = a.strip_prefix("--plik=") {
                    plik = Some(v.to_owned());
                } else if a == "--tekst" {
                    j += 1;
                    if j < args.len() {
                        tekst = Some(args[j].clone());
                    }
                } else if let Some(v) = a.strip_prefix("--tekst=") {
                    tekst = Some(v.to_owned());
                } else if hub.is_none() {
                    hub = Some(a.clone());
                }
                j += 1;
            }
            let Some(hub) = hub else {
                eprintln!("jarvo wiedza streszczenie: brak huba");
                return Ok(2);
            };
            let tekst = if let Some(plik) = plik {
                match przenosne::czytaj_tekst(&PathBuf::from(&plik), Kodowanie::Utf8, 1) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("✗ {e}");
                        return Ok(3);
                    }
                }
            } else if let Some(tekst) = tekst {
                tekst
            } else {
                eprintln!("jarvo wiedza streszczenie: podaj --plik albo --tekst");
                return Ok(2);
            };
            let opis = format!("streszczenie huba {hub}");
            let wynik = porzadki(
                &sk,
                "streszczenie",
                &opis,
                |sk| -> Result<WynikPorzadkow, Blad> {
                    let rel = streszczenie(sk, &hub, &tekst)?;
                    let mut pola = Map::new();
                    pola.insert("hub".to_owned(), Value::String(rel));
                    Ok(WynikPorzadkow { pola, mapa: Vec::new() })
                },
                60.0,
            );
            match wynik {
                Ok(w) => {
                    drukuj_wynik(&w.pola);
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    Ok(3)
                }
            }
        }
        "napraw-huby" => {
            let wynik = porzadki(
                &sk,
                "naprawa",
                "naprawa linii hub w notatkach",
                |sk| napraw_huby(sk),
                60.0,
            );
            match wynik {
                Ok(mut w) => {
                    let notatki = w
                        .pola
                        .remove("notatki")
                        .and_then(|v| match v {
                            Value::Array(a) => Some(a),
                            _ => None,
                        })
                        .unwrap_or_default();
                    if notatki.is_empty() {
                        println!();
                    } else {
                        for n in notatki {
                            println!("  - {}", tekst_pythona(&n));
                        }
                    }
                    drukuj_wynik(&w.pola);
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    Ok(3)
                }
            }
        }
        "pamiec" => {
            let mut profil: Option<String> = None;
            let mut agent = "jarvo".to_owned();
            let mut j = 0usize;
            while j < args.len() {
                let a = &args[j];
                if a == "--profil" {
                    j += 1;
                    if j < args.len() {
                        profil = Some(args[j].clone());
                    }
                } else if let Some(v) = a.strip_prefix("--profil=") {
                    profil = Some(v.to_owned());
                } else if a == "--agent" {
                    j += 1;
                    if j < args.len() {
                        agent = args[j].clone();
                    }
                } else if let Some(v) = a.strip_prefix("--agent=") {
                    agent = v.to_owned();
                }
                j += 1;
            }
            let profil = profil.map(PathBuf::from).unwrap_or_else(|| {
                sk.root
                    .parent()
                    .and_then(|p| p.parent())
                    .map(|p| p.join("profiles").join(&agent))
                    .unwrap_or_else(|| PathBuf::from("profiles").join(&agent))
            });
            let wynik = jarvo_skarbiec::pamiec::synchronizuj_pamiec(&sk, &profil, &agent, "")?;
            let zmienione = lista_napisow(&wynik, "zmienione");
            let notatki = lista_napisow(&wynik, "notatki");
            let wpisy = wynik.get("wpisow").map(tekst_pythona).unwrap_or_else(|| "0".to_owned());
            let zajete = wynik.get("zajete").is_some_and(jarvo_rdzen::fundament::json::prawdziwa);
            println!(
                "✓ pamięć {agent}: zmienione {}, {wpisy} nowych wpisów do kompilacji, notatki: {}{}",
                if zmienione.is_empty() {
                    "nic".to_owned()
                } else {
                    zmienione.join(", ")
                },
                if notatki.is_empty() {
                    "bez zmian".to_owned()
                } else {
                    notatki.join(", ")
                },
                if zajete {
                    " (stan zajęty, spróbuj za chwilę)"
                } else {
                    ""
                }
            );
            Ok(0)
        }
        _ => {
            eprintln!("nieznane polecenie wiedzy: {cmd}");
            Ok(2)
        }
    }
}

fn lista_napisow(mapa: &Map<String, Value>, klucz: &str) -> Vec<String> {
    mapa.get(klucz)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<String>>()
        })
        .unwrap_or_default()
}

pub(crate) fn wiedza_main(argv: &[String]) -> Result<i32, Blad> {
    main_wiedza_impl(argv)
}
