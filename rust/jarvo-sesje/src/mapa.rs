//! `wiedza/mapa.py`: sekcje mapy, rdzeń do promptu, notatka „od A do Z” i arsenał floty.

const SEKCJE: [&str; 12] = [
    "Kim jestem",
    "Dla kogo pracuję i po co",
    "Biznesy",
    "Co robię na co dzień",
    "Co mogę",
    "Czego nie robię bez zgody",
    "Zespół",
    "Gdzie co jest",
    "Kiedy",
    "Jak działa mój mózg",
    "Jak się poprawiam",
    "Słownik",
];
const TYTUL: &str = "Od A do Z";
const SEKCJA_GEN: [(&str, &str); 5] = [
    ("agenci", "Zespół"),
    ("skille", "Zespół"),
    ("arsenal", "Co mogę"),
    ("sciezki", "Gdzie co jest"),
    ("harmonogram", "Kiedy"),
];

/// `mapa.render_arsenal(tekst)`: zasoby z sekcji `## Zasoby`, dosłownie po jednym wpisie w linii.
pub fn render_arsenal(arsenal: &str) -> String {
    let mut w_srodku = false;
    let mut wynik = Vec::new();
    for linia in arsenal.lines() {
        if !w_srodku {
            if linia.trim_end() == "## Zasoby" {
                w_srodku = true;
            }
            continue;
        }
        if linia.starts_with("## ") {
            break;
        }
        if linia.starts_with("- ") {
            wynik.push(linia.trim_end().to_owned());
        }
    }
    wynik.join("\n")
}

/// `mapa.sekcje(tekst)`: sekcje `## ` w kolejności pliku (nazwa → treść bez nagłówka).
fn sekcje(tekst: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut biezaca: Option<String> = None;
    let mut tresc: Vec<&str> = Vec::new();
    let dodaj = |nazwa: Option<String>, tresc: &mut Vec<&str>, out: &mut Vec<(String, String)>| {
        if let Some(n) = nazwa {
            let t = tresc.join("\n");
            let t = t.trim_matches('\n').to_owned();
            if let Some((_, stara)) = out.iter_mut().find(|(k, _)| k.as_str() == n.as_str()) {
                if !stara.is_empty() {
                    stara.push_str("\n\n");
                }
                stara.push_str(&t);
            } else {
                out.push((n, t));
            }
        }
        tresc.clear();
    };
    for linia in tekst.split_inclusive('\n') {
        let bez_konca = linia.trim_end_matches(['\n', '\r']);
        if let Some(nazwa) = bez_konca.strip_prefix("## ") {
            dodaj(biezaca.take(), &mut tresc, &mut out);
            biezaca = Some(nazwa.trim().to_owned());
            continue;
        }
        if biezaca.is_some() {
            tresc.push(bez_konca);
        }
    }
    dodaj(biezaca.take(), &mut tresc, &mut out);
    out
}

/// `mapa.zloz(mapa_repo, None)`: sekcje w stałej kolejności, potem pozostałe w kolejności pliku.
fn zloz(mapa_repo: &str) -> Vec<(String, String)> {
    let repo = sekcje(mapa_repo);
    let mut kolejnosc: Vec<String> = SEKCJE.iter().map(|s| (*s).to_owned()).collect();
    for (n, _) in &repo {
        if !kolejnosc.contains(n) {
            kolejnosc.push(n.clone());
        }
    }
    let mut out = Vec::new();
    for nazwa in kolejnosc {
        if let Some((_, tekst)) = repo.iter().find(|(k, _)| *k == nazwa) {
            let t = tekst.trim().to_owned();
            if !t.is_empty() {
                out.push((nazwa, t));
            }
        }
    }
    out
}

const RDZEN_OPEN: &str = "<!-- Jarvo:RDZEN -->";
const RDZEN_CLOSE: &str = "<!-- /Jarvo:RDZEN -->";

fn bloki_rdzen(tekst: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut reszta = tekst;
    while let Some(start) = reszta.find(RDZEN_OPEN) {
        let po_otwarciu = start + RDZEN_OPEN.len();
        let Some(koniec) = reszta[po_otwarciu..].find(RDZEN_CLOSE) else {
            break;
        };
        let wewnatrz = &reszta[po_otwarciu..po_otwarciu + koniec];
        let wewnatrz = jarvo_fundament::system::py_strip(wewnatrz).to_owned();
        if !wewnatrz.is_empty() {
            out.push(wewnatrz);
        }
        reszta = &reszta[po_otwarciu + koniec + RDZEN_CLOSE.len()..];
    }
    out
}

fn usun_znaczniki_rdzen(tekst: &str) -> String {
    let mut out = String::new();
    let mut reszta = tekst;
    while let Some(start) = reszta.find(RDZEN_OPEN) {
        let po_otwarciu = start + RDZEN_OPEN.len();
        let Some(koniec) = reszta[po_otwarciu..].find(RDZEN_CLOSE) else {
            break;
        };
        out.push_str(&reszta[..start]);
        out.push_str(reszta[po_otwarciu..po_otwarciu + koniec].trim_matches('\n'));
        reszta = &reszta[po_otwarciu + koniec + RDZEN_CLOSE.len()..];
    }
    out.push_str(reszta);
    out
}

/// `mapa.rdzen(tekst, None, [], {})`: bloki RDZEN w kolejności sekcji.
pub fn rdzen(mapa_repo: &str) -> String {
    let mut czesci = Vec::new();
    for (nazwa, tekst) in zloz(mapa_repo) {
        let linie = bloki_rdzen(&tekst);
        if !linie.is_empty() {
            czesci.push(format!("### {nazwa}\n{}", linie.join("\n")));
        }
    }
    czesci.join("\n\n")
}

fn blok_gen(nazwa: &str, tresc: &str) -> String {
    let t = tresc.trim();
    let t = if t.is_empty() { "_brak danych_" } else { t };
    format!("<!-- Jarvo:GEN {nazwa} -->\n{t}\n<!-- /Jarvo:GEN {nazwa} -->")
}

fn wstaw_gen(nazwa_sekcji: &str, tekst: &str) -> String {
    let mut wynik = String::new();
    let mut reszta = tekst;
    while let Some(start) = reszta.find("<!-- Jarvo:GEN ") {
        let po = start + "<!-- Jarvo:GEN ".len();
        let Some(koniec_nazwy) = reszta[po..].find(" -->") else {
            break;
        };
        let nazwa = &reszta[po..po + koniec_nazwy];
        let po_otwarciu = po + koniec_nazwy + " -->".len();
        let close = format!("<!-- /Jarvo:GEN {nazwa} -->");
        let Some(koniec) = reszta[po_otwarciu..].find(&close) else {
            break;
        };
        wynik.push_str(&reszta[..start]);
        wynik.push_str(&blok_gen(nazwa, ""));
        reszta = &reszta[po_otwarciu + koniec + close.len()..];
    }
    wynik.push_str(reszta);
    for (nazwa, sekcja) in SEKCJA_GEN {
        let _ = (nazwa, sekcja, nazwa_sekcji);
    }
    wynik
}

/// `mapa.notatka(tekst, None, {}, tytul)`: pełna notatka mapy bez frontmatteru.
pub fn notatka(mapa_repo: &str, tytul: &str) -> String {
    let tytul = if tytul.is_empty() { TYTUL } else { tytul };
    let mut czesci = vec![
        format!("# {tytul}\n"),
        "**Jedno źródło prawdy o mnie: kim jestem, dla kogo i po co pracuję, co robię, co mogę, czego nie robię bez zgody, \
zespół, gdzie co jest, kiedy, jak działa mój mózg i jak się poprawiam. Skrót (rdzeń) mam w prompcie; tu szczegóły, \
sekcja po sekcji.**\n"
            .to_owned(),
    ];
    for (nazwa, tekst) in zloz(mapa_repo) {
        let tekst = usun_znaczniki_rdzen(&tekst);
        let tekst = wstaw_gen(&nazwa, &tekst);
        czesci.push(format!("## {nazwa}\n{}\n", tekst.trim()));
    }
    czesci.join("\n")
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn rdzen_i_notatka_z_blokami() {
        let mapa =
            "## Kim jestem\n<!-- Jarvo:RDZEN -->\n- sesja omp\n<!-- /Jarvo:RDZEN -->\n\n## Kiedy\nzwykły tekst\n";
        assert_eq!(rdzen(mapa), "### Kim jestem\n- sesja omp");
        let n = notatka(mapa, "Test");
        assert!(n.starts_with("# Test\n"));
        assert!(n.contains("## Kim jestem\n- sesja omp"));
        assert!(!n.contains("Jarvo:RDZEN"));
    }

    #[test]
    fn arsenal_tylko_pozycje_sekcji() {
        let tekst = "## Zasoby\n- GPU\n- Konto\n\n## Inne\n- Nie\n";
        assert_eq!(render_arsenal(tekst), "- GPU\n- Konto");
    }
}
