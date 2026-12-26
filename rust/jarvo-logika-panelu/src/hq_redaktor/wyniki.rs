//! Co wyszło z pytania, które agent dostał do rozstrzygnięcia sam. Skończona tura agenta to jeszcze nie załatwiona sprawa:
//! formularz mógł nie przejść, a krok właściciela dalej czekać. Pierwsze jest to, co agent sam zadeklarował w linii
//! „WYNIK n: …” (prosi o nią polecenie). Dopiero bez niej mówi treść odpowiedzi, tylko ta jej część, która jest o tym pytaniu.

use std::collections::HashSet;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use regex::Regex;
use serde::Serialize;

use super::pytania::{nazwy_i_agenci, termin_pytania};
use super::{
    Karta, Pytanie, Tekst, Wpis, Zdanie, chwila_lokalna, daty, lokalnie, rdzenie, skroc, ta_sama_nazwa, termin_wiersza,
};

const ZDANIE_MAKS: usize = 220;

static LINIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^[ \t>*_`-]*WYNIK(?:[ \t]+(\d+))?[ \t*_]*:[ \t]*(.+?)[ \t*_`]*$").expect("stały wzorzec")
});
static WLASCICIEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)wymaga\w* (?:od Ciebie|Twoj)|Twoj\w+ (?:klikni|ręk|krok)|(?:ręcznie|kliknięcie) z innej przeglądarki|(?:zostaje|został\w*) (?:Ci|dla Ciebie)\b|musisz (?:sam|klikn|wejść|podać|zalogować)|(?:needs?|requires?) (?:you\b|your (?:click|hand|step))|only you can")
        .expect("stały wzorzec")
});
static NIE_WYSZLO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bnie (?:zosta[łl]\w* |jest )?(?:jeszcze )?(?:wysłan|przechodzi|przesz[łe]|dało się|dał się|udał[oa]? się|reagują|zadziała|renderuje)|niewysłan|captch|turnstile|odrzucon\w* przez|zablokował|zatrzymał|(?:could|can|did|was|is)(?:n['’]t| not) (?:yet )?(?:be )?(?:submit|sen[dt]|finish|complete|go through)|blocked by")
        .expect("stały wzorzec")
});
static ROBI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)jeszcze nie (?:zrobi|wysła|skończy)|w (?:kolejnym|następnym|najbliższym) (?:kroku|przebiegu|ruchu)|próbuję dalej|spróbuję|ponowi[ćę]|dokończę|zostało (?:zrobić|wysłać|oddać)|\bkrok: |\bin the next (?:step|run)|\bI(?:['’]| wi)ll (?:retry|try|finish|continue)|still (?:need|have) to")
        .expect("stały wzorzec")
});
static ZROBIONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)wysłan|wysłał|zrobi(?:łe|ła|one)|zdecydował|wybrał|zatwierdz|zamkni|zamkną|odpuszcz|oddał|oddan|nie oddajemy|zostawiam|uzupełni|załatwi|zapisał|gotow|\b(?:done|sent|submitted|decided|closed|approved|dropped|finished|completed|registered)\b")
        .expect("stały wzorzec")
});
/// „27.12 23:59 SGT = 17:59 CET”, „28.12 23:59 PST = 29.12 07:59 czasu PL”: agent przeliczył już termin na czas właściciela.
static PO_POLSKU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(\d{1,2})\.(\d{1,2})\D{0,12}\d{1,2}:\d{2}[^=\n]{0,12})?=\s*(?:(\d{1,2})\.(\d{1,2})\.?\s+)?(\d{1,2}):(\d{2})\s*(?:CET|CEST|czasu P|PL\b)")
        .expect("stały wzorzec")
});
/// Termin w obcej strefie, który agent podał z jej nazwą.
static W_STREFIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(\d{1,2})\.(\d{1,2})\.?(?:\d{4})?\D{0,4}(\d{1,2}):(\d{2})\s*(UTC|GMT|EST|EDT|CST|CDT|PST|PDT|AoE|SGT)\b",
    )
    .expect("stały wzorzec")
});
const STREFY: [(&str, i64); 10] = [
    ("UTC", 0),
    ("GMT", 0),
    ("EST", -5),
    ("EDT", -4),
    ("CST", -6),
    ("CDT", -5),
    ("PST", -8),
    ("PDT", -7),
    ("AoE", -12),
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
    LazyLock::new(|| Regex::new(r"^[-•*\s]*([^:(\n]{2,60}?)\s*(?:\([^)\n]*\))?:").expect("stały wzorzec"));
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

/// Odpowiedź agenta bez linii „WYNIK n: …”, które są dla panelu.
pub fn bez_linii_wyniku(wynik: &str) -> String {
    LINIA.replace_all(wynik, "").trim().to_owned()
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

/// Termin z linii odpowiedzi; przeliczony przez agenta na czas właściciela jest pewniejszy niż data w obcej strefie.
fn termin(linia: &str, ts: f64) -> Option<f64> {
    let rok = |m: u32| {
        let dzis = lokalnie(ts).date_naive();
        dzis.year() + i32::from(m + 6 < dzis.month())
    };
    if let Some(c) = PO_POLSKU.captures(linia) {
        let liczba = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
        let (dzien, miesiac) = (liczba(3).or(liczba(1)), liczba(4).or(liczba(2)));
        if let (Some(d), Some(m), Some(g), Some(min)) = (dzien, miesiac, liczba(5), liczba(6)) {
            let chwila = NaiveDate::from_ymd_opt(rok(m), m, d)
                .and_then(|x| Some(NaiveDateTime::new(x, NaiveTime::from_hms_opt(g, min, 0)?)));
            return chwila.and_then(chwila_lokalna);
        }
    }
    if let Some(c) = W_STREFIE.captures(linia) {
        let liczba = |i: usize| c[i].parse::<u32>().unwrap_or(99);
        let przesuniecie = STREFY.iter().find(|(n, _)| *n == &c[5]).map_or(0, |(_, h)| *h);
        let chwila = NaiveDate::from_ymd_opt(rok(liczba(2)), liczba(2), liczba(1))
            .and_then(|x| x.and_hms_opt(liczba(3), liczba(4), 0))?;
        return Some((chwila.and_utc().timestamp() - przesuniecie * 3600) as f64);
    }
    data_iso(linia).or_else(|| termin_wiersza(linia, ts))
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
        .last()?;
    let mut pola = c[2].split('|').map(str::trim);
    let slowo = pola.next()?.to_lowercase();
    let ma = |wzory: &[&str]| wzory.iter().any(|w| slowo.contains(w));
    let stan = if ma(&["właściciel", "wlasciciel", "owner"]) {
        LosZlecenia::Wlasciciel
    } else if ma(&["nie uda", "nie wysz", "fail"]) {
        LosZlecenia::NieWyszlo
    } else if ma(&["w toku", "progress"]) {
        LosZlecenia::RobiDalej
    } else if ma(&["zrobione", "odpuszcz", "done", "dropped"]) {
        LosZlecenia::Zamkniete
    } else {
        return None;
    };
    let co = pola.next().filter(|t| !t.is_empty()).map(|t| skroc(t, ZDANIE_MAKS));
    let termin = pola.next().and_then(|t| termin(&format!("do {t}"), ts));
    Some(match stan {
        LosZlecenia::Zamkniete => Los { stan, ..Los::default() },
        _ => Los {
            stan,
            co: co.into_iter().collect(),
            termin,
        },
    })
}

/// Akapity odpowiedzi o tym pytaniu. Jedno polecenie niesie kilka pytań, a odpowiedź ma na każde swój akapit; `None`, gdy
/// żaden nie jest o nim.
fn o_pytaniu(wynik: &str, pytanie: &str, agent: &str, imiona: &[String]) -> Option<String> {
    let agent = agent.trim_start_matches("jarvo-");
    let nazwy: Vec<String> = nazwy_i_agenci(pytanie, imiona)
        .into_iter()
        .filter(|n| n != "jarvo" && !ta_sama_nazwa(n, agent))
        .collect();
    let slowa = rdzenie(pytanie);
    let akapity: Vec<&str> = wynik.split("\n\n").filter(|a| !a.trim().is_empty()).collect();
    let z_nazwa: Vec<&str> = akapity
        .iter()
        .copied()
        .filter(|a| {
            let w = nazwy_i_agenci(&format!("Sprawa {a}"), imiona);
            nazwy.iter().any(|n| w.iter().any(|x| ta_sama_nazwa(n, x)))
        })
        .collect();
    if !z_nazwa.is_empty() {
        return Some(z_nazwa.join("\n\n"));
    }
    let bliski = |a: &&str| rdzenie(a).intersection(&slowa).count();
    let najblizszy = akapity.iter().copied().max_by_key(bliski)?;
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
        false => o_pytaniu(&tresc, pytanie, agent, imiona).unwrap_or_default(),
    };
    let zdania = zdania(&tresc);
    let pierwsze = |r: &Regex| zdania.iter().copied().find(|z| r.is_match(z));
    let (wlasciciel, nie_wyszlo, robi) = (pierwsze(&WLASCICIEL), pierwsze(&NIE_WYSZLO), pierwsze(&ROBI));
    let stan = match (wlasciciel, nie_wyszlo, robi) {
        (Some(_), ..) => LosZlecenia::Wlasciciel,
        (_, Some(_), _) => LosZlecenia::NieWyszlo,
        (_, _, Some(_)) => LosZlecenia::RobiDalej,
        _ if zdania.iter().any(|z| ZROBIONE.is_match(z)) => LosZlecenia::Zamkniete,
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
    let najblizszy = |czytaj: fn(&str, f64) -> Option<f64>| {
        let chwile = tresc.lines().filter_map(|l| czytaj(l, ts));
        chwile.filter(|t| *t > ts).min_by(f64::total_cmp)
    };
    let termin = z_pytania()
        .or_else(|| najblizszy(termin))
        .or_else(|| najblizszy(sama_data));
    Los { stan, co, termin }
}

/// Dwa polecenia dla tego samego agenta o tej samej rzeczy z nazwy („AI4Life”): nowsza odpowiedź mówi, jak jest teraz.
pub fn ta_sama_sprawa(a: &str, b: &str, agent: &str, imiona: &[String]) -> bool {
    let agent = agent.trim_start_matches("jarvo-");
    let nazwy = |t: &str| {
        let mut n = nazwy_i_agenci(t, imiona);
        n.retain(|n| n != "jarvo" && !ta_sama_nazwa(n, agent));
        n
    };
    let w_b = nazwy(b);
    nazwy(a).iter().any(|n| w_b.iter().any(|x| ta_sama_nazwa(n, x)))
}

/// Nazwa sprawy na karcie: nagłówek akapitu agenta („Hugging Face Wild Card: …”) albo nazwa z pytania.
fn nazwa_sprawy(wynik: &str, pytanie: &str, agent: &str, imiona: &[String]) -> String {
    let akapit = o_pytaniu(&bez_linii_wyniku(wynik), pytanie, agent, imiona).unwrap_or_else(|| bez_linii_wyniku(wynik));
    NAGLOWEK
        .captures(akapit.trim())
        .map(|c| c[1].trim().to_owned())
        .filter(|n| n.split_whitespace().count() <= 6)
        .unwrap_or_else(|| skroc(pytanie, 60))
}

/// Karta ze sprawy, której agent nie skończył: krok właściciela to pytanie z przyciskami, a reszta stoi jako „nie działa”.
/// `w`: raport, z którego pochodzi pytanie.
pub fn karta_z_wyniku(
    w: &Wpis,
    wynik: &str,
    los: &Los,
    pytanie: &str,
    agent: &str,
    imiona: &[String],
    teraz: f64,
) -> Karta {
    let nazwa = nazwa_sprawy(wynik, pytanie, agent, imiona);
    let (zrodla, para) = (vec![w.id.clone()], |pl: String, en: String| Tekst { pl, en });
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
                t: para(
                    format!("{nazwa}: zrobisz ten jeden krok sam?"),
                    format!("{nazwa}: will you do this one step yourself?"),
                ),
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
            .tekst
            .lines()
            .filter(|l| l.contains(&nazwa))
            .find_map(|l| ADRES.find(l))
            .map(|m| m.as_str().trim_end_matches(['.', ';', ':']).to_owned()),
        profil: agent.to_owned(),
        zrodla,
        ..Karta::default()
    }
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
            "Czy Hacker ma wypełnić ręcznie 7 pytań planu AI4Life?",
            "jarvo-hacker",
        );
        assert_eq!(
            (l.stan, kiedy(l.termin)),
            (LosZlecenia::Wlasciciel, "27.12.2026 17:59".to_owned())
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
            &Wpis {
                id: "w".to_owned(),
                tekst: "1. AI4Life: wypełnisz (https://forms.gle/abc)?".to_owned(),
                ..Wpis::default()
            },
            w,
            &l,
            "Czy…?",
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
        assert_eq!(
            l("Czy Hacker ma budować projekt Zoo Winter Makeathon w święta?"),
            (LosZlecenia::RobiDalej, "29.12.2026 07:59".to_owned())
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
        let k = karta_z_wyniku(&Wpis::default(), w, &l, "Czy…?", "jarvo-hacker", &[], TS);
        assert_eq!((k.rodzaj.as_str(), k.pytania.len()), ("zepsute", 0));
        assert_eq!(k.zdania[1].t.pl, "Termin: do 29.12 23:59.");
        assert!(
            nic_nie_czeka("Agenci zamknęli 76 zadań i nic nie stoi zablokowane.")
                && nic_nie_czeka("żadna sprawa nie czeka na Twoją decyzję")
        );
        assert!(!nic_nie_czeka("Trader nic nie zarobił."));
    }
}
