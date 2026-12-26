//! Główne tematy: dopisywanie wpisów do sekcji, przenoszenie najstarszych linii i blok przypomnienia przed turą.
//!
//! Zasada: linia nigdy nie znika. Nowa wersja faktu wchodzi na górę sekcji, a stara w całości idzie do Dziennika
//! z datą i odesłaniem; gdy sekcja przekroczy limit, najstarsze linie idą dosłownie do `tematy/dziennik/`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::skrot::hex;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::jezyk;
use jarvo_skarbiec::jezyki::Slowa;
use jarvo_skarbiec::skarbiec::{DATA_RE, FOLDERY_SKARBCA, STOPSLOWA, Skarbiec, aliasy_notatki, dzis, podziel, sklej};
use jarvo_skarbiec::tematy::{
    Czesci, DZIENNIKI, SEKCJE, Sekcja, TEMATY, bez_zrodel, data_i_tresc, jest_tematem, lista, napisy, sama_tresc,
    sekcja, sekcja_naglowka,
};
use sha1::{Digest, Sha1};

use crate::kompilacja::tekst::{normalizuj_spacje, rdzenie, skroc, szczegoly, to_samo_zdanie};
use crate::przed::przytnij;
use crate::szukanie::{ma_fraze, slowa_lista};

pub(crate) const MAX_ZNAKOW_WPISU: usize = 600;
const MAX_ZNAKOW_CYTATU: usize = 200;
const STANU_W_PRZYPOMNIENIU: usize = 8;
const DECYZJI_W_PRZYPOMNIENIU: usize = 4;
const INNYCH_W_PRZYPOMNIENIU: usize = 6;
const ZNAKOW_LINII: usize = 210;
/// Spis głównych tematów w stałym bloku promptu.
const ZNAKOW_SPISU: usize = 2000;
const SPIS_WSTEP_EN: &str = "\n\n## The owner's main topics\nFull topic: `wiedza_czytaj` with the path. The sentence says where we stand; for a detail, read the topic first.";
const SPIS_WSTEP: &str = "\n\n## Główne tematy właściciela\nCałość tematu: `wiedza_czytaj` ze ścieżką. Zdanie mówi, na czym stoimy; przy pytaniu o szczegół najpierw przeczytaj temat.";
/// Tyle dobranych linii najwyżej z jednej sekcji, żeby plan nie zasłonił ostatnich wydarzeń ani na odwrót.
const Z_JEDNEJ_SEKCJI: usize = 3;
/// Początki słów pytania, które mówią, o którą część tematu chodzi (numer w `SEKCJE`).
const O_CO_PYTA: [(usize, Slowa); 5] = [
    (
        1,
        Slowa::nowe(
            &["zasad", "decyz", "ustal", "mowil", "chce", "chcial", "kazal"],
            &["rule", "decid", "decis", "agree", "want", "said"],
        ),
    ),
    (
        2,
        Slowa::nowe(
            &["plan", "dalej", "zosta", "nastepn"],
            &["next", "left", "remain", "todo"],
        ),
    ),
    (
        3,
        Slowa::nowe(
            &["czemu", "dlaczego", "blad", "problem", "nauczy", "mierz"],
            &["why", "error", "mistake", "learn", "lesson"],
        ),
    ),
    (4, Slowa::nowe(&["link", "repo", "badani"], &["research"])),
    (
        6,
        Slowa::nowe(
            &[
                "ostatni", "skonczyl", "wynik", "pomiar", "mierz", "test", "ranking", "miejsc", "poprawi",
            ],
            &["last", "latest", "recent", "result", "measur", "score", "happen"],
        ),
    ),
];

/// Rdzenie słów do porównania pytania z linią: krócej niż `rdzenie`, żeby „wolne” trafiło w „wolny”.
fn krotkie(s: &str) -> HashSet<String> {
    slowa_lista(s)
        .into_iter()
        .filter(|w| w.chars().count() >= 2 && !STOPSLOWA.contains(w))
        .map(|w| w.chars().take((w.chars().count() - 1).clamp(4, 5)).collect())
        .collect()
}

/// Od tylu punktów temat staje na początku przypomnienia.
const PROG_TEMATU: f64 = 3.0;

/// Temat w pamięci: ścieżka, tytuł, streszczenie, frazy, po których go poznać, i treść.
#[derive(Debug, Clone)]
pub(crate) struct Temat {
    pub rel: String,
    pub tytul: String,
    /// Na czym stoimy: pogrubione zdanie pod tytułem.
    pub streszczenie: String,
    /// O czym jest temat (`opis` z nagłówka): po tym poznaje się, co do niego należy.
    pub opis: String,
    pub frazy: Vec<Vec<String>>,
    pub tresc: String,
    /// Właściciel ma Jarva po angielsku.
    pub en: bool,
}

/// Jeden wpis do tematu.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wpis {
    pub sekcja: String,
    pub data: String,
    pub tekst: String,
    pub cytat: String,
    pub zrodlo: String,
    pub zastepuje: Vec<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dopisane {
    pub nowe: usize,
    pub powtorzone: usize,
    pub zastapione: usize,
}

pub(crate) fn wczytaj(sk: &Skarbiec) -> Result<Vec<Temat>, Blad> {
    let en = jezyk::angielski(sk);
    let mut out = Vec::new();
    for rel in lista(sk) {
        let n = sk.wczytaj(&rel)?;
        let mut frazy: Vec<Vec<String>> = Vec::new();
        let nazwy = std::iter::once(n.tytul.clone()).chain(aliasy_notatki(&n));
        for f in nazwy.map(|a| slowa_lista(&a)) {
            if !f.is_empty() && !frazy.contains(&f) {
                frazy.push(f);
            }
        }
        let opis =
            n.fm.get("opis")
                .and_then(Value::as_str)
                .unwrap_or(&n.streszczenie)
                .to_owned();
        out.push(Temat {
            rel,
            opis,
            tytul: n.tytul,
            streszczenie: n.streszczenie,
            frazy,
            tresc: n.tresc,
            en,
        });
    }
    Ok(out)
}

/// Spis głównych tematów do stałego bloku promptu: nazwa, zdanie „W skrócie” i ścieżka, zawsze w tej samej kolejności.
/// Zmienia się tylko razem z notatkami tematów, czyli po kompilacji, więc pamięć podręczna promptu u dostawcy trzyma.
pub(crate) fn spis(sk: &Skarbiec) -> Result<String, Blad> {
    let tematy = wczytaj(sk)?;
    if tematy.is_empty() {
        return Ok(String::new());
    }
    // przy wielu tematach skracają się zdania wszystkich, nie znika żaden temat
    let zloz = |znakow: usize| {
        let mut out = String::from(if tematy[0].en { SPIS_WSTEP_EN } else { SPIS_WSTEP });
        for t in &tematy {
            out.push_str(&format!("\n- {} (`{}`)", t.tytul, t.rel));
            if znakow > 0 && !t.streszczenie.is_empty() {
                out.push_str(&format!(": {}", przytnij(&t.streszczenie, znakow)));
            }
        }
        out
    };
    Ok((4..=18)
        .rev()
        .map(|n| zloz(10 * n))
        .find(|s| s.chars().count() <= ZNAKOW_SPISU)
        .unwrap_or_else(|| zloz(0)))
}

/// Ile różnych nazw tematu pada w słowach.
pub(crate) fn trafione_frazy(t: &Temat, slowa: &[String]) -> usize {
    t.frazy.iter().filter(|f| ma_fraze(slowa, f)).count()
}

/// Numer linii dla modelu: skrót treści, więc działa także wtedy, gdy w międzyczasie doszły inne linie.
pub(crate) fn numer(linia: &str) -> String {
    hex(&Sha1::digest(linia.as_bytes())[..3])
}

/// Czy fakt o tych szczegółach i słowach już stoi w którejś z linii: te same liczby i przeczenia, 80% słów i żadne
/// słowo zamienione na inne (`to_samo_zdanie`).
fn jest_wsrod(tekst: &str, linie: &[(Vec<String>, HashSet<String>)]) -> bool {
    let (dane, slowa) = (szczegoly(tekst), rdzenie(tekst));
    linie.iter().any(|(d, s)| *d == dane && to_samo_zdanie(&slowa, s))
}

fn odcisk(linia: &str) -> (Vec<String>, HashSet<String>) {
    let t = sama_tresc(linia); // liczby z cytatu nie robią z tego samego faktu nowego
    (szczegoly(&t), rdzenie(&t))
}

/// Odsyłacz do źródła wpisu: notatka albo wyciąg w skarbcu jako link, reszta słowami.
pub(crate) fn zrodlo_linii(sk: &Skarbiec, en: bool, zrodlo: &str) -> Result<String, Blad> {
    let mut linki = Vec::new();
    for z in zrodlo.split(';').map(str::trim).filter(|z| !z.is_empty()) {
        let baza = z.split('#').next().unwrap_or(z);
        if baza.contains('/') && !baza.contains("://") && sk.istnieje(baza)? {
            let napis = if baza.starts_with("zrodla/rozmowy/") {
                napisy::rozmowa(en).to_owned()
            } else if baza.starts_with("zrodla/karty/") {
                napisy::karta(en).to_owned()
            } else {
                // sekcja mówi więcej niż nazwa notatki, a długi napis zasłania sam fakt
                przytnij(z.rsplit(['/', '#']).next().unwrap_or(z), 45).replace(['|', '[', ']'], " ")
            };
            linki.push(format!("[[{z}|{napis}]]"));
        } else {
            linki.push(napisy::zrodlo(en, &skroc(&z.replace(['(', ')'], ""), 120)));
        }
    }
    linki.truncate(3);
    Ok(if linki.is_empty() {
        String::new()
    } else {
        format!(" ({})", linki.join(", "))
    })
}

fn wstaw_wg_daty(linie: &mut Vec<String>, linia: String) {
    let data = data_i_tresc(&linia).0.to_owned();
    let i = linie
        .iter()
        .position(|l| data_i_tresc(l).0 <= data.as_str())
        .unwrap_or(linie.len());
    linie.insert(i, linia);
}

/// Dopisuje wpisy do treści tematu. Zwraca nową treść, liczby i najstarsze linie, które nie mieszczą się w limitach.
pub(crate) fn dopisz(sk: &Skarbiec, tresc: &str, wpisy: &[Wpis]) -> Result<(String, Dopisane, Vec<String>), Blad> {
    let en = jezyk::angielski(sk);
    let mut cz = Czesci::z_tresci(tresc);
    let mut sekcje: Vec<(&'static Sekcja, Vec<String>)> = SEKCJE
        .iter()
        .map(|s| (s, cz.linie(s).into_iter().map(str::to_owned).collect()))
        .collect();
    let dziennik = SEKCJE.len() - 1;
    let mut znane = Vec::new();
    let mut nieaktualne = Vec::new();
    for l in sekcje.iter().flat_map(|(_, l)| l) {
        match napisy::dawna_tresc(data_i_tresc(l).1) {
            Some(t) => nieaktualne.push((data_i_tresc(l).0.to_owned(), odcisk(t))),
            None => znane.push(odcisk(l)),
        }
    }
    let mut wynik = Dopisane::default();
    for w in wpisy {
        let tekst = skroc(&normalizuj_spacje(&w.tekst), MAX_ZNAKOW_WPISU);
        let tekst = tekst.trim_start_matches("- ").trim();
        if tekst.is_empty() {
            continue;
        }
        let data = if DATA_RE.is_match(&w.data) {
            w.data.clone()
        } else {
            dzis()
        };
        // fakt już zastąpiony nie wraca ze starszej notatki; do dawnej decyzji może wrócić tylko nowsza rozmowa
        let odlozone = nieaktualne
            .iter()
            .any(|(d, o)| data <= *d && w.zastepuje.is_empty() && jest_wsrod(tekst, std::slice::from_ref(o)));
        // wpis, który wskazuje zastępowaną linię, jest zmianą: powtórką jest tylko wtedy, gdy mówi dokładnie to samo
        let powtorka = if w.zastepuje.is_empty() {
            jest_wsrod(tekst, &znane)
        } else {
            znane.contains(&odcisk(tekst))
        };
        if odlozone || powtorka {
            wynik.powtorzone += 1;
            continue;
        }
        let mut i = sekcja(&w.sekcja)
            .and_then(|s| SEKCJE.iter().position(|x| x.klucz == s.klucz))
            .unwrap_or(dziennik);
        let mut dawna = String::new();
        for nr in &w.zastepuje {
            let nr = nr.trim_matches(|c: char| !c.is_ascii_hexdigit());
            // decyzję właściciela zmienia tylko jego nowsza decyzja
            let znaleziona = sekcje[..dziennik].iter().enumerate().find_map(|(j, (s, l))| {
                if s.klucz == "decyzja" && w.sekcja != "decyzja" {
                    return None;
                }
                l.iter().position(|x| numer(x) == nr).map(|k| (j, k))
            });
            let Some((j, k)) = znaleziona else {
                continue;
            };
            let stara_data = data_i_tresc(&sekcje[j].1[k]).0.to_owned();
            if stara_data > data {
                i = dziennik; // wpis ze starszej rozmowy nie cofa nowszego stanu
                continue;
            }
            let stara = sekcje[j].1.remove(k);
            let gdzie = sekcje[j].0.naglowek(en);
            let linia = format!(
                "- {data} · {}",
                napisy::nieaktualne(en, gdzie, stara.trim_start_matches("- "))
            );
            wstaw_wg_daty(&mut sekcje[dziennik].1, linia);
            dawna = stara_data;
            wynik.zastapione += 1;
        }
        let cytat = skroc(&normalizuj_spacje(&w.cytat), MAX_ZNAKOW_CYTATU);
        let cytat = if cytat.is_empty() || tekst.contains(&cytat) {
            String::new()
        } else {
            napisy::cytat(en, &cytat)
        };
        let dopisek = if dawna.is_empty() {
            String::new()
        } else {
            napisy::zastepuje(en, &dawna)
        };
        let linia = format!("- {data} · {tekst}{cytat}{dopisek}{}", zrodlo_linii(sk, en, &w.zrodlo)?);
        znane.push(odcisk(&linia));
        wstaw_wg_daty(&mut sekcje[i].1, linia);
        wynik.nowe += 1;
    }
    let mut nadmiar: Vec<String> = Vec::new();
    for i in 0..sekcje.len() {
        let limit = sekcje[i].0.limit;
        while sekcje[i].1.len() > limit {
            let Some(l) = sekcje[i].1.pop() else {
                break;
            };
            if i == dziennik {
                nadmiar.push(l);
            } else {
                let (d, t) = data_i_tresc(&l);
                let d = if d.is_empty() { dzis() } else { d.to_owned() };
                let linia = format!("- {d} · {}", napisy::przeniesione(en, sekcje[i].0.naglowek(en), t));
                wstaw_wg_daty(&mut sekcje[dziennik].1, linia);
            }
        }
    }
    for (s, linie) in &sekcje {
        if cz.linie(s) != linie.iter().map(String::as_str).collect::<Vec<_>>() {
            cz.ustaw_linie(s, linie);
        }
    }
    Ok((cz.zloz(en), wynik, nadmiar))
}

/// Zapisuje wpisy w notatce tematu, a nadmiar dosłownie w dzienniku miesiąca.
pub(crate) fn zapisz_wpisy(sk: &Skarbiec, rel: &str, wpisy: &[Wpis]) -> Result<Dopisane, Blad> {
    let n = sk.wczytaj(rel)?;
    let (tresc, wynik, nadmiar) = dopisz(sk, &n.tresc, wpisy)?;
    if tresc == n.tresc {
        return Ok(wynik);
    }
    let mut fm = n.fm.clone();
    fm.insert("zmieniono".to_owned(), Value::String(dzis()));
    let mut tresc = tresc;
    if !nadmiar.is_empty() {
        for d in odloz_do_dziennika(sk, rel, &n.tytul, &nadmiar)? {
            tresc = dodaj_powiazany(&tresc, &d);
        }
    }
    sk.zapisz_plik(rel, &sklej(&fm, &tresc))?;
    Ok(wynik)
}

/// Nagłówek, pod który dziennik miesiąca przyjmuje linie: polski i angielski.
const WPISY_DZIENNIKA: [&str; 2] = ["## Wpisy\n\n", "## Entries\n\n"];

fn odloz_do_dziennika(sk: &Skarbiec, rel: &str, tytul: &str, linie: &[String]) -> Result<Vec<String>, Blad> {
    let nazwa = rel.rsplit('/').next().unwrap_or(rel);
    let mut wg_miesiaca: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for l in linie {
        let d = data_i_tresc(l).0;
        let miesiac = if d.is_empty() { skroc(&dzis(), 7) } else { skroc(d, 7) };
        wg_miesiaca.entry(miesiac).or_default().push(l);
    }
    let mut out = Vec::new();
    for (miesiac, nowe) in wg_miesiaca {
        let cel = format!("{DZIENNIKI}/{nazwa} {miesiac}");
        let (mut fm, body) = if sk.istnieje(&cel)? {
            let n = sk.wczytaj(&cel)?;
            (n.fm, n.tresc)
        } else {
            let mut fm = Map::new();
            for (k, v) in [
                ("typ", "fakt"),
                ("utworzono", &dzis()),
                ("zmieniono", &dzis()),
                ("status", "aktualna"),
                ("zrodlo", rel),
            ] {
                fm.insert(k.to_owned(), Value::String(v.to_owned()));
            }
            let en = jezyk::angielski(sk);
            let (naglowek, opis) = if en {
                (
                    format!("Log: {tytul}, {miesiac}"),
                    format!("Older entries of the topic “{tytul}”, moved word for word when a section filled up."),
                )
            } else {
                (
                    format!("Dziennik: {tytul}, {miesiac}"),
                    format!("Starsze wpisy tematu „{tytul}”, przeniesione dosłownie, gdy sekcja się zapełniła."),
                )
            };
            let body = format!(
                "# {naglowek}\n\n**{opis}**\n\n{}## Powiązane\n- [[{rel}]]\n- hub: [[tematy/_hub-tematy]]\n",
                WPISY_DZIENNIKA[usize::from(en)]
            );
            (fm, body)
        };
        fm.insert("zmieniono".to_owned(), Value::String(dzis()));
        let wstawka: String = nowe.iter().map(|l| format!("{l}\n")).collect();
        let body = match WPISY_DZIENNIKA.iter().find_map(|h| body.find(h).map(|i| i + h.len())) {
            Some(i) => format!("{}{wstawka}{}", &body[..i], &body[i..]),
            // nagłówek ktoś zmienił ręcznie: wpisy i tak muszą tu wejść, bo z tematu już zniknęły
            None => format!(
                "{}\n\n{}{wstawka}",
                body.trim_end(),
                WPISY_DZIENNIKA[usize::from(jezyk::angielski(sk))]
            ),
        };
        sk.zapisz_plik(&cel, &sklej(&fm, &body))?;
        out.push(cel);
    }
    Ok(out)
}

/// Dokłada link do sekcji „Powiązane” (zakłada ją, gdy jej brak).
pub(crate) fn dodaj_powiazany(tresc: &str, cel: &str) -> String {
    if tresc.contains(&format!("- [[{cel}]]")) {
        return tresc.to_owned();
    }
    match tresc.rfind("## Powiązane\n") {
        Some(i) => {
            let i = i + "## Powiązane\n".len();
            format!("{}- [[{cel}]]\n{}", &tresc[..i], &tresc[i..])
        }
        None => format!("{}\n\n## Powiązane\n- [[{cel}]]\n", tresc.trim_end()),
    }
}

/// Treść nowego tematu; stałe sekcje pojawiają się z pierwszym wpisem.
pub(crate) fn szablon(tytul: &str, streszczenie: &str) -> String {
    format!(
        "# {tytul}\n\n**{}.**\n\n## Powiązane\n- hub: [[tematy/_hub-tematy]]\n",
        normalizuj_spacje(streszczenie).trim_end_matches('.')
    )
}

const HUB: &str = "tematy/_hub-tematy";
const HUB_EN: (&str, &str) = (
    "Main topics",
    "The most important threads, each in one note: where we stand, decisions, plan, lessons, links, open questions and a log. They appear on their own from your conversations or when you ask; entries are only ever added.",
);

/// Strona „Główne tematy” w języku właściciela. Zmienia tylko tytuł i zdanie, które sam Jarvo tam wpisał.
pub(crate) fn hub_w_jezyku(sk: &Skarbiec) -> Result<(), Blad> {
    let Some(f) = FOLDERY_SKARBCA.iter().find(|f| f.nazwa == TEMATY) else {
        return Ok(());
    };
    if !sk.istnieje(HUB)? {
        return Ok(());
    }
    let (stare, nowe) = if jezyk::angielski(sk) {
        ((f.tytul, f.opis), HUB_EN)
    } else {
        (HUB_EN, (f.tytul, f.opis))
    };
    let tekst = jarvo_skarbiec::skarbiec::czytaj_tekst_zastepczo(&sk.plik(HUB)?)?;
    let zmieniony = tekst
        .replacen(&format!("# {}\n", stare.0), &format!("# {}\n", nowe.0), 1)
        .replacen(stare.1, nowe.1, 1);
    if zmieniony != tekst {
        sk.zapisz_plik(HUB, &zmieniony)?;
    }
    Ok(())
}

/// Dokłada tematowi nazwy (`aliasy`), po których go poznać; istniejące zostają.
pub(crate) fn dodaj_aliasy(sk: &Skarbiec, rel: &str, nowe: &[String]) -> Result<(), Blad> {
    let p = sk.plik(rel)?;
    let tekst = jarvo_skarbiec::skarbiec::czytaj_tekst_zastepczo(&p)?;
    let (mut fm, body) = podziel(&tekst);
    let mut aliasy: Vec<Value> = match fm.get("aliasy") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let ile = aliasy.len();
    let klucz = |v: &Value| slowa_lista(v.as_str().unwrap_or(""));
    for a in nowe {
        let v = Value::String(skroc(&normalizuj_spacje(&a.replace([',', '"'], " ")), 40));
        if !klucz(&v).is_empty() && !aliasy.iter().any(|x| klucz(x) == klucz(&v)) {
            aliasy.push(v);
        }
    }
    aliasy.truncate(jarvo_skarbiec::skarbiec::MAX_ALIASOW);
    if aliasy.len() != ile {
        fm.insert("aliasy".to_owned(), Value::Array(aliasy));
        sk.zapisz_plik(rel, &sklej(&fm, &body))?;
    }
    Ok(())
}

/// Zmienia zdanie, o czym jest temat; zdanie pod tytułem, dopóki było jego kopią, idzie za nim.
pub(crate) fn zmien_opis(sk: &Skarbiec, rel: &str, opis: &str) -> Result<(), Blad> {
    let n = sk.wczytaj(rel)?;
    let mut fm = n.fm.clone();
    let stary = tekst_pythona(fm.get("opis").unwrap_or(&Value::Null));
    fm.insert("opis".to_owned(), Value::String(opis.to_owned()));
    let mut tresc = n.tresc;
    if n.streszczenie.is_empty() || stary.starts_with(n.streszczenie.trim_end_matches('…')) {
        let mut cz = Czesci::z_tresci(&tresc);
        cz.ustaw_skrot(opis);
        tresc = cz.zloz(jezyk::angielski(sk));
    }
    sk.zapisz_plik(rel, &sklej(&fm, &tresc))?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------ przypomnienie

fn tematy_z_linkow(ix: &Indeks, notatki: &[Value]) -> Result<HashMap<String, f64>, Blad> {
    let mut out: HashMap<String, f64> = HashMap::new();
    let db = ix.baza()?;
    let mut stmt = db.prepare("SELECT DISTINCT z FROM linki WHERE do_ = ? AND z LIKE 'tematy/%'")?;
    for n in notatki.iter().take(5) {
        let s = n.get("sciezka").and_then(Value::as_str).unwrap_or("");
        let baza = s.split('#').next().unwrap_or(s);
        let mut rows = stmt.query([baza])?;
        while let Some(r) = rows.next()? {
            let z: String = r.get(0)?;
            if jest_tematem(&z) {
                *out.entry(z).or_insert(0.0) += 0.75;
            }
        }
    }
    Ok(out)
}

/// Temat, którego dotyczy pytanie: nazwa w pytaniu, sekcja tematu wśród trafień szukania i notatki z niego.
pub(crate) fn temat_pytania(
    ix: &Indeks,
    q: &str,
    notatki: &[Value],
    trafienia: &[(String, usize)],
) -> Result<Option<Temat>, Blad> {
    let tematy = wczytaj(&ix.sk)?;
    if tematy.is_empty() {
        return Ok(None);
    }
    let slowa = slowa_lista(q);
    let mut punkty = tematy_z_linkow(ix, notatki)?;
    for (sciezka, miejsce) in trafienia {
        let baza = sciezka.split('#').next().unwrap_or(sciezka);
        if jest_tematem(baza) {
            *punkty.entry(baza.to_owned()).or_insert(0.0) += match miejsce {
                0 => 3.0,
                1 | 2 => 1.5,
                3..=7 => 0.5,
                _ => 0.0,
            };
        }
    }
    let mut najlepszy: Option<(f64, &Temat)> = None;
    for t in &tematy {
        let nazwy = trafione_frazy(t, &slowa).min(3) as f64;
        let p = punkty.get(&t.rel).copied().unwrap_or(0.0) + 3.0 * nazwy;
        if p >= PROG_TEMATU && najlepszy.is_none_or(|(n, _)| p > n) {
            najlepszy = Some((p, t));
        }
    }
    Ok(najlepszy.map(|(_, t)| t.clone()))
}

/// Blok przypomnienia: najpierw „Stan teraz”, potem decyzje, na końcu linie z innych sekcji najbliższe pytaniu.
pub(crate) fn blok_przypomnienia(t: &Temat, q: &str) -> String {
    let cz = Czesci::z_tresci(&t.tresc);
    let nazwy: HashSet<String> = t.frazy.iter().flat_map(|f| krotkie(&f.join(" "))).collect();
    let pytanie: HashSet<String> = krotkie(q).difference(&nazwy).cloned().collect();
    // rzadkie w temacie słowo pytania mówi więcej niż częste
    let wlasne = cz
        .sekcje
        .iter()
        .filter(|(t, _)| t != "Powiązane" && sekcja_naglowka(t).is_none())
        .flat_map(|(_, tekst)| tekst.lines())
        .map(|l| l.trim_start_matches(['-', ' ']))
        .filter(|l| l.len() > 40 && !l.starts_with(['|', '#', '`']))
        .map(|l| (SEKCJE.len(), format!("- {l}")));
    let wszystkie: Vec<(usize, String, HashSet<String>)> = SEKCJE
        .iter()
        .enumerate()
        .flat_map(|(i, s)| cz.linie(s).into_iter().map(move |l| (i, l.to_owned())))
        .chain(wlasne)
        .map(|(i, l)| {
            let r = krotkie(&bez_zrodel(&l));
            (i, l, r)
        })
        .collect();
    let ile = |w: &str| wszystkie.iter().filter(|(_, _, r)| r.contains(w)).count() as f64;
    let wagi: HashMap<&String, f64> = pytanie
        .iter()
        .map(|w| (w, (1.0 + wszystkie.len() as f64 / (1.0 + ile(w))).ln()))
        .collect();
    let slowa: Vec<String> = slowa_lista(q);
    let pytane: Vec<usize> = O_CO_PYTA
        .iter()
        .filter(|(_, p)| slowa.iter().any(|w| p.iter().any(|x| w.starts_with(x))))
        .map(|(i, _)| *i)
        .collect();
    let ocena = |i: usize, r: &HashSet<String>| -> f64 {
        r.iter().filter_map(|w| wagi.get(w)).sum::<f64>() + if pytane.contains(&i) { 1.5 } else { 0.0 }
    };
    let wybierz = |sekcje: &[usize], n: usize, tylko_trafione: bool| -> Vec<String> {
        let mut l: Vec<(i64, usize, usize, &String)> = wszystkie
            .iter()
            .enumerate()
            .filter(|(_, (i, _, _))| sekcje.contains(i))
            .map(|(k, (i, l, r))| ((ocena(*i, r) * 1000.0) as i64, k, *i, l))
            .filter(|(o, ..)| !tylko_trafione || *o > 0)
            .collect();
        l.sort_by_key(|(o, k, ..)| (Reverse(*o), *k));
        if sekcje.len() > 1 {
            let mut z_sekcji = [0usize; 8];
            l.retain(|(_, _, i, _)| {
                z_sekcji[*i] += 1;
                z_sekcji[*i] <= Z_JEDNEJ_SEKCJI
            });
        }
        l.truncate(n);
        l.into_iter()
            .map(|(.., l)| {
                let (d, tresc) = data_i_tresc(l);
                let tresc = przytnij(&bez_zrodel(tresc), ZNAKOW_LINII);
                if d.is_empty() {
                    format!("- {tresc}")
                } else {
                    format!("- {d}: {tresc}")
                }
            })
            .collect()
    };
    let stan = wybierz(&[0], STANU_W_PRZYPOMNIENIU, false);
    let decyzje = wybierz(&[1], DECYZJI_W_PRZYPOMNIENIU, false);
    let inne = wybierz(&[2, 3, 4, 5, 6, 7], INNYCH_W_PRZYPOMNIENIU, true);
    if stan.is_empty() && decyzje.is_empty() && inne.is_empty() {
        return String::new();
    }
    let (wstep, calosc, do_pytania) = if t.en {
        ("Main topic", "full note", "For this question")
    } else {
        ("Główny temat", "całość", "Do tego pytania")
    };
    let mut out = vec![
        format!("## {wstep}: {} ({calosc}: wiedza_czytaj `{}`)", t.tytul, t.rel),
        t.streszczenie.clone(),
    ];
    for (tytul, linie) in [
        (SEKCJE[0].naglowek(t.en), stan),
        (SEKCJE[1].naglowek(t.en), decyzje),
        (do_pytania, inne),
    ] {
        if !linie.is_empty() {
            out.push(format!("{tytul}:"));
            out.extend(linie);
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn dziennik_ze_zmienionym_naglowkiem_nie_gubi_wpisow() {
        let kat = Katalog::nowy();
        let (root, stan) = (kat.sciezka().join("knowledge"), kat.sciezka().join("state"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&stan).unwrap();
        let sk = Skarbiec::nowy(&root, &stan).unwrap();
        let temat = "tematy/pamięć i mózg";
        let pierwsza = vec!["- 2026-11-03 · Pomiar 1 dał 1001 trafień.".to_owned()];
        let cel = odloz_do_dziennika(&sk, temat, "Pamięć i mózg", &pierwsza)
            .unwrap()
            .remove(0);
        // właściciel przemianował sekcję w notatce miesiąca
        let n = sk.wczytaj(&cel).unwrap();
        sk.zapisz_plik(&cel, &sklej(&n.fm, &n.tresc.replace("## Wpisy\n", "## Starsze\n")))
            .unwrap();
        let druga = vec!["- 2026-11-20 · Pomiar 2 dał 1002 trafienia.".to_owned()];
        assert_eq!(
            odloz_do_dziennika(&sk, temat, "Pamięć i mózg", &druga).unwrap(),
            vec![cel.clone()]
        );
        let tresc = sk.wczytaj(&cel).unwrap().tresc;
        for linia in pierwsza.iter().chain(&druga) {
            assert!(tresc.contains(linia.as_str()), "{linia}\n{tresc}");
        }
    }
}
