//! Archiwum briefów w skarbcu: natywny odpowiednik `synchronizuj` z `jarvo skrypt briefy`.
//!
//! Nadzorca woła to co minutę: z wyjść rutyn (`<profil>/cron/output/<zadanie>/<data>.md`) powstają notatki
//! `briefy/B-RRRR-MM-DD.md` i `briefy/T-RRRR-Wtt.md` z tabelą decyzji, hubem i zamknięciem powtórek.

use jarvo_fundament::wspolne::RUTYNY;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDateTime};
use regex::Regex;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_wiedzy::wiedza_cli;

const FOLDER: &str = "briefy";
static NAGLOWEK_DECYZJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(czeka na ciebie|potrzebuj\w* \d+ decyzj\w*|do decyzji|decyzje)").expect("wzorzec nagłówka")
});
static POZYCJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d{1,2})[.)]\s+(.+)$").expect("wzorzec pozycji"));
static BLOK_RAPORTU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:SEDNO\s*:|•)").expect("wzorzec bloku raportu"));
static POWTORKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(z ((?:B|T)-\d{4}-(?:\d{2}-\d{2}|W\d{2})/\d+)\)").expect("wzorzec powtórki"));
static WIERSZ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\| ((?:B|T)-[\dW-]+/\d+) \| (.*) \| (.*) \| (.*) \| (.*) \|$").expect("wzorzec wiersza")
});
static NAZWA_WYJSCIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})_(\d{2})-(\d{2})-(\d{2})\.md$").expect("wzorzec nazwy wyjścia"));

fn odpowiedz(tekst: &str) -> String {
    let Some(pozycja) = Regex::new(r"(?m)^## Response\s*$")
        .ok()
        .and_then(|wzor| wzor.find(tekst))
    else {
        return String::new();
    };
    let tresc = tekst[pozycja.end()..].trim();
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
            w_sekcji = NAGLOWEK_DECYZJI.is_match(czysta) && !POZYCJA.is_match(linia) && !BLOK_RAPORTU.is_match(czysta);
            continue;
        }
        if let Some(cap) = POZYCJA.captures(linia) {
            let numer = cap[1].parse::<i64>().unwrap_or(0);
            let tekst = cap[2].trim().to_owned();
            wynik.push((numer, tekst));
        } else if czysta.is_empty() {
            if !wynik.is_empty() {
                break;
            }
        } else if !wynik.is_empty() && linia.chars().next().is_some_and(char::is_whitespace) {
            if let Some((_, tekst)) = wynik.last_mut() {
                tekst.push(' ');
                tekst.push_str(czysta);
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

fn notatka(
    numer: &str,
    zadanie: &str,
    czas: NaiveDateTime,
    tresc: &str,
    zrodlo: &str,
    poprzedni: Option<&str>,
) -> String {
    let rodzaj = RUTYNY
        .iter()
        .find(|(nazwa, _, _)| *nazwa == zadanie)
        .map(|(_, _, rodzaj)| *rodzaj)
        .unwrap_or("Brief");
    let poz = decyzje(tresc);
    let wiersze: Vec<String> = poz
        .iter()
        .map(|(n, t)| format!("| {numer}/{n} | {} |  |  |  |", komorka(t)))
        .collect();
    let czas_txt = czas.format("%Y-%m-%d %H:%M");
    let streszczenie = if poz.is_empty() {
        format!("{rodzaj} z {czas_txt}, bez decyzji do podjęcia.")
    } else {
        format!(
            "{rodzaj} z {czas_txt}: {} decyzji czeka na odpowiedź właściciela.",
            poz.len()
        )
    };
    let dzien = czas.format("%Y-%m-%d");
    let mut czesci = vec![
        "---".to_owned(),
        "typ: brief".to_owned(),
        format!("tagi: [brief, {zadanie}]"),
        format!("utworzono: {dzien}"),
        format!("zmieniono: {dzien}"),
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
    if let Some(poprzedni) = poprzedni {
        czesci.push(format!("- poprzedni: [[briefy/{poprzedni}]]"));
    }
    let mut wynik = czesci.join("\n");
    wynik.push('\n');
    wynik
}

fn zapisz(plik: &Path, tekst: &str) -> Result<(), Blad> {
    if let Some(katalog) = plik.parent() {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    przenosne::zapisz_atomowo(plik, tekst.as_bytes(), None, 20)
}

fn hub(skarbiec: &Path) -> Result<(), Blad> {
    let plik = skarbiec.join(FOLDER).join("_hub-briefy.md");
    if plik.exists() {
        return Ok(());
    }
    let dzis = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    let tekst = [
        "---".to_owned(),
        "typ: hub".to_owned(),
        "tagi: [hub, brief]".to_owned(),
        format!("utworzono: {dzis}"),
        format!("zmieniono: {dzis}"),
        "status: aktualna".to_owned(),
        "---".to_owned(),
        "# Briefy".to_owned(),
        String::new(),
        "**Każdy poranny brief (`B-RRRR-MM-DD`) i przegląd tygodnia (`T-RRRR-Wtt`) z numerem, treścią i tabelą decyzji z odpowiedziami właściciela.**".to_owned(),
        String::new(),
        "Notatki pisze skrypt `jarvo skrypt briefy` po wysłaniu rutyny; odpowiedzi i to, co z nich zrobiono, dopisuje Jarvo. Trwałe ustalenia z decyzji idą do skarbca jako notatki `decyzja` ze źródłem „brief B-…/n”.".to_owned(),
        String::new(),
        "## Powiązane".to_owned(),
        "- hub: [[_hub-skarbiec|Skarbiec wiedzy]]".to_owned(),
        "- [[orzeczenia/_hub-orzeczenia|Orzeczenia]]".to_owned(),
        String::new(),
    ]
    .join("\n");
    zapisz(&plik, &tekst)
}

fn zamknij_powtorki(skarbiec: &Path, numer: &str, tresc: &str) -> Result<(), Blad> {
    for (n, t) in decyzje(tresc) {
        for cap in POWTORKA.captures_iter(&t) {
            let stary = &cap[1];
            let plik = skarbiec
                .join(FOLDER)
                .join(format!("{}.md", stary.split('/').next().unwrap_or("")));
            if !plik.exists() {
                continue;
            }
            let dane = fs::read(&plik).map_err(|e| Blad::systemu(e, &plik))?;
            let tekst = String::from_utf8_lossy(&dane).into_owned();
            let mut linie: Vec<String> = tekst.lines().map(str::to_owned).collect();
            let mut zmieniona = false;
            for linia in linie.iter_mut() {
                if let Some(m) = WIERSZ.captures(linia)
                    && &m[1] == stary
                    && m[3].trim().is_empty()
                {
                    *linia = format!("| {} | {} | {} | {} | → {numer}/{n} |", &m[1], &m[2], &m[3], &m[4]);
                    zmieniona = true;
                }
            }
            if zmieniona {
                let mut nowy = linie.join("\n");
                nowy.push('\n');
                zapisz(&plik, &nowy)?;
            }
        }
    }
    Ok(())
}

fn identyfikator(zadanie: &str, czas: NaiveDateTime) -> String {
    let litera = RUTYNY
        .iter()
        .find(|(nazwa, _, _)| *nazwa == zadanie)
        .map(|(_, litera, _)| *litera)
        .unwrap_or("B");
    if litera == "T" {
        let iso = czas.date().iso_week();
        format!("T-{}-W{:02}", iso.year(), iso.week())
    } else {
        format!("B-{}", czas.format("%Y-%m-%d"))
    }
}

/// Zapisuje brakujące notatki briefów i przeglądów tygodnia; zwraca nowe numery (najstarsze najpierw).
pub(crate) fn synchronizuj(u: &Uklad) -> Result<Vec<String>, Blad> {
    let skarbiec = wiedza_cli::skarbiec(u);
    let wyjscia = wiedza_cli::profil(u).join("cron").join("output");
    if !skarbiec.is_dir() {
        return Ok(Vec::new());
    }
    let mut nowe = Vec::new();
    for (zadanie, _, _) in RUTYNY {
        let katalog = wyjscia.join(zadanie);
        let Ok(wpisy) = fs::read_dir(&katalog) else {
            continue;
        };
        let mut pliki: Vec<PathBuf> = wpisy
            .flatten()
            .map(|w| w.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".md"))
            })
            .collect();
        pliki.sort_by_key(|p| p.file_name().map(|n| n.to_os_string()));
        for plik in pliki {
            let nazwa = plik
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .unwrap_or_default();
            let Some(cap) = NAZWA_WYJSCIA.captures(&nazwa) else {
                continue;
            };
            let data = format!("{} {}:{}", &cap[1], &cap[2], &cap[3]);
            let Ok(czas) = NaiveDateTime::parse_from_str(&data, "%Y-%m-%d %H:%M") else {
                continue;
            };
            let numer = identyfikator(zadanie, czas);
            let cel = skarbiec.join(FOLDER).join(format!("{numer}.md"));
            if cel.exists() {
                continue;
            }
            let Ok(dane) = fs::read(&plik) else {
                continue;
            };
            let tresc = odpowiedz(&String::from_utf8_lossy(&dane));
            if tresc.is_empty() {
                continue;
            }
            hub(&skarbiec)?;
            let litera = numer.chars().next().unwrap_or('B');
            let prefiks = format!("{litera}-");
            let mut istniejace: Vec<String> = Vec::new();
            if let Ok(wpisy) = fs::read_dir(skarbiec.join(FOLDER)) {
                for w in wpisy.flatten() {
                    let p = w.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("md") {
                        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_owned();
                        if stem.starts_with(&prefiks) && stem < numer {
                            istniejace.push(stem);
                        }
                    }
                }
            }
            istniejace.sort();
            let poprzedni = istniejace.last().map(String::as_str);
            let czas_tekst = czas.format("%Y-%m-%d %H:%M");
            let zrodlo = format!("rutyna {zadanie} {czas_tekst} (cron/output/{zadanie}/{nazwa})");
            let tekst_notatki = notatka(&numer, zadanie, czas, &tresc, &zrodlo, poprzedni);
            zapisz(&cel, &tekst_notatki)?;
            zamknij_powtorki(&skarbiec, &numer, &tresc)?;
            nowe.push(numer);
        }
    }
    Ok(nowe)
}

#[cfg(test)]
mod testy {
    use super::decyzje;

    #[test]
    fn naglowek_z_kazda_liczba_decyzji_otwiera_liste() {
        for naglowek in [
            "Potrzebuję 1 decyzję",
            "**Potrzebuję 1 decyzji:**",
            "Potrzebuję 2 decyzje",
            "Potrzebuję 5 decyzji",
            "Potrzebujemy 1 decyzję od Ciebie",
        ] {
            let tresc = format!("Dzień dobry.\n\n{naglowek}\n1. Czy wysłać ofertę?\n");
            assert_eq!(decyzje(&tresc), [(1, "Czy wysłać ofertę?".to_owned())], "{naglowek}");
        }
        assert!(decyzje("Potrzebuję 2 dni.\n1. Czy wysłać ofertę?\n").is_empty());
    }
}
