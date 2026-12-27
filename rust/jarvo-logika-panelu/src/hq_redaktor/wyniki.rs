//! Co wyszło z pytania, które agent dostał do rozstrzygnięcia sam. Skończona tura agenta to jeszcze nie załatwiona sprawa:
//! formularz mógł nie przejść, a krok właściciela dalej czekać. Pierwsze jest to, co agent sam zadeklarował w linii
//! „WYNIK n: …” albo „RESULT n: …” (prosi o nią polecenie). Dopiero bez niej mówi treść odpowiedzi, tylko ta jej część, która jest o tym pytaniu.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use regex::Regex;
use serde::Serialize;

use super::pytania::{nazwy_i_agenci, termin_pytania};
use super::{
    Karta, Pytanie, Tekst, Wpis, Zdanie, chwila_lokalna, daty, lokalnie, rdzenie, skroc, ta_sama_nazwa, termin_wiersza,
};

const ZDANIE_MAKS: usize = 220;
/// Pytanie o krok właściciela po polsku i po angielsku; sam krok stoi w zdaniu nad nim.
const ZROBISZ: (&str, &str) = ("zrobisz ten jeden krok sam?", "will you do this one step yourself?");
const SAM: (&str, &str) = ("Zrobisz to sam?", "Will you do it yourself?");

impl Pytanie {
    /// Starsze karty mogły zawierać też pytania redaktora, bez oznaczenia źródła.
    pub fn krok_z_polecenia(&self) -> bool {
        self.powod == "reka"
            && [ZROBISZ, SAM]
                .iter()
                .any(|(pl, en)| self.t.pl.ends_with(pl) && self.t.en.ends_with(en))
    }
}

static LINIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^[ \t>*_`-]*(?:WYNIK|RESULT)(?:[ \t]+(\d+))?[ \t*_]*:[ \t*_]*(.+?)[ \t*_`]*$")
        .expect("stały wzorzec")
});
/// Całe pole stanu w linii wyniku. Inne słowa („zrobione, ale nie wysłane”) to zwykła treść, a nie deklaracja.
static STANY: LazyLock<[(LosZlecenia, Regex); 4]> = LazyLock::new(|| {
    let caly = |w: &str| Regex::new(&format!(r"(?i)^(?:{w})[.!]?$")).expect("stały wzorzec");
    [
        (LosZlecenia::Zamkniete, caly("zrobione|odpuszczone|done|dropped")),
        (
            LosZlecenia::Wlasciciel,
            caly(r"czeka na w[łl]a[śs]ciciela|(?:waiting|waits) (?:for|on) (?:the )?owner"),
        ),
        (
            LosZlecenia::NieWyszlo,
            caly(
                r"nie ?(?:uda[łl]o si[ęe]|zrobione|wysz[łl]o|wys[łl]ane|przesz[łl]o)|not (?:done|sent|submitted|finished)|undone|failed",
            ),
        ),
        (
            LosZlecenia::RobiDalej,
            caly(
                r"w toku|jeszcze nie(?: zrobione)?|(?:zrobione )?cz[ęe][śs]ciowo(?: zrobione)?|in progress|not (?:done )?yet|(?:partly|partially)(?: done)?",
            ),
        ),
    ]
});
static WLASCICIEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)wymaga\w* (?:od Ciebie|Twoj)|Twoj\w+ (?:klikni|ręk|krok)|(?:ręcznie|kliknięcie) z innej przeglądarki|(?:zostaje|został\w*) (?:Ci|dla Ciebie)\b|musisz (?:sam|klikn|wejść|podać|zalogować)|czeka na w[łl]a[śs]ciciela|(?:needs?|requires?) (?:you\b|your (?:click|hand|step))|only you can|waiting (?:for|on) (?:the )?owner")
        .expect("stały wzorzec")
});
static NIE_WYSZLO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bnie (?:zosta[łl]\w* |jest )?(?:jeszcze )?(?:wysłan|przechodzi|przesz[łe]|dało się|dał się|udał[oa]? się|reagują|zadziała|renderuje)|niewysłan|captch|turnstile|odrzucon\w* przez|zablokował|zatrzymał|(?:n['’]t|\bnot) (?:yet )?(?:been |be )?(?:submit|sen[dt]\b|finish|complete|go through|went through)|\b(?:blocked|rejected|stopped) (?:it|by|the)\b|\bfailed\b")
        .expect("stały wzorzec")
});
static ROBI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)jeszcze nie (?:zrobi|wysła|skończy)|w (?:kolejnym|następnym|najbliższym) (?:kroku|przebiegu|ruchu)|próbuję dalej|spróbuję|ponowi[ćę]|dokończę|zostało (?:zrobić|wysłać|oddać)|\bkrok: |\bw toku\b|\bin progress\b|\bin the next (?:step|run)|\bI(?:['’]| wi)ll (?:retry|try|finish|continue)|still (?:need|have) to")
        .expect("stały wzorzec")
});
static ZROBIONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)wysłan|wysłał|zrobi(?:łe|ła|one)|zdecydował|wybrał|zatwierdz|zamkni|zamkną|odpuszcz|oddał|oddan|nie oddajemy|zostawiam|uzupełni|załatwi|zapisał|gotow|\b(?:done|sent|submitted|decided|closed|approved|dropped|finished|completed|registered)\b")
        .expect("stały wzorzec")
});
/// „Nie wysłałem”, „not done”: to nie dowód, że sprawa jest zamknięta.
static ZAPRZECZONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bnie (?:zrobi|wysł|zapisa|uzupełni|załatwi|gotow|zatwierdz|zamkn|odpuszcz)\w*|\bnie(?:zrobi|gotow|zamkni)\w*|(?:n['’]t|\bnot) (?:yet |been |be )*(?:done|sent|submitted|decided|closed|approved|dropped|finished|completed|registered)\b")
        .expect("stały wzorzec")
});
/// „27.12 23:59 SGT = 17:59 CET”, „28.12 23:59 PST = 29.12 07:59 czasu PL”: agent przeliczył już termin na czas właściciela.
static PO_POLSKU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:=|\bczyli|\bi\.e\.,?|\bthat is)\s*([^=\n]{0,24}?\d{1,2}(?::\d{2})?(?: ?[ap]m)?)\s*(?:CET|CEST|czasu P|PL\b)")
        .expect("stały wzorzec")
});
/// Godzina ze strefą zaraz za nią: „23:59 EST”, „11:59 PM (PST)”, „20:00 UTC+2”.
static STREFA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:\d|[APap][Mm]) ?(\(?)(CEST|CET|UTC|GMT|EST|EDT|CST|CDT|PST|PDT|AoE|AOE|SGT)\b(?:([+-])(\d{1,2})\b)?",
    )
    .expect("stały wzorzec")
});
const STREFY: [(&str, i64); 9] = [
    ("EST", -5),
    ("EDT", -4),
    ("CST", -6),
    ("CDT", -5),
    ("PST", -8),
    ("PDT", -7),
    ("AoE", -12),
    ("AOE", -12),
    ("SGT", 8),
];
/// Uwaga o czymś innym, dopisana do odpowiedzi.
static PRZY_OKAZJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\W*(?:przy okazji|poza tym|by the way|also,|unrelated)").expect("stały wzorzec")
});
static ADRES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://[^\s)>\]„”,]+").expect("stały wzorzec"));
static DATA_ISO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{1,2}):(\d{2}))?").expect("stały wzorzec"));
/// Numer z bazy agenta („oferta f6f396aecf”): właścicielowi nic nie mówi.
static NUMER_Z_BAZY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r" \b(?:[0-9a-f]*\d[a-f][0-9a-f]*|[0-9a-f]*[a-f]\d[0-9a-f]*)\b").expect("stały wzorzec")
});
static KONIEC_ZDANIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?](?:\s+|$)|\n").expect("stały wzorzec"));
static NAGLOWEK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-•*\s]*([^:(\n]{2,60}?)\s*(?:\([^)\n]*\))?:(?:\s|$)").expect("stały wzorzec"));
static NIC_NIE_CZEKA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)nic nie (?:stoi|czeka|wymaga)|żadn\w+ (?:\w+ )?(?:nie (?:stoi|czeka|wymaga))|nothing (?:is |else is )?(?:blocked|waiting|stuck)|nothing (?:needs|waits)")
        .expect("stały wzorzec")
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LosZlecenia {
    /// Agent odpisał, ale z odpowiedzi nie wynika, co się stało.
    #[default]
    BezWyniku,
    Zamkniete,
    RobiDalej,
    NieWyszlo,
    /// Został krok, który może zrobić tylko właściciel.
    Wlasciciel,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Los {
    pub stan: LosZlecenia,
    /// Co zostało, słowami agenta; puste przy sprawie zamkniętej.
    pub co: Vec<String>,
    pub termin: Option<f64>,
}

impl Los {
    /// Sprawa nie jest skończona.
    pub fn otwarty(&self) -> bool {
        matches!(
            self.stan,
            LosZlecenia::RobiDalej | LosZlecenia::NieWyszlo | LosZlecenia::Wlasciciel
        )
    }
}

/// Stan z pola linii wyniku; `None`, gdy to nie jest żaden z kształtów, o które prosi polecenie.
fn stan_z_linii(pole: &str) -> Option<LosZlecenia> {
    let slowo = pole.split('|').next()?.trim();
    STANY.iter().find(|(_, r)| r.is_match(slowo)).map(|(s, _)| *s)
}

/// Odpowiedź agenta bez linii „WYNIK n: …”, które są dla panelu. „Wynik: formularz nie przeszedł” to treść i zostaje.
pub fn bez_linii_wyniku(wynik: &str) -> String {
    let linia = |c: &regex::Captures| if stan_z_linii(&c[2]).is_some() { "" } else { &c[0] }.to_owned();
    LINIA.replace_all(wynik, linia).trim().to_owned()
}

/// Zdanie, że nic nie stoi i nie czeka: nieprawda, gdy obok stoi sprawa, która czeka.
pub fn nic_nie_czeka(zdanie: &str) -> bool {
    NIC_NIE_CZEKA.is_match(zdanie)
}

fn data_iso(t: &str) -> Option<f64> {
    let c = DATA_ISO.captures(t)?;
    let liczba = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let dzien = NaiveDate::from_ymd_opt(c[1].parse().ok()?, liczba(2)?, liczba(3)?)?;
    let godzina = match (liczba(4), liczba(5)) {
        (Some(g), Some(m)) => NaiveTime::from_hms_opt(g, m, 0)?,
        _ => NaiveTime::from_hms_opt(23, 59, 0)?,
    };
    chwila_lokalna(dzien.and_time(godzina))
}

/// Chwila z zegara w Polsce: „CET” i „czasu PL” znaczą to samo także na komputerze w innej strefie. Lato trwa od ostatniej
/// niedzieli marca do ostatniej niedzieli października, a „CET” pisane latem to czas letni.
fn czas_polski(t: NaiveDateTime) -> f64 {
    let ostatnia_niedziela = |miesiac| {
        let koniec = NaiveDate::from_ymd_opt(t.year(), miesiac, 31).unwrap_or_default();
        koniec - TimeDelta::days(i64::from(koniec.weekday().num_days_from_sunday()))
    };
    let lato = t.date() >= ostatnia_niedziela(3) && t.date() < ostatnia_niedziela(10);
    (t.and_utc().timestamp() - if lato { 7200 } else { 3600 }) as f64
}

/// Termin z datą i godziną, przy którym stoi strefa albo czas już przeliczony na czas właściciela. Agent myli się przy
/// przeliczaniu o godzinę (27.12 23:59 SGT to 16:59 CET, a nie 17:59), więc z dwóch różnych zostaje wcześniejszy.
fn dokladny(linia: &str, ts: f64) -> Option<f64> {
    // „Sprawdziłem 26.12 08:15 UTC = 09:15 CET; rejestracja do 29.12 23:59 EST”: każda część zdania ma swój czas
    let czesci = linia.split(';').filter_map(|c| dokladny_w_czesci(c, ts));
    czesci.min_by(|a, b| blizsza_przyszla(*a, *b, ts))
}

/// Najbliższa przyszła chwila, a gdy obie minęły, późniejsza z nich.
fn blizsza_przyszla(a: f64, b: f64, ts: f64) -> std::cmp::Ordering {
    match (a > ts, b > ts) {
        (true, true) => a.total_cmp(&b),
        _ => b.total_cmp(&a),
    }
}

fn dokladny_w_czesci(linia: &str, ts: f64) -> Option<f64> {
    let dzis = lokalnie(ts).date_naive();
    let z_godzina = |t: &str| {
        daty(t, dzis)
            .into_iter()
            .rev()
            .find_map(|(_, d, g)| Some(d.and_time(g?)))
    };
    let po_polsku = PO_POLSKU.captures(linia);
    let tam = &linia[..po_polsku
        .as_ref()
        .map_or(linia.len(), |c| c.get(0).map_or(0, |m| m.start()))];
    let mut od = 0;
    let strefy = STREFA.captures_iter(tam).filter_map(|c| {
        let tekst = &tam[od..c.get(1)?.start()];
        od = c.get(0)?.end();
        let chwila = z_godzina(tekst)?;
        if c[2].starts_with("CE") {
            return Some(czas_polski(chwila));
        }
        let godzin = STREFY.iter().find(|(n, _)| *n == &c[2]).map_or(0, |(_, h)| *h);
        let obok = c.get(4).map_or(0, |h| h.as_str().parse::<i64>().unwrap_or(0));
        let godzin = godzin
            + if c.get(3).is_some_and(|z| z.as_str() == "-") {
                -obok
            } else {
                obok
            };
        Some((chwila.and_utc().timestamp() - godzin * 3600) as f64)
    });
    let w_strefie = strefy.min_by(|a, b| blizsza_przyszla(*a, *b, ts));
    let przeliczony = po_polsku.and_then(|c| {
        if let Some(chwila) = z_godzina(&c[1]) {
            return Some(czas_polski(chwila));
        }
        // „28.12 23:59 PST = 07:59 CET”: po prawej nie ma dnia, więc jest ten, przy którym obie chwile są najbliżej
        let tam = z_godzina(tam)?;
        let godzina = z_godzina(&format!("2000-01-01 {}", c[1].trim()))?.time();
        let cel = w_strefie.unwrap_or_else(|| czas_polski(tam));
        (-1..=1)
            .map(|k| czas_polski((tam.date() + TimeDelta::days(k)).and_time(godzina)))
            .min_by(|a, b| (a - cel).abs().total_cmp(&(b - cel).abs()))
    });
    let obie = w_strefie.into_iter().chain(przeliczony);
    obie.min_by(|a, b| blizsza_przyszla(*a, *b, ts))
}

/// Termin z linii odpowiedzi; ze strefą albo przeliczony przez agenta jest pewniejszy niż sama data.
fn termin(linia: &str, ts: f64) -> Option<f64> {
    dokladny(linia, ts)
        .or_else(|| data_iso(linia))
        .or_else(|| termin_wiersza(linia, ts))
}

/// Najpóźniejsza data z linii, bez słowa „termin” przy niej: „krok na 4 stycznia 2027”.
fn sama_data(linia: &str, ts: f64) -> Option<f64> {
    let koniec = NaiveTime::from_hms_opt(23, 59, 0)?;
    let dzien = daty(linia, lokalnie(ts).date_naive())
        .into_iter()
        .map(|(_, d, _)| d)
        .max()?;
    chwila_lokalna(dzien.and_time(koniec))
}

fn zadeklarowany(wynik: &str, nr: usize, jedyne: bool, ts: f64) -> Option<Los> {
    let c = LINIA
        .captures_iter(wynik)
        .filter(|c| c.get(1).map_or(jedyne, |n| n.as_str().parse() == Ok(nr)))
        .filter(|c| stan_z_linii(&c[2]).is_some())
        .last()?;
    let stan = stan_z_linii(&c[2])?;
    let mut pola = c[2].split('|').skip(1).map(str::trim);
    let co = pola.next().filter(|t| !t.is_empty()).map(|t| skroc(t, ZDANIE_MAKS));
    // w tym polu stoi tylko termin, więc także miniony jest terminem
    let termin = pola
        .next()
        .and_then(|t| termin(&format!("do {t}"), ts).or_else(|| sama_data(t, ts)));
    Some(match stan {
        LosZlecenia::Zamkniete => Los { stan, ..Los::default() },
        _ => Los {
            stan,
            co: co.into_iter().collect(),
            termin,
        },
    })
}

fn nazwy_sprawy(tekst: &str, agent: &str, imiona: &[String]) -> Vec<String> {
    let agent = agent.trim_start_matches("jarvo-");
    let mut nazwy = nazwy_i_agenci(tekst, imiona);
    nazwy.retain(|n| {
        !ta_sama_nazwa(n, agent)
            && !matches!(
                n.as_str(),
                "jarvo"
                    | "challenge"
                    | "hackathon"
                    | "makeathon"
                    | "round"
                    | "winter"
                    | "github"
                    | "google"
                    | "linkedin"
                    | "turnstile"
                    | "january"
                    | "february"
                    | "march"
                    | "april"
                    | "may"
                    | "june"
                    | "july"
                    | "august"
                    | "september"
                    | "october"
                    | "november"
                    | "december"
            )
    });
    // W krótkiej nazwie typu „Zoo Winter” samo pierwsze słowo nie przeszło progu długości.
    static KROTKA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b\p{Lu}[\p{L}\d]{1,3} (?:Winter|Challenge|Hackathon|Makeathon)\b").expect("stały wzorzec")
    });
    nazwy.extend(KROTKA.find_iter(tekst).map(|m| m.as_str().to_lowercase()));
    nazwy.sort_unstable();
    nazwy.dedup();
    nazwy
}

fn zgodne_nazwy(a: &[String], b: &[String]) -> bool {
    let (mniej, wiecej) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    !mniej.is_empty() && mniej.iter().all(|n| wiecej.iter().any(|x| ta_sama_nazwa(n, x)))
}

/// Akapity odpowiedzi o tym pytaniu. Jedno polecenie niesie kilka pytań, a odpowiedź ma na każde swój akapit; `None`, gdy
/// żaden nie jest o nim.
fn o_pytaniu(wynik: &str, pytanie: &str, agent: &str, imiona: &[String]) -> Option<String> {
    let nazwy = nazwy_sprawy(pytanie, agent, imiona);
    let mut z_nazwa = Vec::new();
    let mut bez_nazwy = Vec::new();
    for a in wynik.split("\n\n").filter(|a| !a.trim().is_empty()) {
        let w = nazwy_sprawy(&format!("Sprawa {a}"), agent, imiona);
        if zgodne_nazwy(&nazwy, &w) {
            z_nazwa.push(a);
        } else if nazwy.is_empty() || w.is_empty() {
            bez_nazwy.push(a);
        }
    }
    if !z_nazwa.is_empty() {
        return Some(z_nazwa.join("\n\n"));
    }
    let slowa = rdzenie(pytanie);
    let bliski = |a: &&str| rdzenie(a).intersection(&slowa).count();
    let najblizszy = bez_nazwy.into_iter().max_by_key(bliski)?;
    (bliski(&najblizszy) >= 3).then(|| najblizszy.to_owned())
}

fn zdania(tekst: &str) -> Vec<&str> {
    let mut od = 0;
    let mut wynik = Vec::new();
    for k in KONIEC_ZDANIA.find_iter(tekst).map(|m| m.end()).chain([tekst.len()]) {
        let z = tekst[od..k].trim_matches(|c: char| c.is_whitespace() || "-•*".contains(c));
        od = k;
        if !z.is_empty() {
            wynik.push(z);
        }
    }
    wynik
}

/// Los pytania numer `nr` z polecenia, na które agent odpisał `wynik` o `ts`; `jedyne`: polecenie miało jedno pytanie.
pub fn los_zlecenia(
    wynik: &str,
    (nr, jedyne): (usize, bool),
    pytanie: &str,
    agent: &str,
    imiona: &[String],
    ts: f64,
) -> Los {
    let z_pytania = || termin_pytania(pytanie, ts).filter(|t| *t > ts);
    if let Some(mut los) = zadeklarowany(wynik, nr, jedyne, ts) {
        if los.otwarty() {
            los.termin = los.termin.or_else(z_pytania);
        }
        return los;
    }
    let tresc = bez_linii_wyniku(wynik);
    let akapity: Vec<&str> = tresc.split("\n\n").filter(|a| !PRZY_OKAZJI.is_match(a)).collect();
    let tresc = akapity.join("\n\n");
    let tresc = match jedyne {
        true => tresc,
        false => {
            // linia z numerem pytania i własnymi słowami agenta mówi tylko o tym pytaniu
            let (mut swoje, mut reszta) = (String::new(), tresc.clone());
            for c in LINIA.captures_iter(&tresc).filter(|c| c.get(1).is_some()) {
                if c[1].parse() == Ok(nr) {
                    swoje = format!("\n\n{}", &c[2]);
                }
                reszta = reszta.replacen(&c[0], "", 1);
            }
            o_pytaniu(&reszta, pytanie, agent, imiona).unwrap_or_default() + &swoje
        }
    };
    let zdania = zdania(&tresc);
    let pierwsze = |r: &Regex| zdania.iter().copied().find(|z| r.is_match(z));
    let (wlasciciel, nie_wyszlo, robi) = (pierwsze(&WLASCICIEL), pierwsze(&NIE_WYSZLO), pierwsze(&ROBI));
    let stan = match (wlasciciel, nie_wyszlo, robi) {
        (Some(_), ..) => LosZlecenia::Wlasciciel,
        (_, Some(_), _) => LosZlecenia::NieWyszlo,
        (_, _, Some(_)) => LosZlecenia::RobiDalej,
        _ if zdania
            .iter()
            .any(|z| ZROBIONE.is_match(&ZAPRZECZONE.replace_all(z, ""))) =>
        {
            LosZlecenia::Zamkniete
        }
        _ => LosZlecenia::BezWyniku,
    };
    if matches!(stan, LosZlecenia::Zamkniete | LosZlecenia::BezWyniku) {
        return Los { stan, ..Los::default() };
    }
    let mut widziane = HashSet::new();
    let co = [nie_wyszlo, wlasciciel, robi]
        .into_iter()
        .flatten()
        .filter(|z| widziane.insert(*z))
        .take(2)
        .map(|z| {
            let bez_numeru = NUMER_Z_BAZY.replace_all(z, |c: &regex::Captures| {
                if c[0].len() > 8 { "" } else { &c[0] }.to_owned()
            });
            skroc(&bez_numeru, ZDANIE_MAKS)
        })
        .collect();
    let chwile = |czytaj: fn(&str, f64) -> Option<f64>| tresc.lines().filter_map(move |l| czytaj(l, ts));
    let najblizszy = |czytaj| chwile(czytaj).filter(|t| *t > ts).min_by(f64::total_cmp);
    // pytanie powtarza godzinę, którą policzył agent; ta sama chwila podana ze strefą jest dokładna
    let ze_strefa = najblizszy(dokladny);
    let termin = z_pytania()
        .map(|t| ze_strefa.filter(|s| t - 86_400.0 < *s && *s < t).unwrap_or(t))
        .or_else(|| najblizszy(termin))
        .or_else(|| najblizszy(sama_data))
        // termin, który minął, gdy agent odpisał: karty już nie będzie, a brief powie, kiedy minął
        .or_else(|| chwile(dokladny).max_by(f64::total_cmp));
    Los { stan, co, termin }
}

/// Dwa polecenia dla tego samego agenta o tej samej rzeczy z nazwy („AI4Life”): nowsza odpowiedź mówi, jak jest teraz.
pub fn ta_sama_sprawa(a: &str, b: &str, agent: &str, imiona: &[String]) -> bool {
    zgodne_nazwy(&nazwy_sprawy(a, agent, imiona), &nazwy_sprawy(b, agent, imiona))
}

/// Nazwa sprawy na karcie: nagłówek akapitu agenta („Hugging Face Wild Card: …”), gdy ma nazwę z pytania, a inaczej samo
/// pytanie. „Termin 27.12: …” i „Decyzja: …” nie mówią, o co chodzi.
fn nazwa_sprawy(wynik: &str, pytanie: &str, agent: &str, imiona: &[String]) -> String {
    let akapit = o_pytaniu(&bez_linii_wyniku(wynik), pytanie, agent, imiona).unwrap_or_else(|| bez_linii_wyniku(wynik));
    NAGLOWEK
        .captures(akapit.trim())
        .map(|c| c[1].trim().to_owned())
        .filter(|n| n.split_whitespace().count() <= 6 && ta_sama_sprawa(&format!("Sprawa {n}"), pytanie, agent, imiona))
        .unwrap_or_else(|| skroc(pytanie.trim_end_matches('?'), 60))
}

/// Karta ze sprawy, której agent nie skończył: krok właściciela to pytanie z przyciskami, a reszta stoi jako „nie działa”.
/// `w`: raport, z którego pochodzi pytanie; bez niego karta nie ma źródła ani adresu.
pub fn karta_z_wyniku(
    w: Option<&Wpis>,
    wynik: &str,
    los: &Los,
    pytanie: &str,
    agent: &str,
    imiona: &[String],
    teraz: f64,
) -> Karta {
    let nazwa = nazwa_sprawy(wynik, pytanie, agent, imiona);
    let (zrodla, para) = (
        w.iter().map(|w| w.id.clone()).collect::<Vec<_>>(),
        |pl: String, en: String| Tekst { pl, en },
    );
    let wlasciciel = los.stan == LosZlecenia::Wlasciciel;
    let zdanie = |pl: String, en: String| Zdanie {
        t: para(pl, en),
        z: zrodla.clone(),
    };
    let mut zdania: Vec<Zdanie> = los.co.iter().map(|z| zdanie(z.clone(), z.clone())).collect();
    // lista pokazuje dwa zdania, więc termin stoi zaraz po tym, co się stało
    if let Some(t) = los.termin.filter(|_| !wlasciciel) {
        let d = lokalnie(t).format("%d.%m %H:%M");
        zdania.insert(
            zdania.len().min(1),
            zdanie(format!("Termin: do {d}."), format!("Deadline: by {d}.")),
        );
    }
    Karta {
        rodzaj: if wlasciciel { "decyzja" } else { "zepsute" }.to_owned(),
        tytul: para(
            format!("{nazwa}: jeszcze nieskończone"),
            format!("{nazwa}: not finished yet"),
        ),
        zdania,
        pytania: if wlasciciel {
            vec![Pytanie {
                t: para(format!("{nazwa}: {}", ZROBISZ.0), format!("{nazwa}: {}", ZROBISZ.1)),
                z: zrodla.clone(),
                termin: los.termin,
                powod: "reka".to_owned(),
                od: teraz,
                ..Pytanie::default()
            }]
        } else {
            Vec::new()
        },
        // adres z pytania agenta: tam właściciel zrobi ten krok
        link: w
            .into_iter()
            .flat_map(|w| w.tekst.lines())
            .filter(|l| l.contains(&nazwa))
            .find_map(|l| ADRES.find(l))
            .map(|m| m.as_str().trim_end_matches(['.', ';', ':']).to_owned()),
        profil: agent.to_owned(),
        zrodla,
        ..Karta::default()
    }
}

/// Karty z odpowiedzi na jedno polecenie o tej samej sprawie w jednej. Różne kroki właściciela to osobne pytania z własnymi
/// przyciskami, każde ze swoim krokiem w treści; ten sam krok jest jednym pytaniem.
pub fn jedna_karta(mut karty: Vec<Karta>) -> Karta {
    let krok = |k: &Karta| k.zdania.last().filter(|_| !k.pytania.is_empty()).map(|z| z.t.clone());
    let kroki: HashSet<String> = karty.iter().filter_map(krok).map(|t| t.pl).collect();
    if kroki.len() > 1 {
        for k in &mut karty {
            let Some(krok) = krok(k) else { continue };
            k.zdania.pop();
            for p in &mut k.pytania {
                let z_krokiem = |t: &str, ogolne: &str, krok: &str, sam: &str| {
                    format!(
                        "{}{}. {sam}",
                        t.trim_end_matches(ogolne),
                        krok.trim_end_matches(['.', ';', ' '])
                    )
                };
                p.t.pl = z_krokiem(&p.t.pl, ZROBISZ.0, &krok.pl, SAM.0);
                p.t.en = z_krokiem(&p.t.en, ZROBISZ.1, &krok.en, SAM.1);
            }
        }
    }
    // karta z krokiem właściciela ma przyciski, więc to jej rodzaj i tytuł zostają
    let glowna = karty.iter().position(|k| !k.pytania.is_empty()).unwrap_or(0);
    let mut karta = karty.remove(glowna);
    for k in karty {
        for z in k.zdania {
            if !karta.zdania.contains(&z) {
                karta.zdania.push(z);
            }
        }
        for p in k.pytania {
            if karta.pytania.iter().all(|x| x.t != p.t) {
                karta.pytania.push(p);
            }
        }
        for z in k.zrodla {
            if !karta.zrodla.contains(&z) {
                karta.zrodla.push(z);
            }
        }
        karta.link = karta.link.or(k.link);
    }
    karta
}

#[cfg(test)]
mod testy {
    use super::super::{imiona_agentow, lokalnie};
    use super::*;

    /// 26.12.2026 06:44 w Warszawie.
    const TS: f64 = 1_798_263_860.0;

    fn los(wynik: &str, nr: (usize, bool), pytanie: &str, agent: &str) -> Los {
        los_zlecenia(
            wynik,
            nr,
            pytanie,
            agent,
            &imiona_agentow(["jarvo-hacker", "steveJOBS"]),
            TS,
        )
    }

    /// 29.12.2026 między 6:59 a 7:59 UTC: 23:59 PST dzień wcześniej, zależnie od tego, jak agent je przeliczył.
    fn rano_29(t: f64) -> bool {
        (1_798_527_540.0..=1_798_531_140.0).contains(&t)
    }

    fn kiedy(t: Option<f64>) -> String {
        t.map_or_else(String::new, |t| lokalnie(t).format("%d.%m.%Y %H:%M").to_string())
    }

    #[test]
    fn linia_wyniku_jest_wazniejsza_od_slow() {
        let w = "Formularz wypełniłem, ale reCAPTCHA go zatrzymała, więc wysłałem mailem.\n\nWYNIK 1: zrobione\n\
            **WYNIK 2: nie udało się | logowanie odrzuca hasło | 2027-01-04 18:00**\nWYNIK 3: czeka na właściciela | kliknij obrazki\n\
            WYNIK 4: w toku | projekt w budowie | 30.12";
        let l = |nr| los(w, (nr, false), "Czy zrobić to zgłoszenie?", "jarvo-hacker");
        assert_eq!(
            l(1),
            Los {
                stan: LosZlecenia::Zamkniete,
                ..Los::default()
            }
        );
        assert_eq!(
            (l(2).stan, l(2).co, kiedy(l(2).termin)),
            (
                LosZlecenia::NieWyszlo,
                vec!["logowanie odrzuca hasło".to_owned()],
                "04.01.2027 18:00".to_owned()
            )
        );
        assert_eq!((l(3).stan, l(3).termin), (LosZlecenia::Wlasciciel, None));
        assert_eq!(
            (l(4).stan, kiedy(l(4).termin)),
            (LosZlecenia::RobiDalej, "30.12.2026 23:59".to_owned())
        );
        assert!(!bez_linii_wyniku(w).contains("WYNIK"));
        // jedyne pytanie nie potrzebuje numeru
        assert_eq!(
            los("Gotowe.\nWYNIK: odpuszczone", (1, true), "Czy iść?", "jarvo-hacker").stan,
            LosZlecenia::Zamkniete
        );
    }

    /// Na żywo 26.12: niewysłany formularz stał jako „rozstrzygnięte”, bo agent skończył odpowiadać.
    #[test]
    fn skonczona_tura_z_niewyslanym_formularzem_to_nie_zalatwiona_sprawa() {
        let w = "AI4Life: wypełniłem cały formularz Round 1, ale wysłanie zatrzymała obrazkowa reCAPTCHA.\n\n\
            Wpis w bazie ma powód, termin 27.12 23:59 SGT = 17:59 CET, zostało ~40 h.\n\n\
            Jutro mogę ponowić „Prześlij”, a jeśli dalej będzie obrazkowa: to jedyny krok, który wymaga Twojego kliknięcia.";
        let l = los(
            w,
            (1, true),
            "Czy Hacker ma wypełnić ręcznie 7 pytań planu AI4Life do 27 grudnia 17:59?",
            "jarvo-hacker",
        );
        assert_eq!(
            (l.stan, l.termin),
            (LosZlecenia::Wlasciciel, Some(1_798_387_140.0)),
            "23:59 w Singapurze to 15:59 UTC, godzinę wcześniej, niż policzył agent"
        );
        assert!(ta_sama_sprawa(
            "Czy zrobić plan i konto Vecura do AI4Life?",
            "Czy wypełnić 7 pytań planu AI4Life?",
            "jarvo-hacker",
            &[]
        ));
        assert!(!ta_sama_sprawa(
            "Czy budować Zoo Winter?",
            "Czy wypełnić 7 pytań planu AI4Life?",
            "jarvo-hacker",
            &[]
        ));
        assert!(
            l.co[0].contains("reCAPTCHA") && l.co[1].contains("Twojego kliknięcia"),
            "{:?}",
            l.co
        );
        let k = karta_z_wyniku(
            Some(&Wpis {
                id: "w".to_owned(),
                tekst: "1. AI4Life: wypełnisz (https://forms.gle/abc)?".to_owned(),
                ..Wpis::default()
            }),
            w,
            &l,
            "Czy zrobić AI4Life?",
            "jarvo-hacker",
            &[],
            TS,
        );
        assert_eq!(
            (k.rodzaj.as_str(), k.tytul.pl.as_str(), k.pytania[0].powod.as_str()),
            ("decyzja", "AI4Life: jeszcze nieskończone", "reka")
        );
        assert_eq!(
            (k.pytania[0].termin, k.link.as_deref()),
            (l.termin, Some("https://forms.gle/abc"))
        );
    }

    #[test]
    fn wspolny_miesiac_lub_rodzaj_konkursu_nie_laczy_spraw() {
        let imiona = imiona_agentow(["jarvo-hacker"]);
        let ta_sama = |a, b| ta_sama_sprawa(a, b, "jarvo-hacker", &imiona);
        for (a, b) in [
            (
                "Czy Hacker ma zarejestrować się w FrontierOR Challenge?",
                "Czy Hacker ma odpuścić Sarvam Challenge?",
            ),
            (
                "Should Hacker register for FrontierOR by December 29?",
                "Should Hacker drop Terminal 3 by December 27?",
            ),
            (
                "Czy zgłosić FrontierOR przez GitHub?",
                "Czy wysłać Sarvam przez GitHub?",
            ),
            ("Should we enter AlphaTeam Berlin?", "Should we enter BetaTeam Berlin?"),
            ("Czy wejść w AlphaTeam Winter?", "Czy wejść w Zoo Winter?"),
            (
                "Should we register by December 29?",
                "Should we register by December 27?",
            ),
        ] {
            assert!(!ta_sama(a, b) && !ta_sama(b, a), "{a} / {b}");
        }
        assert!(ta_sama(
            "Should we enter FrontierOR Challenge?",
            "Should we submit FrontierOR by January 2?"
        ));
    }

    #[test]
    fn akapity_o_roznych_konkursach_maja_osobne_wyniki() {
        for (p, w) in [
            (
                "Czy Hacker ma wysłać Sarvam Challenge?",
                "FrontierOR Challenge: Turnstile blokuje formularz.\n\nSarvam Challenge: wysłane.",
            ),
            (
                "Should Hacker submit Sarvam by December 27?",
                "FrontierOR: Turnstile blocked it on December 27.\n\nSarvam: submitted on December 27.",
            ),
        ] {
            assert_eq!(
                los(w, (2, false), p, "jarvo-hacker").stan,
                LosZlecenia::Zamkniete,
                "{p}"
            );
        }
    }

    #[test]
    fn jedna_odpowiedz_rozlicza_kazde_pytanie_osobno() {
        let w = "Zdecydowałem sam i ruszyłem:\n\nAI4Life (KRAS): konto założone, ale zgłoszenie NIE zostało jeszcze wysłane.\n\n\
            FrontierOR Challenge (pula 21 000 USD, rejestracja przedłużona do 29.12 23:59 EST):\n- Turnstile się nie renderuje, spróbuję z telefonu.\n\n\
            Zoo Winter Makeathon: decyzja, budujemy projekt (oddanie do 28.12 23:59 PST = 29.12 07:59 czasu PL), ruszam z nim w kolejnym kroku.\n\n\
            AgentBus: raport wysłany do Dmitrii, a w wersji 0.7.1 dwa tryby nie startują.\n\n\
            Terminal 3: termin minął, więc nic nie oddajemy.";
        let l = |p: &str| {
            let l = los(w, (1, false), p, "jarvo-hacker");
            (l.stan, kiedy(l.termin))
        };
        assert_eq!(
            l("Czy Hacker ma zrobić plan do AI4Life?"),
            (LosZlecenia::NieWyszlo, String::new())
        );
        // 23:59 EST to 04:59 UTC następnego dnia
        let frontier = los(
            w,
            (1, false),
            "Czy Hacker ma zarejestrować się w FrontierOR?",
            "jarvo-hacker",
        );
        assert_eq!(
            (frontier.stan, frontier.termin),
            (LosZlecenia::NieWyszlo, Some(1_798_606_740.0))
        );
        let zoo = los(
            w,
            (1, false),
            "Czy Hacker ma budować projekt Zoo Winter Makeathon w święta?",
            "jarvo-hacker",
        );
        assert!(
            zoo.stan == LosZlecenia::RobiDalej && zoo.termin.is_some_and(rano_29),
            "{zoo:?}"
        );
        assert_eq!(
            l("Czy mam wysłać raport użycia AgentBus do Dmitrii?"),
            (LosZlecenia::Zamkniete, String::new())
        );
        assert_eq!(
            l("Czy Hacker ma odpuścić Terminal 3?"),
            (LosZlecenia::Zamkniete, String::new())
        );
        assert_eq!(
            los("Dobra.", (1, true), "Czy iść?", "jarvo-hacker").stan,
            LosZlecenia::BezWyniku,
            "nie wiadomo, więc nie „rozstrzygnięte”"
        );
    }

    #[test]
    fn zaprzeczona_linia_wyniku_nie_zamyka_sprawy() {
        for (linia, stan) in [
            ("nie zrobione | brak konta", LosZlecenia::NieWyszlo),
            ("niezrobione", LosZlecenia::NieWyszlo),
            ("not done", LosZlecenia::NieWyszlo),
            ("zrobione częściowo", LosZlecenia::RobiDalej),
            ("partially done", LosZlecenia::RobiDalej),
            ("zrobione, ale formularz nie został wysłany", LosZlecenia::NieWyszlo),
            ("czeka na właściciela: kliknij obrazki", LosZlecenia::Wlasciciel),
            ("Zrobione.", LosZlecenia::Zamkniete),
        ] {
            let w = format!("Tyle na dziś.\n\nWYNIK 1: zrobione\nWYNIK 2: {linia}");
            assert_eq!(los(&w, (2, false), "Czy iść?", "jarvo-hacker").stan, stan, "{linia}");
        }
        for w in ["Nie zrobiłem tego.", "Nie wysłałem listu.", "It is not done."] {
            assert_eq!(
                los(w, (1, true), "Czy iść?", "jarvo-hacker").stan,
                LosZlecenia::BezWyniku,
                "{w}"
            );
        }
    }

    #[test]
    fn zdanie_agenta_od_slowa_wynik_zostaje_w_tresci() {
        let w = "Zrobiłem szkic.\nWynik: formularz nie przeszedł, wymaga Twojego kliknięcia.\nWYNIK 1: w toku";
        assert_eq!(
            bez_linii_wyniku(w),
            "Zrobiłem szkic.\nWynik: formularz nie przeszedł, wymaga Twojego kliknięcia."
        );
        let bez_deklaracji = bez_linii_wyniku(w);
        let l = los(&bez_deklaracji, (1, true), "Czy iść?", "jarvo-hacker");
        assert_eq!(l.stan, LosZlecenia::Wlasciciel);
    }

    #[test]
    fn nazwa_sprawy_nie_konczy_sie_na_godzinie_ani_adresie() {
        let nazwa = |w: &str| nazwa_sprawy(w, "Czy wysłać plan AI4Life?", "jarvo-hacker", &[]);
        for w in [
            "Jutro o 10:30 ponowię wysyłkę AI4Life.",
            "Termin 27.12: AI4Life czeka.",
            "Zobacz https://ai4life.org i AI4Life.",
            "Decyzja: AI4Life robimy.",
        ] {
            assert_eq!(nazwa(w), "Czy wysłać plan AI4Life", "{w}");
        }
        assert_eq!(
            nazwa("AI4Life Hackathon (KRAS): stoi na reCAPTCHA."),
            "AI4Life Hackathon"
        );
    }

    #[test]
    fn godzina_sprawdzenia_nie_zaslania_terminu_w_innej_strefie() {
        for (opis, oczekiwany) in [
            (
                "Sprawdziłem o 08:15 CET; rejestracja do 29.12 23:59 EST.",
                1_798_606_740.0,
            ),
            (
                "Checked at 08:15 CET; registration closes Dec 29, 11:59 PM EST.",
                1_798_606_740.0,
            ),
            ("Stan z 26.12 08:15 CET: oddanie do 27.12 23:59 SGT.", 1_798_387_140.0),
            (
                "As of Dec 26, 08:15 CET: submit by Dec 27, 11:59 PM SGT.",
                1_798_387_140.0,
            ),
            (
                "Do 29.12 23:59 EST lub do 27.12 23:59 SGT = 17:59 CET.",
                1_798_387_140.0,
            ),
            (
                "Submit by Dec 27, 11:59 PM SGT; results Dec 29, 11:59 PM EST.",
                1_798_387_140.0,
            ),
            // Neon 318.8: przeliczona godzina sprawdzenia nie ucina terminu z dalszej części zdania
            (
                "Sprawdziłem 26.12 08:15 UTC = 09:15 CET; rejestracja do 29.12 23:59 EST.",
                1_798_606_740.0,
            ),
        ] {
            let wynik = format!("Turnstile: {opis}");
            let l = los_zlecenia(&wynik, (1, true), "", "jarvo-hacker", &[], TS + 4.0 * 3600.0);
            assert_eq!(l.termin, Some(oczekiwany), "{opis}");
        }
    }

    #[test]
    fn termin_ma_wlasciwy_dzien_i_rok() {
        let utc = |t: Option<f64>| t.map(|t| chrono::DateTime::from_timestamp(t as i64, 0).unwrap().to_rfc3339());
        let tu = |l: &str, ts: f64| kiedy(termin(l, ts));
        // po prawej sama godzina: dzień wynika ze strefy, a bez jej nazwy z najmniejszej różnicy
        assert!(termin("oddanie do 28.12 23:59 PST = 07:59 CET", TS).is_some_and(rano_29));
        assert_eq!(
            termin("do 28.12 23:59 w Kalifornii = 07:59 CET", TS),
            Some(1_798_527_540.0)
        );
        for t in [
            "do 27.12 23:59 w Singapurze, czyli 17:59 CET",
            "do 27.12 17:59 CET",
            "submission closes Dec 27, 5:59 PM CET",
        ] {
            assert_eq!(termin(t, TS), Some(1_798_390_740.0), "{t}");
        }
        // latem Polska ma dwie godziny różnicy
        assert_eq!(
            utc(termin("do 15.07.2027 12:00 CET", TS)).as_deref(),
            Some("2027-07-15T10:00:00+00:00")
        );
        for t in [
            "Dec 29, 11:59 PM EST",
            "29 grudnia 23:59 EST",
            "2026-12-29 23:59 (EST)",
            "30.12 05:59 UTC+1",
        ] {
            assert_eq!(utc(termin(t, TS)).as_deref(), Some("2026-12-30T04:59:00+00:00"), "{t}");
        }
        // 2 stycznia 2027: grudzień był przed chwilą, a nie za jedenaście miesięcy
        let styczen = TS + 7.0 * 86_400.0;
        assert_eq!(
            utc(termin("rejestracja do 29.12 23:59 EST", styczen)).as_deref(),
            Some("2026-12-30T04:59:00+00:00")
        );
        assert!(termin("28.12 23:59 PST = 29.12 07:59 czasu PL", styczen).is_some_and(rano_29));
        assert_eq!(tu("oddanie do 5.01 12:00", TS), "05.01.2027 12:00");
        for w in [
            "Formularz nie przeszedł (rejestracja do 29.12 23:59 EST).",
            "WYNIK 1: nie udało się | hasło | 29.12",
        ] {
            let l = los_zlecenia(w, (1, true), "Czy iść?", "jarvo-hacker", &[], styczen);
            assert_eq!(l.stan, LosZlecenia::NieWyszlo);
            assert!(
                l.termin.is_some_and(|t| t < styczen && t > styczen - 5.0 * 86_400.0),
                "{w}: minął"
            );
        }
    }

    #[test]
    fn odpowiedz_po_angielsku_dziala_tak_samo() {
        let w = "FrontierOR: the form is filled in, but Turnstile blocked it. Registration closes Dec 29, 11:59 PM EST.\n\n\
            AI4Life: submitted, the confirmation is in the mailbox.\n\n\
            Hugging Face Wild Card: everything is ready, it needs your click by Dec 31.\n\n\
            Zoo Winter: we are building it, I'll finish in the next run.\n\n\
            Sarvam: the application has not been sent yet.";
        let l = |p: &str| los(w, (1, false), p, "jarvo-hacker");
        let frontier = l("Should Hacker register for FrontierOR?");
        assert_eq!(
            (frontier.stan, frontier.termin),
            (LosZlecenia::NieWyszlo, Some(1_798_606_740.0))
        );
        assert_eq!(l("Should Hacker submit the AI4Life plan?").stan, LosZlecenia::Zamkniete);
        let karta = l("Should Hacker send the Hugging Face form?");
        assert_eq!(
            (karta.stan, kiedy(karta.termin)),
            (LosZlecenia::Wlasciciel, "31.12.2026 23:59".to_owned())
        );
        assert_eq!(
            l("Should we build Zoo Winter over the holidays?").stan,
            LosZlecenia::RobiDalej
        );
        assert_eq!(l("Should Hacker apply to Sarvam?").stan, LosZlecenia::NieWyszlo);
        let w = "All handled.\n\nRESULT 1: done\n**RESULT 2: failed | the login rejects the password | 2027-01-04 18:00**\n\
            RESULT 3: waiting for owner | click the images\nRESULT 4: in progress | half is built\nRESULT 5: dropped";
        let l = |nr| los(w, (nr, false), "Should we go?", "jarvo-hacker");
        assert_eq!(
            [1, 2, 3, 4, 5].map(|n| l(n).stan),
            [
                LosZlecenia::Zamkniete,
                LosZlecenia::NieWyszlo,
                LosZlecenia::Wlasciciel,
                LosZlecenia::RobiDalej,
                LosZlecenia::Zamkniete
            ]
        );
        assert_eq!(
            (l(2).co, kiedy(l(2).termin)),
            (
                vec!["the login rejects the password".to_owned()],
                "04.01.2027 18:00".to_owned()
            )
        );
        assert_eq!(bez_linii_wyniku(w), "All handled.");
    }

    #[test]
    fn zdanie_nie_ma_numeru_z_bazy_agenta() {
        let w = "Wild Card: oferta f6f396aecf ma krok „ręcznie z innej przeglądarki”, stanowisko a100 zostaje.";
        let l = los(w, (1, true), "Wild Card: wysłać formularz ręcznie?", "steveJOBS");
        assert_eq!(l.stan, LosZlecenia::Wlasciciel);
        assert!(
            l.co[0].contains("oferta ma krok") && l.co[0].contains("a100"),
            "{:?}",
            l.co
        );
    }

    #[test]
    fn uwaga_przy_okazji_nie_otwiera_sprawy_a_odlegly_krok_ma_date() {
        let w = "Terminal 3: termin minął, nic nie oddajemy, status zamknięty.\n\nPrzy okazji: 8 zapisów biorę w najbliższym przebiegu.";
        assert_eq!(
            los(w, (1, true), "Czy odpuścić Terminal 3?", "jarvo-hacker").stan,
            LosZlecenia::Zamkniete
        );
        let w = "No Fluff Jobs: zostawiam trzy oferty z blokadą Turnstile z krokiem „wysłać” na 4 stycznia 2027.";
        assert_eq!(
            kiedy(los(w, (1, true), "Czy zostawić No Fluff Jobs?", "steveJOBS").termin),
            "04.01.2027 23:59"
        );
    }

    #[test]
    fn nieudane_bez_kroku_wlasciciela_to_nie_dziala_z_terminem() {
        let w = "FrontierOR: Turnstile nie przechodzi, spróbuję z telefonu. Rejestracja do 29.12 23:59.";
        let l = los(
            w,
            (1, true),
            "Czy Hacker ma zarejestrować się w FrontierOR?",
            "jarvo-hacker",
        );
        let k = karta_z_wyniku(None, w, &l, "Czy zapisać się na FrontierOR?", "jarvo-hacker", &[], TS);
        assert_eq!((k.rodzaj.as_str(), k.pytania.len()), ("zepsute", 0));
        assert_eq!(
            (k.zrodla.len(), k.link, k.zdania[0].z.len()),
            (0, None, 0),
            "nie wiadomo, z którego raportu"
        );
        assert_eq!(k.zdania[1].t.pl, "Termin: do 29.12 23:59.");
        assert!(
            nic_nie_czeka("Agenci zamknęli 76 zadań i nic nie stoi zablokowane.")
                && nic_nie_czeka("żadna sprawa nie czeka na Twoją decyzję")
        );
        assert!(!nic_nie_czeka("Trader nic nie zarobił."));
    }
}
