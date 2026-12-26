//! Pytania z sekcji decyzji raportów: karta z pytania, którego redaktor nie zabrał na listę, i to, czy agent rozstrzygnął
//! je już sam albo właściciel ma je na karcie. Bez modelu, słowami agenta.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use super::{
    Karta, NA_NIBY, PROSBA_O_PIENIADZE, PROSBA_O_REKE, PROSI, Pytanie, SLOWO, Tekst, Wpis, Zdanie, Znany, bez_ogonkow,
    fakty_w, mnoznik, pelne_nazwy, podobienstwo, rdzenie, slowa_od, ta_sama_nazwa, termin_wiersza, wartosc,
};

const ZDANIE_MAKS: usize = 220;
const TYTUL_MAKS: usize = 60;
/// Tyle słów polecenia musi paść w pytaniu, żeby mówiły o tym samym.
const TO_SAMO: f64 = 0.4;
/// Najdłuższa końcówka imienia: „Traderowi”, „Translatorami”.
const ODMIANA_MAKS: usize = 4;

static RADZI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:rekomenduj[eę] (?P<pl>tak|nie)\b|recommend(?:ation)?:? (?P<en>yes|no)(?:[,.;:]|\s+(?:because|since|as)\b|\s*$))").expect("stały wzorzec")
});
/// „A czy B?”: samo „Tak” nie mówi, co wybrał. „Robimy czy odpuszczamy?” to dalej „tak” albo „nie”.
static WYBOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\S[^?]*\b(?:czy|or)\s").expect("stały wzorzec"));
static ODPUSCIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:czy (?:odpu[sś]|rezygn|zostawia|nie\b)|or (?:drop|skip|pass|leave|not|no)\b)")
        .expect("stały wzorzec")
});
/// Pytanie o fakt: odpowiedź się pisze, a nie klika.
static O_FAKT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:z |na |w |od |do )?(?:kto|kogo|komu|co|czego|jak\w*|któr\w+|ile|kiedy|gdzie|dokąd|podaj|wskaż|who|what|which|when|where|how)\b")
        .expect("stały wzorzec")
});
static ZE_SCIEZKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)[`(]?(?:~|/home)/\S+").expect("stały wzorzec"));
static KONIEC_ZDANIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?](?:\s+|$)").expect("stały wzorzec"));
/// „1 mln słów”: model tłumaczył tak tokeny, a to inna wielkość.
static SLOWA_Z_LICZBA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?P<ile>(?P<liczba>\d+(?:[ ,.]\d+)*)(?:\s*(?P<skala>mln|tys\.?|mld|million|thousand|billion|k|m))?)\s+(?P<co>słów|słowa|words)\b")
        .expect("stały wzorzec")
});
static LICZBA_TOKENOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<liczba>\d+(?:[ ,.]\d+)*)(?:\s*(?P<skala>mln|tys\.?|mld|million|thousand|billion|k|m))?\s+token",
    )
    .expect("stały wzorzec")
});

fn czyste(tekst: &str) -> String {
    let t = tekst.replace(['*', '`'], "");
    let t = t.trim_start_matches(|c: char| c.is_ascii_digit() || " .)•-!".contains(c));
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Nagłówek sprawy: „Brand kit Translatora” z „Brand kit Translatora: zatwierdzić jako wiążący?”.
fn naglowek(tekst: &str) -> Option<&str> {
    let (n, reszta) = tekst.split_once(": ")?;
    (n.chars().count() <= TYTUL_MAKS && !n.contains('?') && !reszta.trim().is_empty()).then_some(n)
}

/// Wiersz sekcji decyzji naprawdę o coś prosi; reszta to notatki agenta.
pub fn prosi(tekst: &str) -> bool {
    PROSI.is_match(tekst) && !NA_NIBY.is_match(tekst)
}

pub fn termin_pytania(tekst: &str, ts: f64) -> Option<f64> {
    termin_wiersza(&czyste(tekst), ts)
}

/// Karta z jednym pytaniem z raportu słowami agenta: ma te same przyciski co karty redaktora. Tekst w obu językach jest
/// ten sam, bo nikt go nie tłumaczył.
pub fn karta_z_pytania(w: &Wpis, tresc: &str, teraz: f64) -> Karta {
    let sam = |t: &str| Tekst {
        pl: t.to_owned(),
        en: t.to_owned(),
    };
    let calosc = czyste(tresc);
    let ciecie = calosc
        .find('?')
        .map(|i| i + 1)
        .or_else(|| KONIEC_ZDANIA.find(&calosc).map(|m| m.start() + 1))
        .unwrap_or(calosc.len());
    let (pytanie, reszta) = calosc.split_at(ciecie);
    // o co chodzi, mówi samo pytanie bez nagłówka („Higgsfield: z jakiego konta publikować?”)
    let sedno = naglowek(pytanie).map_or(pytanie, |n| pytanie[n.len() + 2..].trim());
    let wybor = !O_FAKT.is_match(sedno)
        && WYBOR.is_match(sedno.trim_start_matches("Czy ").trim_start_matches("czy "))
        && !ODPUSCIC.is_match(sedno);
    let mut zdania = Vec::new();
    let mut od = 0;
    let konce: Vec<usize> = KONIEC_ZDANIA
        .find_iter(reszta)
        .map(|m| m.end())
        .chain([reszta.len()])
        .collect();
    for k in konce {
        let z = reszta[od..k].trim();
        od = k;
        // ścieżki plików są w pełnym raporcie
        if z.chars().count() >= 12 && !ZE_SCIEZKA.is_match(z) && zdania.len() < 2 {
            zdania.push(Zdanie {
                t: sam(&super::skroc(z, ZDANIE_MAKS)),
                z: vec![w.id.clone()],
            });
        }
    }
    let powod = match () {
        () if PROSBA_O_PIENIADZE.is_match(&calosc) => "platnosc",
        () if PROSBA_O_REKE.is_match(&calosc) => "reka",
        () if O_FAKT.is_match(sedno) => "dane",
        () => "cel",
    };
    Karta {
        rodzaj: "decyzja".to_owned(),
        tytul: sam(naglowek(&calosc).unwrap_or(pytanie)),
        zdania,
        pytania: vec![Pytanie {
            t: sam(pytanie.trim()),
            z: vec![w.id.clone()],
            radzi: RADZI.captures(&calosc).map(|c| match c.name("pl") {
                Some(rada) => rada.as_str().to_lowercase(),
                None if c["en"].eq_ignore_ascii_case("yes") => "tak".to_owned(),
                None => "nie".to_owned(),
            }),
            dane: (O_FAKT.is_match(sedno) || wybor) && powod != "reka",
            termin: termin_wiersza(&calosc, w.ts),
            powod: powod.to_owned(),
            od: teraz,
            ..Pytanie::default()
        }],
        profil: w.profil.clone(),
        zrodla: vec![w.id.clone()],
        ..Karta::default()
    }
}

/// Imiona agentów tej instalacji z nazw rozmówców i profili („jarvo-hacker”, „steveJOBS”): rozróżniają sprawy, które poza
/// imieniem brzmią tak samo. Jarvo mówi za wszystkich, a krótkie i wielowyrazowe nazwy zlewają się ze zwykłymi słowami.
pub fn imiona_agentow<S: AsRef<str>>(nazwy: impl IntoIterator<Item = S>) -> Vec<String> {
    let mut imiona: Vec<String> = Vec::new();
    for n in nazwy {
        let n = bez_ogonkow(n.as_ref().trim());
        let n = n.strip_prefix("jarvo-").unwrap_or(&n);
        if n.len() >= 4 && n != "jarvo" && n.chars().all(char::is_alphanumeric) && !imiona.iter().any(|i| i == n) {
            imiona.push(n.to_owned());
        }
    }
    imiona
}

/// Imię, którego odmianą jest to słowo: „Traderowi” i „Tradera” to „trader”.
fn imie<'a>(slowo: &str, imiona: &'a [String]) -> Option<&'a String> {
    let slowo = bez_ogonkow(slowo);
    imiona
        .iter()
        .find(|i| slowo.starts_with(i.as_str()) && slowo.len() - i.len() <= ODMIANA_MAKS)
}

/// Agenci wymienieni w tekście z wielkiej litery („Trader”, „steveJOBS”).
fn agenci<'a>(tekst: &str, imiona: &'a [String]) -> Vec<&'a String> {
    SLOWO
        .find_iter(tekst)
        .filter(|m| m.as_str().chars().any(char::is_uppercase))
        .filter_map(|m| imie(m.as_str(), imiona))
        .collect()
}

/// Nazwy w pytaniu razem z agentami, których `pelne_nazwy` pomija jako znanych.
pub(super) fn nazwy_i_agenci(tekst: &str, imiona: &[String]) -> Vec<String> {
    let nazwy = pelne_nazwy(tekst).into_iter().filter(|n| imie(n, imiona).is_none());
    nazwy.chain(agenci(tekst, imiona).into_iter().cloned()).collect()
}

/// Polecenie `zlecenie` („Czy Hacker ma zarejestrować się w FrontierOR?”), które agent rozstrzygnął według zasady, dotyczy
/// tego pytania z jego raportu. Wszystkie nazwy z polecenia muszą paść w pytaniu: „brand kit Tradera” to nie Translatora.
pub fn rozstrzyga(zlecenie: &str, agent: &str, pytanie: &str, imiona: &[String]) -> bool {
    let agent = agent.trim_start_matches("jarvo-");
    let jego = |n: &str| n == "jarvo" || ta_sama_nazwa(n, agent);
    let slowa: HashSet<String> = rdzenie(zlecenie)
        .into_iter()
        .filter(|r| {
            !matches!(r.as_str(), "czy" | "mam" | "się" | "albo" | "lub") && !jego(r) && !agent.starts_with(r.as_str())
        })
        .collect();
    let wspolne = slowa.intersection(&rdzenie(pytanie)).count() as f64;
    // słowa są tanie i odsiewają prawie wszystko, nazwy to kilka wyrażeń regularnych na słowo
    if wspolne < TO_SAMO * slowa.len() as f64 {
        return false;
    }
    let nazwy: Vec<String> = nazwy_i_agenci(zlecenie, imiona)
        .into_iter()
        .filter(|n| !jego(n))
        .collect();
    let w_pytaniu = nazwy_i_agenci(&format!("Sprawa {}", czyste(pytanie)), imiona);
    !nazwy.is_empty() && nazwy.iter().all(|n| w_pytaniu.iter().any(|p| ta_sama_nazwa(n, p)))
}

/// Zdanie redaktora powtarza treść tego pytania: mówi o tym samym agencie i tymi samymi słowami.
pub fn zdanie_o_pytaniu(zdanie: &str, pytanie: &str, imiona: &[String]) -> bool {
    let (w_zdaniu, w_pytaniu) = (agenci(zdanie, imiona), agenci(pytanie, imiona));
    !w_zdaniu.is_empty()
        && w_zdaniu.iter().all(|n| w_pytaniu.contains(n))
        && rdzenie(zdanie).intersection(&rdzenie(pytanie)).count() >= 4
}

/// Które pytanie z karty (`pytania`, potem `dawne`) to to samo pytanie co `pytanie` z raportu. Karta bez pytań o tej
/// samej sprawie daje `Some(None)`.
pub fn na_karcie(k: &Karta, pytanie: &str, imiona: &[String]) -> Option<Option<usize>> {
    let pytanie = czyste(pytanie);
    let wszystkie: Vec<&Pytanie> = k.pytania.iter().chain(&k.dawne).collect();
    if let Some(i) = wszystkie
        .iter()
        .position(|p| !p.t.pl.is_empty() && pytanie.starts_with(&p.t.pl))
    {
        return Some(Some(i));
    }
    let opis = std::iter::once(k.tytul.pl.as_str())
        .chain(k.zdania.iter().map(|z| z.t.pl.as_str()))
        .chain(wszystkie.iter().map(|p| p.t.pl.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    // „Brand kit Tradera” i „Brand kit Translatora” różni tylko nazwa, a reszta zdania jest ta sama
    let czyje = agenci(naglowek(&pytanie).unwrap_or_default(), imiona);
    if !czyje.is_empty() && agenci(&opis, imiona).iter().all(|n| !czyje.contains(n)) {
        return None;
    }
    let nazwy = naglowek(&pytanie)
        .map(|n| pelne_nazwy(&format!("Sprawa {n}")))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| pelne_nazwy(&pytanie));
    if !Znany::nowy(&opis).mowi_o(&nazwy, &slowa_od(&pytanie, 4), &fakty_w(&pytanie)) {
        return None;
    }
    Some(najblizsze(k, &pytanie))
}

/// Pytanie karty (`pytania`, potem `dawne`) najbliższe temu z raportu, gdy wiadomo, że to jego karta.
pub fn najblizsze(k: &Karta, pytanie: &str) -> Option<usize> {
    let slowa = rdzenie(pytanie);
    let bliskie = |p: &Pytanie| podobienstwo(&slowa, &rdzenie(&p.t.pl));
    k.pytania
        .iter()
        .chain(&k.dawne)
        .map(bliskie)
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// „1 mln słów” na karcie, gdy raport mówi o 1 mln tokenów: karta ma mówić to, co raport.
pub fn popraw_jednostki(k: &mut Karta, zrodla: &[&str]) {
    // „100 tys.” i „100 000” to ta sama wielkość, a „100” inna
    let wielkosc = |c: &regex::Captures<'_>| {
        let skala = c.name("skala").map_or(1.0, |s| mnoznik(s.as_str()));
        wartosc(&c["liczba"]).map(|w| (w * skala).round() as i64)
    };
    let wielkosci = |r: &Regex| -> HashSet<i64> {
        let trafienia = zrodla.iter().flat_map(|z| r.captures_iter(z));
        trafienia.filter_map(|c| wielkosc(&c)).collect()
    };
    let mut tokeny = wielkosci(&LICZBA_TOKENOW);
    // gdy raport podaje tę samą liczbę słów, nie wiadomo, o której mówi karta
    let slowa = wielkosci(&SLOWA_Z_LICZBA);
    tokeny.retain(|t| !slowa.contains(t));
    if tokeny.is_empty() {
        return;
    }
    let popraw = |t: &mut String| {
        let nowy = SLOWA_Z_LICZBA.replace_all(t, |c: &regex::Captures<'_>| {
            if !wielkosc(c).is_some_and(|w| tokeny.contains(&w)) {
                return c[0].to_owned();
            }
            let na = match c["co"].to_lowercase().as_str() {
                "words" => "tokens",
                "słowa" => "tokeny",
                _ => "tokenów",
            };
            format!("{} {na}", c["ile"].trim_end())
        });
        if let std::borrow::Cow::Owned(n) = nowy {
            *t = n;
        }
    };
    let zdania = k.zdania.iter_mut().map(|z| &mut z.t);
    for t in std::iter::once(&mut k.tytul).chain(zdania) {
        popraw(&mut t.pl);
        popraw(&mut t.en);
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    fn flota() -> Vec<String> {
        imiona_agentow([
            "Jarvo",
            "jarvo-hacker",
            "steveJOBS",
            "TRADER",
            "Translator",
            "jarvo-web",
            "Próba silników",
        ])
    }

    fn wpis(tekst: &str) -> Wpis {
        Wpis {
            id: "w".to_owned(),
            profil: "jarvo".to_owned(),
            tekst: tekst.to_owned(),
            ts: 1_798_104_000.0,
            ..Wpis::default()
        }
    }

    /// Prawdziwe pytania z raportów i polecenia z 24 i 25.12.2026.
    #[test]
    fn polecenie_rozstrzyga_swoje_pytanie_a_nie_podobne() {
        let trader = "Brand kit Tradera: zatwierdzić jako wiążący? Pliki leżą w /home/x/brands/trader/. Rekomenduję tak, bo bez zatwierdzenia Trader traktuje kit jako szkic.";
        let translator = "Brand kit Translatora: zatwierdzić jako wiążący? Pliki leżą w /home/x/brands/translator/. Rekomenduję tak, bo bez zatwierdzenia Translator traktuje kit jako szkic.";
        let frontier = "FrontierOR Challenge (ocena 6, 21 000 USD, rejestracja do 30.12 04:59 UTC, nowe konto w sejfie): zarejestrować w turze z przeglądarką?";
        let terminal = "Terminal 3 (submisja 16:59 CET): budujemy czy odpuszczamy? Brak projektu i konta Terminal 3 Developer Platform SDK; bez decyzji i projektu nie oddajemy.";
        let oobe =
            "OOBE (submisja 23:59 CET): fundujemy portfel agenta Steve Capital (min. 20 USDC w SOL) czy odpuszczamy?";
        let kit = "Czy mam zatwierdzić materiały marki Trader jako wiążące?";
        for (zlecenie, agent, pytanie, tak) in [
            (kit, "jarvo", trader, true),
            (kit, "jarvo", translator, false),
            (
                "Czy Jarvo ma przydzielić Traderowi telefon third i zlecić brand kit obu?",
                "jarvo",
                trader,
                false,
            ),
            (
                "Czy Hacker ma zarejestrować się w FrontierOR?",
                "jarvo-hacker",
                frontier,
                true,
            ),
            (
                "Czy Hacker ma zrobić plan i konto Vecura do AI4Life?",
                "jarvo-hacker",
                frontier,
                false,
            ),
            (
                "Czy Hacker ma odpuścić Terminal 3, bo nie ma projektu ani konta?",
                "jarvo-hacker",
                terminal,
                true,
            ),
            (
                "Czy Hacker ma odpuścić Terminal 3, bo nie ma projektu ani konta?",
                "jarvo-hacker",
                oobe,
                false,
            ),
            (
                "Czy wysłać formularz Hugging Face Wild Card ręcznie z Twojej przeglądarki albo dać zgodę na confirm w cronie na telefonie?",
                "jarvo-stevejobs",
                "Hugging Face Wild Card: wysłać formularz ręcznie z Twojej przeglądarki (albo dać zgodę na confirm w cronie na telefonie)?",
                true,
            ),
        ] {
            assert_eq!(
                rozstrzyga(zlecenie, agent, pytanie, &flota()),
                tak,
                "{zlecenie} / {pytanie}"
            );
        }
    }

    #[test]
    fn pytanie_z_raportu_staje_sie_karta_z_wlasciwymi_przyciskami() {
        let k = |t: &str| karta_z_pytania(&wpis(t), t, 5.0);
        let kit = k(
            "2. **Brand kit Translatora**: zatwierdzić jako wiążący? Pliki leżą w /home/x/translator/. Rekomenduję tak, bo bez zatwierdzenia Translator traktuje kit jako szkic.",
        );
        assert_eq!(
            (kit.tytul.pl.as_str(), kit.pytania[0].t.pl.as_str()),
            (
                "Brand kit Translatora",
                "Brand kit Translatora: zatwierdzić jako wiążący?"
            )
        );
        assert_eq!(
            kit.zdania.iter().map(|z| z.t.pl.as_str()).collect::<Vec<_>>(),
            ["Rekomenduję tak, bo bez zatwierdzenia Translator traktuje kit jako szkic."]
        );
        assert_eq!(
            (kit.pytania[0].radzi.as_deref(), kit.pytania[0].dane, kit.pytania[0].od),
            (Some("tak"), false, 5.0)
        );
        for (t, dane, powod) in [
            (
                "OOBE: fundujemy portfel agenta Steve Capital (min. 20 USDC w SOL) czy odpuszczamy?",
                false,
                "platnosc",
            ),
            ("Zoo: budujemy w święta czy odpuszczamy?", false, "cel"),
            ("Czy budować oba, czy skupić się na Solana?", true, "cel"),
            ("Higgsfield: z jakiego konta X publikować?", true, "dane"),
            ("Podaj lata doświadczenia i miasto. Bez tego nie ruszę.", true, "dane"),
            ("Czy wysłać szkic do ALBERT?", false, "cel"),
            ("Should we build both, or focus on Solana?", true, "cel"),
            ("Zoo: do we build it over Christmas or drop it?", false, "cel"),
            ("Fireworks: przejdziesz captchę, żeby zapis ruszył?", false, "reka"),
        ] {
            let p = &k(t).pytania[0];
            assert_eq!((p.dane, p.powod.as_str()), (dane, powod), "{t}");
        }
        for (t, radzi) in [
            (
                "Brand kit: approve it as final? I recommend yes, the agent needs it.",
                Some("tak"),
            ),
            ("Ads: raise the budget? Recommendation: no.", Some("nie")),
            ("Site: publish it? I recommend no changes before Monday.", None),
        ] {
            assert_eq!(k(t).pytania[0].radzi.as_deref(), radzi, "{t}");
        }
    }

    #[test]
    fn karta_mowi_o_tym_samym_pytaniu() {
        let t = |t: &str| Tekst {
            pl: t.to_owned(),
            en: String::new(),
        };
        let karta = Karta {
            tytul: t("Konkurs OOBE"),
            pytania: vec![
                Pytanie {
                    t: t("Czy zapisać nas na Sarvam?"),
                    ..Pytanie::default()
                },
                Pytanie {
                    t: t("Zasilić portfel agenta 20 USDC?"),
                    ..Pytanie::default()
                },
            ],
            ..Karta::default()
        };
        assert_eq!(
            na_karcie(
                &karta,
                "OOBE (submisja 23:59): fundujemy portfel agenta (min. 20 USDC) czy odpuszczamy?",
                &flota()
            ),
            Some(Some(1))
        );
        assert_eq!(
            na_karcie(
                &karta,
                "Terminal 3 (submisja 16:59): budujemy czy odpuszczamy?",
                &flota()
            ),
            None
        );
        let swoja = "Brand kit Translatora: zatwierdzić jako wiążący? Pliki leżą w /home/x.";
        assert_eq!(
            na_karcie(&karta_z_pytania(&wpis(swoja), swoja, 0.0), swoja, &flota()),
            Some(Some(0))
        );
        let cudza = "Brand kit Tradera: zatwierdzić jako wiążący? Pliki leżą w /home/x.";
        assert_eq!(
            na_karcie(&karta_z_pytania(&wpis(swoja), swoja, 0.0), cudza, &flota()),
            None
        );
        // agent, którego nie ma w tym repozytorium, z cudzej instalacji
        let (kucharz, piekarz) = (
            "Menu Kucharza: zatwierdzić jako wiążące? Pliki leżą w /home/x.",
            "Menu Piekarza: zatwierdzić jako wiążące? Pliki leżą w /home/x.",
        );
        let obca = imiona_agentow(["jarvo-kucharz", "Piekarz"]);
        assert_eq!(
            na_karcie(&karta_z_pytania(&wpis(kucharz), kucharz, 0.0), piekarz, &obca),
            None
        );
        assert!(zdanie_o_pytaniu(
            "Kucharz czeka, aż zatwierdzisz jego menu jako wiążące.",
            "Menu Kucharza: zatwierdzić menu jako wiążące?",
            &obca
        ));
        let epoch = "Epoch AI Researcher (59e3): formularz wymaga Twojego dokumentu Google Doc i linku.";
        let karta = Karta {
            tytul: t("steveJOBS pyta o dokument Epoch AI"),
            pytania: vec![Pytanie {
                t: t("Czy wypełnisz dokument Google Doc dla Epoch AI i podasz link do formularza?"),
                ..Pytanie::default()
            }],
            ..Karta::default()
        };
        assert_eq!(na_karcie(&karta, epoch, &flota()), Some(Some(0)));
    }

    #[test]
    fn zdanie_mowi_o_pytaniu_swojego_agenta() {
        let pytanie = |kto: &str| {
            format!(
                "Brand kit {kto}a: zatwierdzić jako wiążący? Rekomenduję tak, bo bez zatwierdzenia {kto} traktuje kit jako szkic."
            )
        };
        let zdanie = "Bez Twojego zatwierdzenia Trader traktuje swój wygląd marki jako szkic.";
        assert!(zdanie_o_pytaniu(zdanie, &pytanie("Trader"), &flota()));
        assert!(!zdanie_o_pytaniu(zdanie, &pytanie("Translator"), &flota()));
        assert!(!zdanie_o_pytaniu(
            "Trader i Translator mają gotowe zestawy marki.",
            &pytanie("Trader"),
            &flota()
        ));
    }

    #[test]
    fn slowa_wracaja_do_tokenow_tylko_gdy_tak_mowi_raport() {
        let mut k = Karta {
            zdania: vec![Zdanie {
                t: Tekst {
                    pl: "Regolo ma limit 1 mln słów dziennie i opis na 300 słów.".to_owned(),
                    en: "Regolo has a limit of 1 million words a day.".to_owned(),
                },
                z: Vec::new(),
            }],
            ..Karta::default()
        };
        popraw_jednostki(&mut k, &["bez liczb"]);
        assert!(k.zdania[0].t.pl.contains("1 mln słów"));
        popraw_jednostki(&mut k, &["Regolo AI: modele po 1 mln tokenów dziennie."]);
        assert_eq!(
            (k.zdania[0].t.pl.as_str(), k.zdania[0].t.en.as_str()),
            (
                "Regolo ma limit 1 mln tokenów dziennie i opis na 300 słów.",
                "Regolo has a limit of 1 million tokens a day."
            )
        );
        assert!(
            !super::super::OBCE_SLOWA.is_match("Limit 1 mln tokenów dziennie."),
            "karta może mówić o tokenach"
        );
        let regolo = |zrodlo: &str| {
            let mut k = Karta {
                tytul: Tekst {
                    pl: "Limit 100 tys. słów, opis na 100 słów, razem 5 słów.".to_owned(),
                    en: String::new(),
                },
                ..Karta::default()
            };
            popraw_jednostki(&mut k, &[zrodlo]);
            k.tytul.pl
        };
        for zrodlo in ["Limit 100 tys. tokenów dziennie.", "Limit 100 000 tokenów dziennie."] {
            assert_eq!(
                regolo(zrodlo),
                "Limit 100 tys. tokenów, opis na 100 słów, razem 5 słów.",
                "tysiące to nie setki, a zapis wielkości nie ma znaczenia"
            );
        }
        assert_eq!(
            regolo("Najwyżej 5 tokenów i 5 słów."),
            "Limit 100 tys. słów, opis na 100 słów, razem 5 słów.",
            "raport mówi tą liczbą o jednym i drugim"
        );
    }
}
