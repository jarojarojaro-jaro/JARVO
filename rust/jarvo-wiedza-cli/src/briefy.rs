//! `briefy.py synchronizuj` natywnie: notatki briefów i przeglądów tygodniowych w skarbcu.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDateTime};
use regex::Regex;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne::{self, Kodowanie};

use jarvo_skarbiec::skarbiec::{czytaj_tekst_zastepczo, dzis_lokalny};

const RUTYNY: [(&str, &str, &str); 2] = [
    ("jarvo-daily-brief", "B", "Poranny brief"),
    ("jarvo-weekly-review", "T", "Przegląd tygodnia"),
];

static NAZWA_WYJSCIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})_(\d{2})-(\d{2})-(\d{2})\.md$").expect("NAZWA_WYJSCIA"));
static RESPONSE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^## Response\s*$").expect("RESPONSE_RE"));
static NAGLOWEK_DECYZJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(czeka na ciebie|potrzebuj\w* \d+ decyzj|do decyzji|decyzje)").expect("NAGLOWEK_DECYZJI")
});
static POZYCJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d{1,2})[.)]\s+(.+)$").expect("POZYCJA_RE"));
static BLOK_RAPORTU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:SEDNO\s*:|•)").expect("BLOK_RAPORTU_RE"));
static POWTORKA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(z ((?:B|T)-\d{4}-(?:\d{2}-\d{2}|W\d{2})/\d+)\)").expect("POWTORKA_RE"));
static WIERSZ_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\| ((?:B|T)-[\dW-]+/\d+) \| (.*) \| (.*) \| (.*) \| (.*) \|$").expect("WIERSZ_RE"));

fn odpowiedz(tekst: &str) -> String {
    let Some(m) = RESPONSE_RE.find(tekst) else {
        return String::new();
    };
    let tresc = tekst[m.end()..].trim();
    if tresc.is_empty() || tresc.to_uppercase().starts_with("[SILENT]") {
        String::new()
    } else {
        tresc.to_owned()
    }
}

fn decyzje(tresc: &str) -> Vec<(i64, String)> {
    let mut wynik: Vec<(i64, String)> = Vec::new();
    let mut w_sekcji = false;
    for linia in tresc.lines() {
        let czysta = linia.trim().trim_matches('*').trim();
        if !w_sekcji {
            w_sekcji =
                NAGLOWEK_DECYZJI.is_match(czysta) && !POZYCJA_RE.is_match(linia) && !BLOK_RAPORTU_RE.is_match(czysta);
            continue;
        }
        if let Some(c) = POZYCJA_RE.captures(linia) {
            let n = c.get(1).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
            let t = c.get(2).map_or("", |m| m.as_str()).trim().to_owned();
            wynik.push((n, t));
        } else if czysta.is_empty() {
            if !wynik.is_empty() {
                break;
            }
        } else if !wynik.is_empty() && linia.chars().next().is_some_and(|c| c.is_whitespace()) {
            if let Some(last) = wynik.last_mut() {
                last.1.push(' ');
                last.1.push_str(czysta);
            }
        } else if !wynik.is_empty() {
            break;
        }
    }
    wynik
}

fn komorka(tekst: &str) -> String {
    tekst.replace('|', "/").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn identyfikator(zadanie: &str, czas: NaiveDateTime) -> String {
    let litera = RUTYNY.iter().find(|x| x.0 == zadanie).map(|x| x.1).unwrap_or("B");
    if litera == "T" {
        let iso = czas.date().iso_week();
        format!("T-{}-W{:02}", iso.year(), iso.week())
    } else {
        format!("B-{}", czas.format("%Y-%m-%d"))
    }
}

fn notatka(
    numer: &str,
    zadanie: &str,
    czas: NaiveDateTime,
    tresc: &str,
    zrodlo: &str,
    poprzedni: Option<&str>,
) -> String {
    let rodzaj = RUTYNY.iter().find(|x| x.0 == zadanie).map(|x| x.2).unwrap_or("");
    let poz = decyzje(tresc);
    let wiersze: Vec<String> = poz
        .iter()
        .map(|(n, t)| format!("| {numer}/{n} | {} |  |  |  |", komorka(t)))
        .collect();
    let data_czas = czas.format("%Y-%m-%d %H:%M");
    let streszczenie = if !poz.is_empty() {
        format!(
            "{rodzaj} z {data_czas}: {} decyzji czeka na odpowiedź właściciela.",
            poz.len()
        )
    } else {
        format!("{rodzaj} z {data_czas}, bez decyzji do podjęcia.")
    };
    let data = czas.format("%Y-%m-%d");
    let mut czesci: Vec<String> = vec![
        "---".to_owned(),
        "typ: brief".to_owned(),
        format!("tagi: [brief, {zadanie}]"),
        format!("utworzono: {data}"),
        format!("zmieniono: {data}"),
        "status: aktualna".to_owned(),
        format!("zrodlo: \"{zrodlo}\""),
        format!("numer: {numer}"),
        "---".to_owned(),
        format!("# {rodzaj} {numer}"),
        String::new(),
        format!("**{streszczenie}**"),
        String::new(),
    ];
    if !poz.is_empty() {
        czesci.push("## Decyzje".to_owned());
        czesci
            .push("Odpowiedź właściciela i to, co z nią zrobiono, dopisuje Jarvo (skill `decision-queue`).".to_owned());
        czesci.push(String::new());
        czesci.push("| Numer | Decyzja | Odpowiedź właściciela | Kiedy | Co zrobione |".to_owned());
        czesci.push("|---|---|---|---|---|".to_owned());
        czesci.extend(wiersze);
        czesci.push(String::new());
    }
    czesci.push("## Treść".to_owned());
    czesci.push(String::new());
    czesci.push(tresc.trim().to_owned());
    czesci.push(String::new());
    czesci.push("## Powiązane".to_owned());
    czesci.push("- hub: [[briefy/_hub-briefy|Briefy]]".to_owned());
    if let Some(prev) = poprzedni {
        czesci.push(format!("- poprzedni: [[briefy/{prev}]]"));
    }
    format!("{}\n", czesci.join("\n"))
}

fn zapisz(plik: &Path, tekst: &str) -> Result<(), Blad> {
    if let Some(parent) = plik.parent() {
        fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
    }
    let mut os = plik.as_os_str().to_os_string();
    os.push(".tmp");
    let tmp = PathBuf::from(os);
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
    przenosne::zamien(&tmp, plik).map_err(|e| Blad::systemu2(e, &tmp, plik))
}

fn hub(skarbiec: &Path) -> Result<(), Blad> {
    let hub = skarbiec.join("briefy").join("_hub-briefy.md");
    if hub.exists() {
        return Ok(());
    }
    let data = dzis_lokalny();
    let linie: Vec<String> = vec![
        "---".to_owned(),
        "typ: hub".to_owned(),
        "tagi: [hub, brief]".to_owned(),
        format!("utworzono: {data}"),
        format!("zmieniono: {data}"),
        "status: aktualna".to_owned(),
        "---".to_owned(),
        "# Briefy".to_owned(),
        String::new(),
        "**Każdy poranny brief (`B-RRRR-MM-DD`) i przegląd tygodnia (`T-RRRR-Wtt`) z numerem, treścią i tabelą decyzji z odpowiedziami właściciela.**".to_owned(),
        String::new(),
        "Notatki pisze skrypt `briefy.py` po wysłaniu rutyny; odpowiedzi i to, co z nich zrobiono, dopisuje Jarvo. Trwałe ustalenia z decyzji idą do skarbca jako notatki `decyzja` ze źródłem „brief B-…/n”.".to_owned(),
        String::new(),
        "## Powiązane".to_owned(),
        "- hub: [[_hub-skarbiec|Skarbiec wiedzy]]".to_owned(),
        "- [[orzeczenia/_hub-orzeczenia|Orzeczenia]]".to_owned(),
        String::new(),
    ];
    zapisz(&hub, &linie.join("\n"))
}

fn zamknij_powtorki(skarbiec: &Path, numer: &str, tresc: &str) -> Result<(), Blad> {
    for (n, t) in decyzje(tresc) {
        for caps in POWTORKA_RE.captures_iter(&t) {
            let Some(stary) = caps.get(1).map(|m| m.as_str().to_owned()) else {
                continue;
            };
            let plik = skarbiec
                .join("briefy")
                .join(format!("{}.md", stary.split('/').next().unwrap_or("")));
            if !plik.exists() {
                continue;
            }
            let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1)?;
            let mut linie: Vec<String> = tekst.lines().map(str::to_owned).collect();
            for linia in &mut linie {
                let Some(c) = WIERSZ_RE.captures(linia.as_str()) else {
                    continue;
                };
                let g1 = c.get(1).map_or("", |m| m.as_str());
                let g3 = c.get(3).map_or("", |m| m.as_str());
                if g1 == stary.as_str() && g3.trim().is_empty() {
                    let g2 = c.get(2).map_or("", |m| m.as_str());
                    let g4 = c.get(4).map_or("", |m| m.as_str());
                    *linia = format!("| {g1} | {g2} | {g3} | {g4} | → {numer}/{n} |");
                }
            }
            zapisz(&plik, &format!("{}\n", linie.join("\n")))?;
        }
    }
    Ok(())
}

pub(crate) fn synchronizuj(skarbiec: &Path, wyjscia: &Path) -> Result<Vec<String>, Blad> {
    if !skarbiec.is_dir() {
        return Ok(Vec::new());
    }
    let mut nowe: Vec<String> = Vec::new();
    for (zadanie, _, _) in RUTYNY {
        let katalog = wyjscia.join(zadanie);
        let Ok(wpisy) = fs::read_dir(&katalog) else {
            continue;
        };
        let mut nazwy: Vec<String> = wpisy
            .flatten()
            .map(|w| w.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".md"))
            .collect();
        nazwy.sort();
        for nazwa in nazwy {
            let Some(m) = NAZWA_WYJSCIA.captures(&nazwa) else {
                continue;
            };
            let data = m.get(1).map_or("", |x| x.as_str());
            let godz = m.get(2).map_or("", |x| x.as_str());
            let min = m.get(3).map_or("", |x| x.as_str());
            let czas = NaiveDateTime::parse_from_str(&format!("{data} {godz}:{min}"), "%Y-%m-%d %H:%M")
                .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zła data w {nazwa}: {e}")))?;
            let numer = identyfikator(zadanie, czas);
            let cel = skarbiec.join("briefy").join(format!("{numer}.md"));
            if cel.exists() {
                continue;
            }
            let plik = katalog.join(&nazwa);
            let Ok(tekst) = czytaj_tekst_zastepczo(&plik) else {
                continue;
            };
            let tresc = odpowiedz(&tekst);
            if tresc.is_empty() {
                continue;
            }
            hub(skarbiec)?;
            let mut istniejace: Vec<String> = Vec::new();
            if let Ok(wpisy) = fs::read_dir(skarbiec.join("briefy")) {
                let prefiks = format!("{}-", numer.chars().next().unwrap_or('B'));
                for w in wpisy.flatten() {
                    let n = w.file_name().to_string_lossy().into_owned();
                    if let Some(stem) = n.strip_suffix(".md")
                        && stem.starts_with(&prefiks)
                        && stem < numer.as_str()
                    {
                        istniejace.push(stem.to_owned());
                    }
                }
            }
            istniejace.sort();
            let poprzedni = istniejace.last().map(String::as_str);
            let zrodlo = format!(
                "rutyna {zadanie} {} (cron/output/{zadanie}/{nazwa})",
                czas.format("%Y-%m-%d %H:%M")
            );
            zapisz(&cel, &notatka(&numer, zadanie, czas, &tresc, &zrodlo, poprzedni))?;
            zamknij_powtorki(skarbiec, &numer, &tresc)?;
            nowe.push(numer);
        }
    }
    Ok(nowe)
}
