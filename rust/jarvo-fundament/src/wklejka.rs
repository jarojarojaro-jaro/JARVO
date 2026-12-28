//! Właściciel wkleja wiadomości agentów i dopisuje pod nimi, czasem w tej samej linii, swoje zdanie. Ten moduł mówi,
//! które kawałki wiadomości są kopią wcześniejszych słów z rozmów, a co właściciel napisał teraz sam, układa z tego
//! tekst dla agenta i wyjmuje z takiego tekstu same słowa właściciela. Bez modelu.
//!
//! Porównanie idzie po samych literach i cyfrach, więc przeżywa utracone pogrubienia, punktory, tabele i podziały linii.

use std::borrow::{Borrow, Cow};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;

/// Tyle liter i cyfr (ok. 40 znaków tekstu) ma najkrótszy cytat; krótszy musi być całą linią przy innym cytacie.
const MIN_CYTAT: usize = 32;
const MIN_SLOW: usize = 3;
/// Tyle liter przerwy łączy dwa kawałki tego samego tekstu, między którymi stoi jedno zmienione słowo.
const PRZERWA: usize = 24;
/// Długość kawałka, od którego zaczyna się dopasowanie.
const ZIARNO: usize = 16;
/// Ogon dopasowania za końcem zdania albo linii: do tylu słów i liter to przypadkowa zgodność ze słowami właściciela.
const OGON_SLOW: usize = 3;
const OGON_LITER: usize = 18;
/// Cała linia agenta przy cytacie z innej wiadomości; przy tej samej wystarczy każda długość.
const MIN_LINIA: usize = 12;
/// Cała linia agenta, która stoi sama, bez innego cytatu obok.
const MIN_SAMA_LINIA: usize = 20;
/// Tyle słów ma najkrótszy dopisek właściciela między skopiowanymi dymkami; krótsze linie to napisy panelu.
const MIN_SLOW_DOPISKU: usize = 3;
const MAX_LINII_DOPISKU: usize = 2;
const MAX_ZNAKOW_DOPISKU: usize = 160;
const MIN_SLOW_LINII: usize = 4;
/// Początki linii, które panel pisze pod dymkami, po polsku i angielsku.
const PANEL: [&str; 6] = [
    "Czeka w kolejce",
    "trwająca praca:",
    "Dopisana do trwającej",
    "Queued",
    "work in progress:",
    "Added to the work",
];

/// Litera albo cyfra bez wielkości, razem z tym, co stoi przed nią: nowe słowo, zdanie, linia.
#[derive(Debug, Clone, Copy)]
struct Znak(u32);

impl Znak {
    const SLOWO: u32 = 1 << 24;
    const ZDANIE: u32 = 1 << 25;
    const LINIA: u32 = 1 << 26;
    /// „Karta” i „zadanie”: panel zamienia jedno na drugie w wiadomościach agentów.
    const ZADANIE: u32 = 1;

    fn litera(self) -> u32 {
        self.0 & 0x00ff_ffff
    }
    fn slowo(self) -> bool {
        self.0 & Self::SLOWO != 0
    }
    fn zdanie(self) -> bool {
        self.0 & Self::ZDANIE != 0
    }
    fn linia(self) -> bool {
        self.0 & Self::LINIA != 0
    }
}

/// Wcześniejszy tekst z rozmów: agenta albo samego właściciela (`kto` = `None`).
#[derive(Debug, Clone)]
pub struct Zrodlo {
    pub kto: Option<String>,
    pub kiedy: f64,
    tekst: Vec<Znak>,
    /// Początki linii w `tekst`.
    linie: Vec<u32>,
}

impl Zrodlo {
    pub fn nowe(kto: Option<String>, kiedy: f64, tekst: &str) -> Self {
        let tekst: Vec<Znak> = znaki(tekst).map(|(z, _)| z).collect();
        let linie = (0..tekst.len() as u32).filter(|i| tekst[*i as usize].linia()).collect();
        Self {
            kto,
            kiedy,
            tekst,
            linie,
        }
    }
}

/// Kawałek wiadomości przepisany z wcześniejszego tekstu (bajty wiadomości).
#[derive(Debug, Clone, PartialEq)]
pub struct Cytat {
    pub gdzie: Range<usize>,
    /// Autor; `None` to wcześniejsze słowa właściciela albo nagłówek dymka, skopiowane z rozmowy razem z odpowiedzią.
    pub kto: Option<String>,
    pub kiedy: f64,
}

/// Numer punktu listy na początku linii („4. ”, „2) ”): zaznaczenie w przeglądarce raz go ma, raz nie.
fn numer_punktu(linia: &str) -> usize {
    let cyfry = linia.bytes().take_while(u8::is_ascii_digit).count();
    let jest =
        (1..=2).contains(&cyfry) && linia[cyfry..].starts_with(['.', ')']) && linia[cyfry + 1..].starts_with(' ');
    if jest { cyfry + 1 } else { 0 }
}

fn znaki(tekst: &str) -> impl Iterator<Item = (Znak, Range<usize>)> + '_ {
    let mut i = 0;
    let mut przed = Znak::SLOWO | Znak::ZDANIE | Znak::LINIA;
    let mut koniec_zdania = false;
    std::iter::from_fn(move || {
        while let Some(c) = tekst[i..].chars().next() {
            if przed & Znak::LINIA != 0 && c.is_ascii_digit() {
                i += numer_punktu(&tekst[i..]);
            }
            let c = if c.is_ascii_digit() {
                tekst[i..].chars().next()?
            } else {
                c
            };
            let od = i;
            i += c.len_utf8();
            if c.is_alphanumeric() {
                let mut litera = u32::from(c.to_lowercase().next().unwrap_or(c));
                if przed & Znak::SLOWO != 0 && matches!(c, 'k' | 'K' | 'z' | 'Z') {
                    let ile = tekst[od..]
                        .find(|c: char| !c.is_alphanumeric())
                        .unwrap_or(tekst.len() - od);
                    let slowo = tekst[od..od + ile].to_lowercase();
                    if ile <= 12 && (["kart", "karci", "zadan"].iter().any(|p| slowo.starts_with(p))) {
                        (litera, i) = (Znak::ZADANIE, od + ile);
                    }
                }
                let z = Znak(litera | przed);
                (przed, koniec_zdania) = (0, false);
                return Some((z, od..i));
            }
            przed |= Znak::SLOWO;
            match c {
                '\n' => (przed, koniec_zdania) = (przed | Znak::ZDANIE | Znak::LINIA, false),
                '.' | '!' | '?' | ':' | ';' | '…' => koniec_zdania = true,
                // adres linku markdown nie trafia do schowka, zostaje sam opis
                ']' if tekst[i..].starts_with('(') => i += tekst[i..].find(')').unwrap_or(0),
                _ if c.is_whitespace() && koniec_zdania => przed |= Znak::ZDANIE,
                _ => {}
            }
        }
        None
    })
}

const MNOZNIK: u64 = 0x0000_0100_0000_01b3;

/// Skróty kolejnych okien po `ZIARNO` liter, liczone krocząco.
fn skroty(t: &[Znak]) -> impl Iterator<Item = u64> + '_ {
    let wypada = MNOZNIK.wrapping_pow(ZIARNO as u32);
    let dolicz = |h: u64, z: Znak| h.wrapping_mul(MNOZNIK).wrapping_add(u64::from(z.litera()));
    let mut h = t.iter().take(ZIARNO - 1).fold(0_u64, |h, z| dolicz(h, *z));
    t.iter().skip(ZIARNO - 1).enumerate().map(move |(i, z)| {
        h = dolicz(h, *z);
        if i > 0 {
            h = h.wrapping_sub(u64::from(t[i - 1].litera()).wrapping_mul(wypada));
        }
        h
    })
}

/// Dopasowanie w literach: wiadomość `[a, b)`, źródło od `z`.
#[derive(Debug, Clone, Copy)]
struct Traf {
    a: usize,
    b: usize,
    zrodlo: usize,
    z: usize,
    /// Zaczyna albo kończy się tam, gdzie zdanie agenta; bez tego liczy się tylko jako dalszy ciąg innego cytatu.
    caly: bool,
}

fn trafienia(w: &[Znak], zrodla: &[impl Borrow<Zrodlo>], skopiowane_dymki: bool) -> Vec<Traf> {
    let mut ziarna: HashMap<u64, Vec<usize>> = HashMap::new();
    // większość okien źródeł odpada na jednym bicie, bez zaglądania do mapy
    let mut sito = vec![0_u64; 1 << 10];
    let bit = |h: u64| ((h >> 48) as usize & 0x3ff, 1_u64 << (h >> 58));
    for (i, h) in skroty(w).enumerate() {
        ziarna.entry(h).or_default().push(i);
        let (nr, b) = bit(h);
        sito[nr] |= b;
    }
    let mut out: Vec<Traf> = Vec::new();
    // Bez nagłówków dymków dawne słowa właściciela służą wyłącznie do odrzucania
    // cytatów agentów. Jeśli żaden agent nie pasuje, nie trzeba ich porównywać.
    let wszystkie = zrodla.iter().map(Borrow::borrow).enumerate();
    let agenci = wszystkie.clone().filter(|(_, z)| z.kto.is_some());
    let wlasne = wszystkie.filter(|(_, z)| z.kto.is_none());
    'zrodla: for (zrodlo, zr) in agenci.chain(wlasne) {
        let tylko_do_odrzucania = zr.kto.is_none() && !skopiowane_dymki;
        if tylko_do_odrzucania && out.is_empty() {
            break;
        }
        let t = &zr.tekst;
        let mut od = 0;
        for (z, h) in skroty(t).enumerate() {
            let (s, b) = bit(h);
            if z < od || sito[s] & b == 0 {
                continue;
            }
            for &i in ziarna.get(&h).into_iter().flatten() {
                let rowne = |(x, y): &(&Znak, &Znak)| x.litera() == y.litera();
                let wstecz = w[..i].iter().rev().zip(t[..z].iter().rev()).take_while(rowne).count();
                let (a, z) = (i - wstecz, z - wstecz);
                let dl = w[a..].iter().zip(&t[z..]).take_while(rowne).count();
                if dl >= ZIARNO {
                    out.push(Traf {
                        a,
                        b: a + dl,
                        zrodlo,
                        z,
                        caly: false,
                    });
                    od = od.max(z + dl - ZIARNO + 1);
                    // Całość nie podlega przycięciu i pokrywa każdy cytat co najmniej
                    // tak dobrze jak dowolny jej fragment z tą samą datą.
                    if tylko_do_odrzucania && dl == w.len() {
                        continue 'zrodla;
                    }
                }
            }
        }
    }
    out
}

/// Granice dopasowania na granicach słów i zdań: przypadkowo zgodny ogon to już słowa właściciela.
fn przytnij(t: &mut Traf, w: &[Znak], zrodlo: &[Znak]) {
    let z = |i: usize| i + t.z - t.a;
    let (mut a, mut b) = (t.a, t.b);
    let nowe_slowo = |l: &[Znak], i: usize| l.get(i).is_none_or(|x| x.slowo());
    let nowe_zdanie = |l: &[Znak], i: usize| l.get(i).is_none_or(|x| x.zdanie());
    let nowa_linia = |i: usize| w.get(i).is_none_or(|x| x.linia());
    // słowo urwane w połowie zostaje, gdy tak zaczyna albo kończy się zaznaczenie; słowo właściciela odpada
    while b > a && (!nowe_slowo(zrodlo, z(b)) && !nowa_linia(b) || b < t.b && !w[b].slowo()) {
        b -= 1;
    }
    while a < b && (!zrodlo[z(a)].slowo() && !w[a].linia() || a > t.a && !w[a].slowo()) {
        a += 1;
    }
    let malo_slow =
        |x: usize, y: usize| y - x <= OGON_LITER && w[x..y].iter().filter(|l| l.slowo()).count() <= OGON_SLOW;
    if !nowa_linia(b)
        && !nowe_zdanie(zrodlo, z(b))
        && let Some(i) = (a + 1..b).rev().find(|&i| zrodlo[z(i)].zdanie())
        && w[i].slowo()
        && malo_slow(i, b)
    {
        b = i;
    }
    if a < b
        && !w[a].linia()
        && !zrodlo[z(a)].zdanie()
        && let Some(i) = (a + 1..b).find(|&i| zrodlo[z(i)].zdanie())
        && w[i].slowo()
        && malo_slow(a, i)
    {
        a = i;
    }
    let cale = |i: usize| nowa_linia(i) || nowe_zdanie(zrodlo, z(i));
    t.caly = nowa_linia(a) || (cale(a) && cale(b)) || ((cale(a) || cale(b)) && b - a >= 2 * MIN_CYTAT);
    t.z += a - t.a;
    (t.a, t.b) = (a, b);
}

/// Czy między dwoma kawałkami tego samego źródła stoi w wiadomości inne słowo zamiast słowa agenta. Gdy w źródle nic
/// między nimi nie ma, to, co stoi w wiadomości, dopisał właściciel.
fn zamienione_slowo(w: &[Znak], a: &Traf, b: &Traf) -> bool {
    a.zrodlo == b.zrodlo
        && (a.b..=a.b + PRZERWA).contains(&b.a)
        && b.z.checked_sub(a.z + a.b - a.a).is_some_and(|n| n > 0 && n <= PRZERWA)
        && w[a.b..=b.a].iter().filter(|l| l.slowo()).count() <= 2
        && !w[a.b].zdanie()
        && !w[b.a].zdanie()
}

/// Kawałki tego samego tekstu przed cytatem i za nim, rozdzielone jednym zamienionym słowem, razem z tym słowem.
fn dalsze_ciagi(w: &[Znak], wziete: &mut Vec<Traf>, mut urwane: Vec<Traf>) {
    loop {
        let ile = urwane.len();
        urwane.retain(|u| {
            if wziete.iter().any(|t| t.a < u.b && u.a < t.b) {
                return false;
            }
            for t in wziete.iter_mut() {
                if zamienione_slowo(w, t, u) {
                    t.b = u.b;
                    return false;
                }
                if zamienione_slowo(w, u, t) {
                    (t.a, t.z) = (u.a, u.z);
                    return false;
                }
            }
            true
        });
        if urwane.len() == ile {
            break;
        }
    }
    wziete.sort_by_key(|t| t.a);
    wziete.dedup_by(|b, a| {
        let razem = zamienione_slowo(w, a, b);
        if razem {
            a.b = b.b;
        }
        razem
    });
}

/// Najdłuższa wiadomość z samej wklejki, którą bierzemy za wybór właściciela.
const MAX_WYBORU: usize = 300;

/// Krótsza wiadomość nie ma czego cytować.
pub fn moze_miec_cytat(wiadomosc: &str) -> bool {
    znaki(wiadomosc).nth(MIN_SAMA_LINIA).is_some()
}

/// Cytaty w wiadomości, od początku, bez nakładania. `zrodla` to wcześniejsze wiadomości agentów i właściciela od
/// najstarszej, `nazwy` to nazwy agentów, które panel pisze nad dymkami.
pub fn rozpoznaj(wiadomosc: &str, zrodla: &[impl Borrow<Zrodlo>], nazwy: &[String]) -> Vec<Cytat> {
    rozpoznaj_z(wiadomosc, zrodla, nazwy, trafienia)
}

fn rozpoznaj_z<Z: Borrow<Zrodlo>>(
    wiadomosc: &str,
    zrodla: &[Z],
    nazwy: &[String],
    szukaj: impl FnOnce(&[Znak], &[Z], bool) -> Vec<Traf>,
) -> Vec<Cytat> {
    let (w, gdzie): (Vec<Znak>, Vec<Range<usize>>) = znaki(wiadomosc).unzip();
    let bajty = |a: usize, b: usize| gdzie[a].start..gdzie[b - 1].end;
    let skopiowane_dymki = wiadomosc
        .lines()
        .any(|l| l.contains(':') && l.contains(',') && naglowek_dymka(l, nazwy) == Some(true));
    let mut trafy = szukaj(&w, zrodla, skopiowane_dymki);
    let zrodlo = |t: &Traf| zrodla[t.zrodlo].borrow();
    for t in &mut trafy {
        przytnij(t, &w, &zrodlo(t).tekst);
    }
    // sam adres albo ścieżka pada u obu stron bez wklejania
    trafy.retain(|t| t.b > t.a && wiadomosc[bajty(t.a, t.b)].split_whitespace().count() >= MIN_SLOW);
    let urwane: Vec<Traf> = trafy.extract_if(.., |t| !t.caly || t.b < t.a + MIN_CYTAT).collect();
    let (wlasne, mut agenta): (Vec<Traf>, Vec<Traf>) = trafy.iter().partition(|t| zrodlo(t).kto.is_none());
    // słowa, które właściciel napisał pierwszy, a agent tylko powtórzył, zostają słowami właściciela
    agenta.retain(|t| {
        let u_agenta = trafy
            .iter()
            .filter(|x| zrodlo(x).kto.is_some() && x.a <= t.a && x.b >= t.b);
        let pierwszy = u_agenta.map(|x| zrodlo(x).kiedy).fold(f64::INFINITY, f64::min);
        !wlasne.iter().any(|o| {
            let wspolne = o.b.min(t.b).saturating_sub(o.a.max(t.a));
            zrodlo(o).kiedy < pierwszy && wspolne * 10 >= (t.b - t.a) * 9
        })
    });
    agenta.sort_by(|x, y| {
        (y.b - y.a)
            .cmp(&(x.b - x.a))
            .then(zrodlo(y).kiedy.total_cmp(&zrodlo(x).kiedy))
    });
    let mut wziete: Vec<Traf> = Vec::new();
    for mut t in agenta {
        for p in &wziete {
            if p.a <= t.a && t.a < p.b {
                let o = p.b.min(t.b) - t.a;
                (t.a, t.z) = (t.a + o, t.z + o);
            }
            if p.a < t.b && t.b <= p.b {
                t.b = p.a.max(t.a);
            }
        }
        if t.b >= t.a + MIN_CYTAT && !wziete.iter().any(|p| t.a < p.b && p.a < t.b) {
            wziete.push(t);
        }
    }
    dalsze_ciagi(&w, &mut wziete, urwane);
    let mut cytaty: Vec<Cytat> = wziete
        .iter()
        .map(|t| {
            let z = zrodlo(t);
            Cytat {
                gdzie: bajty(t.a, t.b),
                kto: z.kto.clone(),
                kiedy: z.kiedy,
            }
        })
        .collect();
    let dawne: Vec<(Range<usize>, f64)> = wlasne.iter().map(|t| (bajty(t.a, t.b), zrodlo(t).kiedy)).collect();
    dolacz_linie(
        &Wiadomosc {
            tekst: wiadomosc,
            w: &w,
            gdzie: &gdzie,
        },
        zrodla,
        dawne,
        nazwy,
        skopiowane_dymki,
        &mut cytaty,
    );
    scal(wiadomosc, cytaty)
}

/// Sama krótka wklejka słów adresata, bez dopisku, to wybór właściciela („biorę tę opcję”), a nie cytat: wtedy lista
/// wraca pusta. Wklejone słowa kogoś innego zostają cytatem, bo adresat ma je dopiero przeczytać.
pub fn bez_wyboru(wiadomosc: &str, cytaty: Vec<Cytat>, adresat: Option<&str>) -> Vec<Cytat> {
    let wybor = cytaty.len() == 1
        && adresat.is_some()
        && cytaty[0].kto.as_deref() == adresat
        && wiadomosc.chars().count() <= MAX_WYBORU
        && bez_cytatow(wiadomosc, &cytaty).is_empty();
    if wybor { Vec::new() } else { cytaty }
}

struct Wiadomosc<'a> {
    tekst: &'a str,
    w: &'a [Znak],
    gdzie: &'a [Range<usize>],
}

impl Wiadomosc<'_> {
    /// Numery liter leżących w bajtach `r`.
    fn litery(&self, r: &Range<usize>) -> Range<usize> {
        self.gdzie.partition_point(|g| g.start < r.start)..self.gdzie.partition_point(|g| g.start < r.end)
    }

    /// Niepuste linie jako bajty bez znaku końca linii.
    fn linie(&self) -> Vec<Range<usize>> {
        let mut od = 0;
        let linie = self.tekst.split_inclusive('\n').map(|l| {
            let r = od..od + l.trim_end_matches(['\n', '\r']).len();
            od += l.len();
            r
        });
        linie.filter(|r| !self.tekst[r.clone()].trim().is_empty()).collect()
    }
}

/// Krótkie linie przy cytacie: nagłówki, punkty i wiersze tabel agenta, a przy skopiowanych dymkach także ich nagłówki
/// i wcześniejsze słowa właściciela.
fn dolacz_linie(
    m: &Wiadomosc<'_>,
    zrodla: &[impl Borrow<Zrodlo>],
    dawne: Vec<(Range<usize>, f64)>,
    nazwy: &[String],
    skopiowane_dymki: bool,
    cytaty: &mut Vec<Cytat>,
) {
    let linie = m.linie();
    let naklada = |c: &Cytat, r: &Range<usize>| c.gdzie.start < r.end && r.start < c.gdzie.end;
    let dymki: Vec<Option<bool>> = linie
        .iter()
        .map(|r| naglowek_dymka(&m.tekst[r.clone()], nazwy))
        .collect();
    if skopiowane_dymki {
        // między nagłówkami stoi treść cudzych dymków; sama godzina lub nazwa agenta otwiera/zamyka zakres tylko przy cytacie albo nagłówku
        let cytat_do_konca = |r: &Range<usize>| {
            let end = m.litery(r).end;
            cytaty.iter().any(|c| naklada(c, r) && m.litery(&c.gdzie).end >= end)
                || dawne
                    .iter()
                    .any(|(d, _)| d.start < r.end && r.start < d.end && m.litery(d).end >= end)
        };
        let cytat_od_poczatku = |r: &Range<usize>| {
            let start = m.litery(r).start;
            cytaty
                .iter()
                .any(|c| naklada(c, r) && m.litery(&c.gdzie).start <= start)
                || dawne
                    .iter()
                    .any(|(d, _)| d.start < r.end && r.start < d.end && m.litery(d).start <= start)
        };
        let poczatek_dymka = |mut j: usize| match dymki[j] {
            Some(true) => true,
            Some(false) => {
                while j + 1 < linie.len() && dymki[j] == Some(false) {
                    j += 1;
                }
                dymki[j] == Some(true) || cytat_od_poczatku(&linie[j])
            }
            None => false,
        };
        let koniec_dymka = |mut j: usize| match dymki[j] {
            Some(true) => true,
            Some(false) => {
                while j > 0 && dymki[j] == Some(false) {
                    j -= 1;
                }
                dymki[j] == Some(true) || cytat_do_konca(&linie[j])
            }
            None => false,
        };
        let zakres = (0..linie.len())
            .find(|&j| poczatek_dymka(j))
            .zip((0..linie.len()).rfind(|&j| koniec_dymka(j)));
        // Dopisek właściciela pod treścią dymka, przed następnym nagłówkiem: zdanie, którego nie ma w żadnym źródle,
        // stoi zaraz za rozpoznaną treścią. Linie panelu bez źródła („3 kroki · 0:12”) stoją pod nagłówkiem i nie są zdaniem.
        let mut dopiski = vec![false; linie.len()];
        if let Some((a, b)) = zakres {
            for j in a + 1..=b {
                let r = &linie[j];
                // cała linia ze źródła; sam początek („tak” przed dopiskiem „tak, cena zostaje”) to za mało
                let lit = m.litery(r);
                let ze_zrodla = cytaty.iter().any(|c| naklada(c, r))
                    || dawne.iter().any(|(d, _)| d.start < r.end && r.start < d.end)
                    || (!lit.is_empty()
                        && zrodla
                            .iter()
                            .any(|z| cala_linia(z.borrow(), &m.w[lit.clone()]) == Some(lit.len())));
                let slow = m.tekst[r.clone()]
                    .split_whitespace()
                    .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
                    .count();
                dopiski[j] = dymki[j].is_none()
                    && !ze_zrodla
                    && slow >= MIN_SLOW_DOPISKU
                    && (dopiski[j - 1] || cytat_do_konca(&linie[j - 1]));
            }
        }
        // Dopisek to najwyżej dwie krótkie linie zaraz nad nagłówkiem następnego dymka. Dłuższy nierozpoznany kawałek
        // (wynik narzędzia, cytowana strona, stara wiadomość) zostaje cytatem, bo cudze słowa wzięte za słowa
        // właściciela szkodzą bardziej niż pominięty dopisek.
        let mut j = 0;
        while j < linie.len() {
            if !dopiski[j] {
                j += 1;
                continue;
            }
            let koniec = (j..linie.len()).find(|k| !dopiski[*k]).unwrap_or(linie.len());
            let krotki = koniec - j <= MAX_LINII_DOPISKU
                && linie[j..koniec]
                    .iter()
                    .all(|r| m.tekst[r.clone()].chars().count() <= MAX_ZNAKOW_DOPISKU);
            if !krotki || dymki.get(koniec) != Some(&Some(true)) {
                dopiski[j..koniec].fill(false);
            }
            j = koniec;
        }
        let panel: Vec<(Range<usize>, f64)> = zakres
            .into_iter()
            .flat_map(|(a, b)| (a..=b).filter(|j| !dopiski[*j]).map(|j| (linie[j].clone(), 0.0)))
            .collect();
        for (gdzie, kiedy) in panel.into_iter().chain(dawne) {
            if !cytaty.iter().any(|c| naklada(c, &gdzie)) {
                cytaty.push(Cytat {
                    gdzie,
                    kto: None,
                    kiedy,
                });
            }
        }
    }
    let litery = |r: &Range<usize>| m.litery(r);
    // (ile liter, źródło) każdej linii, która zaczyna się całą linią źródła; liczone raz na linię
    let calosci: Vec<OnceCell<Vec<(usize, &Zrodlo)>>> = vec![OnceCell::new(); linie.len()];
    let nowy = |cytaty: &[Cytat]| {
        linie.iter().enumerate().find_map(|(i, l)| {
            let l_litery = litery(l);
            let zajeta = |r: &Range<usize>| cytaty.iter().find(|c| naklada(c, r));
            if l_litery.is_empty() || zajeta(l).is_some() {
                return None;
            }
            // sąsiednia linia musi być cytatem aż do tej: nad nią do końca, pod nią od początku
            let nad = i.checked_sub(1).map(|j| &linie[j]);
            let nad = nad.and_then(|s| zajeta(s).filter(|c| litery(&c.gdzie).end >= litery(s).end));
            let pod = linie.get(i + 1);
            let pod = pod.and_then(|s| zajeta(s).filter(|c| litery(&c.gdzie).start <= litery(s).start));
            let sasiad = nad.or(pod);
            let tresc = &m.w[l_litery.clone()];
            let pasuje = |ile: usize, z: &Zrodlo| match sasiad {
                Some(c) => {
                    (ile >= MIN_LINIA || (z.kiedy == c.kiedy && ile == tresc.len()))
                        && (ile == tresc.len() || nad.is_some())
                }
                None => ile >= MIN_SAMA_LINIA && tresc[..ile].iter().filter(|l| l.slowo()).count() >= MIN_SLOW_LINII,
            };
            let calosci = calosci[i].get_or_init(|| {
                zrodla
                    .iter()
                    .rev()
                    .map(Borrow::borrow)
                    .filter_map(|z| Some((cala_linia(z, tresc)?, z)))
                    .collect()
            });
            let (ile, z) = *calosci
                .iter()
                // wcześniejsze słowa właściciela tylko jako cała linia: „wyślij to do Anny, ale bez ceny” to nowe polecenie
                .filter(|(ile, z)| (z.kto.is_some() || (skopiowane_dymki && *ile == tresc.len())) && pasuje(*ile, z))
                .max_by_key(|(ile, _)| *ile)?;
            let wczesniej_wlasciciel = calosci
                .iter()
                .any(|(n, w)| w.kto.is_none() && w.kiedy < z.kiedy && *n >= ile);
            if z.kto.is_some() && sasiad.is_none() && wczesniej_wlasciciel {
                return None;
            }
            let gdzie = l.start..m.gdzie[l_litery.start + ile - 1].end;
            // sam adres pada u obu stron bez wklejania
            if sasiad.is_none() && m.tekst[gdzie.clone()].split_whitespace().count() < MIN_SLOW_LINII {
                return None;
            }
            Some(Cytat {
                gdzie,
                kto: z.kto.clone(),
                kiedy: z.kiedy,
            })
        })
    };
    while let Some(c) = nowy(cytaty) {
        cytaty.push(c);
    }
    cytaty.sort_by_key(|c| c.gdzie.start);
}

/// Ile liter z początku `linia` to cała linia źródła (reszta to dopisek właściciela w tej samej linii).
fn cala_linia(zrodlo: &Zrodlo, linia: &[Znak]) -> Option<usize> {
    let konce = zrodlo
        .linie
        .iter()
        .skip(1)
        .map(|i| *i as usize)
        .chain([zrodlo.tekst.len()]);
    let pasujace = zrodlo.linie.iter().zip(konce).filter_map(|(od, koniec)| {
        let wzor = &zrodlo.tekst[*od as usize..koniec];
        let zgodna = wzor.len() <= linia.len()
            && wzor.iter().zip(linia).all(|(x, y)| x.litera() == y.litera())
            && linia.get(wzor.len()).is_none_or(|l| l.slowo());
        zgodna.then_some(wzor.len())
    });
    pasujace.max()
}

/// Linia, którą przy dymku pisze sam panel: `Some(true)` dla pełnego nagłówka i stanu pracy, `Some(false)` dla samej
/// godziny albo samej nazwy agenta.
fn naglowek_dymka(linia: &str, nazwy: &[String]) -> Option<bool> {
    let l = linia.trim();
    if PANEL.iter().any(|p| l.starts_with(p)) || kroki(l) {
        return Some(true);
    }
    let (kto, godzina) = l.split_at(l.find(|c: char| c.is_ascii_digit()).unwrap_or(l.len()));
    let przed = kto.trim();
    let kto = przed.trim_end_matches(',');
    let agent = nazwy.iter().any(|n| n == kto);
    let czas = |t: &str| t.contains(':') && t.len() <= 10 && t.chars().all(|c| c.is_ascii_digit() || c == ':');
    if (agent || matches!(kto, "Ty" | "You")) && czas(godzina) {
        Some(true)
    } else if przed.is_empty() && czas(godzina) || agent && godzina.is_empty() {
        Some(false)
    } else {
        None
    }
}

/// „1 krok”, „5 kroków · 3:05”, „2 steps · 0:02”.
fn kroki(l: &str) -> bool {
    let (ile, czas) = l.split_once(" · ").unwrap_or((l, ""));
    czas.chars().all(|c| c.is_ascii_digit() || c == ':')
        && ile.split_once(' ').is_some_and(|(n, s)| {
            n.bytes().all(|b| b.is_ascii_digit()) && ["krok", "kroki", "kroków", "step", "steps"].contains(&s)
        })
}

/// Sąsiednie cytaty tego samego tekstu w jeden, z przestankowymi znakami i pustymi liniami między nimi i na brzegach.
fn scal(t: &str, cytaty: Vec<Cytat>) -> Vec<Cytat> {
    let bez_liter = |a: usize, b: usize| !t[a..b].contains(char::is_alphanumeric);
    let mut out: Vec<Cytat> = Vec::new();
    for mut c in cytaty {
        // znaki przed pierwszą literą linii (punktor, numer, cudzysłów) i za ostatnią należą do cytatu
        let linia = t[..c.gdzie.start].rfind('\n').map_or(0, |i| i + 1);
        let numer = numer_punktu(t[linia..].trim_start());
        let po_numerze = t.len() - t[linia..].trim_start().len() + numer;
        if bez_liter(linia, c.gdzie.start)
            || (numer > 0 && po_numerze <= c.gdzie.start && bez_liter(po_numerze, c.gdzie.start))
        {
            c.gdzie.start = linia;
        }
        let za = t[c.gdzie.end..].find(|z: char| z.is_alphanumeric() || z.is_whitespace());
        c.gdzie.end = za.map_or(t.len(), |i| c.gdzie.end + i);
        match out.last_mut() {
            Some(p)
                if p.gdzie.end >= c.gdzie.start
                    || (bez_liter(p.gdzie.end, c.gdzie.start)
                        && (p.kto == c.kto || c.kiedy == 0.0 || p.kiedy == 0.0)) =>
            {
                if p.kiedy == 0.0 {
                    (p.kto, p.kiedy) = (c.kto, c.kiedy);
                }
                p.gdzie.end = p.gdzie.end.max(c.gdzie.end);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Napisy tekstu dla agenta. Czytają je też `slowa_wlasciciela` i `tresc_cytatow`, więc zmiana dotyczy obu stron.
struct Napisy {
    twoja: &'static str,
    czyja: &'static str,
    rozmowa: &'static str,
    napisal: &'static str,
    dopisal: &'static str,
    bez_dopisku: &'static str,
}

const NAPISY: [Napisy; 2] = [
    Napisy {
        twoja: "> cytat Twojej wiadomości z ",
        czyja: "> cytat wiadomości, którą napisał ",
        rozmowa: "> cytat z wcześniejszej rozmowy:",
        napisal: "Właściciel napisał:",
        dopisal: "Właściciel dopisał:",
        bez_dopisku: "(właściciel wkleił to bez dopisku)",
    },
    Napisy {
        twoja: "> quote of your message from ",
        czyja: "> quote of a message written by ",
        rozmowa: "> quote from an earlier conversation:",
        napisal: "The owner wrote:",
        dopisal: "The owner added:",
        bez_dopisku: "(the owner pasted this without a comment)",
    },
];

/// Same słowa właściciela: wiadomość bez cytatów.
pub fn bez_cytatow(tekst: &str, cytaty: &[Cytat]) -> String {
    wlasne(tekst, cytaty)
        .map(|r| tekst[r].trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Kawałki między cytatami; bez liter i cyfr to resztki wklejki, nie słowa.
fn wlasne<'a>(tekst: &'a str, cytaty: &'a [Cytat]) -> impl Iterator<Item = Range<usize>> + 'a {
    let od = std::iter::once(0).chain(cytaty.iter().map(|c| c.gdzie.end));
    let do_ = cytaty.iter().map(|c| c.gdzie.start).chain([tekst.len()]);
    od.zip(do_)
        .map(|(a, b)| a..b)
        .filter(|r| tekst[r.clone()].contains(|c: char| c.is_alphanumeric() || c == '?' || c == '!'))
}

/// Wiadomość dla agenta `adresat`: wklejone kawałki jako cytaty z autorem i chwilą, a pod nimi słowa właściciela.
pub fn dla_agenta(
    tekst: &str,
    cytaty: &[Cytat],
    adresat: &str,
    angielski: bool,
    chwila: impl Fn(f64) -> String,
) -> String {
    let n = &NAPISY[usize::from(angielski)];
    let mut bloki: Vec<(usize, String)> = Vec::new();
    for c in cytaty {
        let naglowek = match &c.kto {
            Some(kto) if kto == adresat => format!("{}{}:", n.twoja, chwila(c.kiedy)),
            Some(kto) => format!("{}{kto}, {}:", n.czyja, chwila(c.kiedy)),
            None => n.rozmowa.to_owned(),
        };
        let tresc = tekst[c.gdzie.clone()]
            .trim()
            .lines()
            .map(|l| format!("\n> {}", l.trim_end()))
            .collect::<String>();
        bloki.push((c.gdzie.start, naglowek + &tresc));
    }
    let mut wlasne = wlasne(tekst, cytaty).peekable();
    if wlasne.peek().is_none() {
        bloki.push((tekst.len(), n.bez_dopisku.to_owned()));
    }
    for r in wlasne {
        let napis = if cytaty.first().is_some_and(|c| r.start < c.gdzie.start) {
            n.napisal
        } else {
            n.dopisal
        };
        // „>” na początku linii oznacza w tym układzie cytat
        let tresc = tekst[r.clone()].trim().replace("\n>", "\n >");
        let odstep = if tresc.starts_with('>') { " " } else { "" };
        bloki.push((r.start, format!("{napis}\n{odstep}{tresc}")));
    }
    bloki.sort_by_key(|(od, _)| *od);
    bloki.into_iter().map(|(_, b)| b).collect::<Vec<_>>().join("\n\n")
}

fn naglowek_cytatu(linia: &str) -> bool {
    linia.ends_with(':')
        && NAPISY
            .iter()
            .any(|n| linia.starts_with(n.twoja) || linia.starts_with(n.czyja) || linia == n.rozmowa)
}

/// Słowa właściciela z tekstu ułożonego przez `dla_agenta`; każdy inny tekst wraca bez zmian.
pub fn slowa_wlasciciela(tekst: &str) -> Cow<'_, str> {
    if !tekst.lines().any(naglowek_cytatu) {
        return Cow::Borrowed(tekst);
    }
    let napis = |l: &str| {
        NAPISY
            .iter()
            .any(|n| [n.napisal, n.dopisal, n.bez_dopisku].contains(&l))
    };
    let linie: Vec<&str> = tekst.lines().filter(|l| !l.starts_with('>') && !napis(l)).collect();
    let mut out = String::with_capacity(tekst.len());
    for l in linie {
        // puste linie po wyjętych cytatach nie rozdzielają słów właściciela
        if !l.is_empty() || (!out.is_empty() && !out.ends_with("\n\n")) {
            out.push_str(l);
            out.push('\n');
        }
    }
    Cow::Owned(out.trim().to_owned())
}

/// Tekst ułożony przez `dla_agenta` z cytatami przyciętymi łącznie do `limit` znaków. Nagłówki cytatów i słowa
/// właściciela zostają całe: długa wklejka nie może wypchnąć tego, co dopisał pod nią.
pub fn z_krotszymi_cytatami(tekst: &str, limit: usize) -> String {
    let mut zostalo = limit;
    let mut out: Vec<Cow<'_, str>> = Vec::new();
    for l in tekst.lines() {
        if !l.starts_with('>') || naglowek_cytatu(l) {
            out.push(Cow::Borrowed(l));
            continue;
        }
        let dlugosc = l.chars().count();
        if dlugosc <= zostalo {
            zostalo -= dlugosc;
            out.push(Cow::Borrowed(l));
        } else if zostalo > 0 {
            out.push(Cow::Owned(l.chars().take(zostalo).collect()));
            zostalo = 0;
        }
    }
    out.join("\n")
}

/// Treść cytatów z tekstu ułożonego przez `dla_agenta`: kontekst słów właściciela, pusta bez cytatów.
pub fn tresc_cytatow(tekst: &str) -> String {
    if !tekst.lines().any(naglowek_cytatu) {
        return String::new();
    }
    let linie = tekst
        .lines()
        .filter(|l| !naglowek_cytatu(l))
        .filter_map(|l| l.strip_prefix("> "));
    linie.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod testy {
    use super::*;

    const PL: &str = "**SEDNO:** znalazłem 11 nowych darmowych ofert, w tym 2 USD bez karty na Public AI i plan Munito z limitem 4 mln tokenów dziennie.\n\n## Co dalej\n1. Karta graficzna wraca do serwera jutro rano.\n2. [Raport](https://a.pl/r) czeka.";
    const EN: &str = "**Done:** the new bakery page is live, and every order form was tested on a phone.\n\n- Photos load twice as fast as before.\n- Kate still has to approve the prices.";

    // Punkt odniesienia z e883dbf3ed9f: rozwija każde przesunięcie, również nakładające się.
    fn trafienia_sprzed_zmiany(w: &[Znak], zrodla: &[Zrodlo], _: bool) -> Vec<Traf> {
        let mut ziarna: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut sito = vec![0_u64; 1 << 10];
        let bit = |h: u64| ((h >> 48) as usize & 0x3ff, 1_u64 << (h >> 58));
        for (i, h) in skroty(w).enumerate() {
            ziarna.entry(h).or_default().push(i);
            let (nr, b) = bit(h);
            sito[nr] |= b;
        }
        let mut out: Vec<Traf> = Vec::new();
        for (zrodlo, zr) in zrodla.iter().enumerate() {
            let t = &zr.tekst;
            let mut od = 0;
            for (z, h) in skroty(t).enumerate() {
                let (s, b) = bit(h);
                if z < od || sito[s] & b == 0 {
                    continue;
                }
                for &i in ziarna.get(&h).into_iter().flatten() {
                    let rowne = |(x, y): &(&Znak, &Znak)| x.litera() == y.litera();
                    let wstecz = w[..i].iter().rev().zip(t[..z].iter().rev()).take_while(rowne).count();
                    let (a, z) = (i - wstecz, z - wstecz);
                    let dl = w[a..].iter().zip(&t[z..]).take_while(rowne).count();
                    if dl >= ZIARNO {
                        out.push(Traf {
                            a,
                            b: a + dl,
                            zrodlo,
                            z,
                            caly: false,
                        });
                        od = od.max(z + dl - ZIARNO + 1);
                    }
                }
            }
        }
        out
    }

    #[derive(Debug, Default)]
    struct Pokrycie {
        dymki: usize,
        bez_agenta: usize,
        cale_wlasne: usize,
        bez_skrotu: usize,
        bez_agenta_z_czescia_wlasnego: usize,
        remis: usize,
        dluzsze: usize,
        krotsze: usize,
        czesc_agenta_z_calym_wlasnym: usize,
    }

    fn zgodne_z_wzorcem(tekst: &str, zrodla: &[Zrodlo], p: &mut Pokrycie) -> Vec<Cytat> {
        let nazwy = ["Operator".to_owned()];
        let wynik = rozpoznaj(tekst, zrodla, &nazwy);
        let wzorzec = rozpoznaj_z(tekst, zrodla, &nazwy, |w, zrodla, dymki| {
            // Liczymy na surowych trafieniach wzorca, zanim skrót usunie część z nich.
            let trafy = trafienia_sprzed_zmiany(w, zrodla, dymki);
            let agenta = |t: &Traf| zrodla[t.zrodlo].kto.is_some();
            let cale = |t: &Traf| t.a == 0 && t.b == w.len();
            let pasuje_agent = trafy.iter().any(agenta);
            let cale_wlasne = trafy.iter().any(|t| !agenta(t) && cale(t));
            if dymki {
                p.dymki += 1;
            } else if !pasuje_agent {
                p.bez_agenta += 1;
                p.bez_agenta_z_czescia_wlasnego += usize::from(!trafy.is_empty() && !cale_wlasne);
            } else if cale_wlasne {
                p.cale_wlasne += 1;
                p.czesc_agenta_z_calym_wlasnym += usize::from(!trafy.iter().any(|t| agenta(t) && cale(t)));
            } else {
                p.bez_skrotu += 1;
            }
            let wlasne = || trafy.iter().filter(|t| !agenta(t)).map(|t| &zrodla[t.zrodlo]);
            p.dluzsze += usize::from(wlasne().any(|z| z.tekst.len() > w.len()));
            p.krotsze += usize::from(wlasne().any(|z| z.tekst.len() < w.len()));
            p.remis += usize::from(
                trafy
                    .iter()
                    .filter(|t| agenta(t))
                    .any(|t| wlasne().any(|z| z.kiedy == zrodla[t.zrodlo].kiedy)),
            );
            trafy
        });
        assert_eq!(wynik, wzorzec, "{tekst:?} {zrodla:?}");
        wynik
    }

    #[test]
    fn powtorzenia_i_nakladajace_sie_cytaty_zgodne_z_wzorcem() {
        let mut p = Pokrycie::default();
        let mut stan = 0x324_u32;
        let mut los = |n: usize| {
            stan = stan.wrapping_mul(1664525).wrapping_add(1013904223);
            (stan >> 8) as usize % n
        };
        for i in 0..600 {
            let alfabet = &['a', 'b', 'c'][..1 + los(3)];
            let mut fragment = || {
                let mut s = String::new();
                for _ in 0..(5 + los(6)) {
                    for _ in 0..(2 + los(6)) {
                        s.push(alfabet[los(alfabet.len())]);
                    }
                    s.push(' ');
                }
                s
            };
            let (a, b, c) = (fragment(), fragment(), fragment());
            let lacznik = ["\n", " ", ". ", ""][los(4)];
            let mut tekst = format!("{a}{b}{lacznik}{a}{b}");
            if i % 3 == 0 {
                tekst.push_str(&c);
            }
            if i % 5 == 0 {
                tekst.insert_str(0, "Operator, 10:30\n");
            }
            let wlasne = if i % 2 == 0 { tekst.clone() } else { format!("{b}{a}") };
            let zrodla = [
                Zrodlo::nowe(None, 1.0, &wlasne),
                Zrodlo::nowe(Some("Operator".into()), 2.0, &format!("{a}{b}{lacznik}{a}{c}")),
                Zrodlo::nowe(None, 3.0, &tekst),
                Zrodlo::nowe(Some("Web".into()), 4.0, &format!("{b}{a}{b}")),
            ];
            zgodne_z_wzorcem(&tekst, &zrodla, &mut p);

            // Druga historia dla tej samej wiadomości. Litery spoza alfabetu oddzielają
            // częściowe dopasowania, również gdy generator wylosował tylko jedną literę.
            let czesc = format!("{a}{b}");
            let agent = if i % 3 == 0 {
                czesc.replace(['a', 'b', 'c'], "x")
            } else {
                format!("{czesc}x")
            };
            let dawne = if i % 3 == 1 {
                format!("{tekst}y{c}")
            } else {
                format!("{czesc}y{c}")
            };
            let zrodla = [
                Zrodlo::nowe(None, 2.0, &czesc),
                Zrodlo::nowe(Some("Operator".into()), 2.0, &agent),
                Zrodlo::nowe(None, 2.0, &dawne),
                Zrodlo::nowe(Some("Web".into()), 3.0, &format!("z{agent}")),
            ];
            zgodne_z_wzorcem(&tekst, &zrodla, &mut p);
        }
        eprintln!("{p:?}");
        assert_eq!(p.dymki + p.bez_agenta + p.cale_wlasne + p.bez_skrotu, 1200);
        for ile in [
            p.dymki,
            p.bez_agenta,
            p.cale_wlasne,
            p.bez_skrotu,
            p.bez_agenta_z_czescia_wlasnego,
            p.remis,
            p.dluzsze,
            p.krotsze,
            p.czesc_agenta_z_calym_wlasnym,
        ] {
            assert!(ile >= 50, "{p:?}");
        }
    }

    #[test]
    fn ponowna_wysylka_nie_rozwija_kazdego_przesuniecia() {
        for wzor in ["xxx ", "xxxx"] {
            let mut tekst = wzor.repeat(12_500);
            tekst.replace_range(49_999.., "q");
            let w: Vec<_> = znaki(&tekst).map(|(z, _)| z).collect();
            let zrodla = [
                Zrodlo::nowe(None, 1.0, &tekst),
                Zrodlo::nowe(Some("Web".into()), 2.0, "xxxxxxxxxxxxxxxq"),
            ];
            // Bez pasującego agenta nie ma czego odrzucać. Gdy pasuje ostatnie okno,
            // wystarczy jedno rozwinięcie tekstu właściciela i jedno okna agenta.
            assert!(trafienia(&w, &zrodla[..1], false).is_empty());
            let trafy = trafienia(&w, &zrodla, false);
            assert_eq!(trafy.len(), 2);
            assert!(trafy.iter().any(|t| t.zrodlo == 0 && t.a == 0 && t.b == w.len()));
        }
    }

    #[test]
    fn podwojnie_wklejony_wiersz_o_wspolnym_poczatku() {
        let wiersz = "Zamówienie ze sklepu internetowego numer 101 czeka na wpłatę od klientki z Poznania, która prosi o fakturę.";
        let drugi = "Zamówienie ze sklepu internetowego numer 102 jest spakowane i jedzie do Krakowa.";
        let zrodla = [Zrodlo::nowe(
            Some("Operator".into()),
            1.0,
            &format!("{wiersz}\n{drugi}"),
        )];
        let tekst = format!("{wiersz}\n{wiersz}");
        let wynik = zgodne_z_wzorcem(&tekst, &zrodla, &mut Pokrycie::default());
        assert_eq!(bez_cytatow(&tekst, &wynik), "");
    }

    fn zrodla() -> Vec<Zrodlo> {
        vec![
            Zrodlo::nowe(
                None,
                1.0,
                "wrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś",
            ),
            Zrodlo::nowe(Some("Jarvo".into()), 2.0, PL),
            Zrodlo::nowe(Some("Operator".into()), 3.0, EN),
            Zrodlo::nowe(
                Some("Operator".into()),
                4.0,
                "Napisałeś: wrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś. Zrobione.",
            ),
        ]
    }

    fn podzial(w: &str) -> (Vec<(Option<String>, String)>, String) {
        let c = rozpoznaj(w, &zrodla(), &["Jarvo".into(), "Operator".into()]);
        (
            c.iter()
                .map(|c| (c.kto.clone(), w[c.gdzie.clone()].to_owned()))
                .collect(),
            bez_cytatow(w, &c),
        )
    }

    #[test]
    fn wklejka_bez_formatowania_i_dopisek_w_tej_samej_linii() {
        let cytat = "SEDNO: znalazłem 11 nowych darmowych ofert, w tym 2 USD bez karty na Public AI i plan Munito z limitem 4 mln tokenów dziennie.";
        let (c, w) = podzial(&format!("{cytat} jak coś jest darmowe to bierzemy od razu ok ?"));
        assert_eq!(
            (c, w.as_str()),
            (
                vec![(Some("Jarvo".into()), cytat.into())],
                "jak coś jest darmowe to bierzemy od razu ok ?"
            )
        );
        let (c, w) =
            podzial("Done: the new bakery page is live, and every order form was tested on a phone. great, ship it");
        assert_eq!(
            (c.len(), c[0].0.as_deref(), w.as_str()),
            (1, Some("Operator"), "great, ship it")
        );
    }

    #[test]
    fn krotkie_linie_lista_bez_numerow_i_zamieniona_karta() {
        let w = "tak\n\nCo dalej\n\nZadanie graficzna wraca do serwera jutro rano.\n\nRaport czeka.\nsuper dzialamy";
        let (c, wlasne) = podzial(w);
        assert_eq!((c.len(), wlasne.as_str()), (1, "tak\nsuper dzialamy"));
        let w = "- Photos load twice as fast as before. nice\n- Kate still has to approve the prices. I will ask her";
        assert_eq!(podzial(w).1, "nice\nI will ask her");
    }

    #[test]
    fn slowa_wlasciciela_zostaja_jego() {
        for w in [
            "wrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś",
            "nowych darmowych ofert szukaj dalej, ok",
            "sprawdź czy znalazłem 11 nowych darmowych ofert, w tym te bez karty, i daj znać",
            "tak",
            "https://a.pl/r?dlugi=adres&ktory=padl&u=obu&stron=tak",
        ] {
            assert_eq!(podzial(w), (vec![], w.to_owned()));
        }
        // dopisek zaczyna się tym samym słowem, co dalszy ciąg wiadomości agenta
        let (_, w) = podzial("Photos load twice as fast as before. Kate knows about it already");
        assert_eq!(w, "Kate knows about it already");
    }

    #[test]
    fn sama_wklejka_slow_adresata_to_wybor_a_cudza_zostaje_cytatem() {
        let nazwy = ["Jarvo".to_owned(), "Operator".to_owned()];
        for w in [
            "Photos load twice as fast as before.",
            "2. Photos load twice as fast as before.",
        ] {
            let cytaty = || rozpoznaj(w, &zrodla(), &nazwy);
            assert_eq!(cytaty().len(), 1, "{w}");
            assert!(bez_wyboru(w, cytaty(), Some("Operator")).is_empty(), "{w}");
            // ta sama wklejka wysłana do innego agenta albo bez znanego adresata to dalej cudze słowa
            assert_eq!(bez_wyboru(w, cytaty(), Some("Jarvo")).len(), 1, "{w}");
            assert_eq!(bez_wyboru(w, cytaty(), None).len(), 1, "{w}");
        }
        let z_dopiskiem = "Photos load twice as fast as before. super";
        let cytaty = rozpoznaj(z_dopiskiem, &zrodla(), &nazwy);
        assert_eq!(bez_wyboru(z_dopiskiem, cytaty, Some("Operator")).len(), 1);
    }

    #[test]
    fn dopisek_miedzy_dwoma_skopiowanymi_dymkami_to_slowa_wlasciciela() {
        let w = "Operator, 16:40\n3 kroki · 0:12\nDone: the new bakery page is live, and every order form was tested on a phone.\ntu się zgadzam, cena 99 zł zostaje na stałe\nJarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\na tu zamykamy o 14";
        assert_eq!(
            podzial(w).1,
            "tu się zgadzam, cena 99 zł zostaje na stałe\na tu zamykamy o 14"
        );
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nagreed, the price stays at 99 for good\nJarvo, 16:45\nPhotos load twice as fast as before.\nand here we close at two";
        assert_eq!(
            podzial(w).1,
            "agreed, the price stays at 99 for good\nand here we close at two"
        );
        // dłuższy nierozpoznany kawałek w dymku (wynik narzędzia, cytowana strona) zostaje cytatem
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nwynik narzędzia linia pierwsza z trzech\nwynik narzędzia linia druga z trzech\nwynik narzędzia linia trzecia z trzech\nJarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\nco wy na to";
        assert_eq!(podzial(w).1, "co wy na to");
        // dopisek zaczynający się od krótkiego słowa, które kiedyś padło w rozmowie („tak”), zostaje słowami właściciela
        let mut zr = zrodla();
        zr.push(Zrodlo::nowe(None, 5.0, "tak"));
        let nazwy = ["Jarvo".to_owned(), "Operator".to_owned()];
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\ntak, cena 99 zł zostaje na stałe\nJarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\nco wy na to";
        assert_eq!(
            bez_cytatow(w, &rozpoznaj(w, &zr, &nazwy)),
            "tak, cena 99 zł zostaje na stałe\nco wy na to"
        );
        // dłuższy początek, który właściciel sam kiedyś napisał, też zostaje w jego nowym poleceniu
        zr.push(Zrodlo::nowe(None, 6.0, "wyślij to do Anny"));
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nwyślij to do Anny, ale bez ceny\nJarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\nco wy na to";
        assert_eq!(
            bez_cytatow(w, &rozpoznaj(w, &zr, &nazwy)),
            "wyślij to do Anny, ale bez ceny\nco wy na to"
        );
        // tak samo nierozpoznana linia, po której nie ma następnego dymka, tylko dalsza treść tego samego
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nfragment cytowanej strony bez źródła\nPhotos load twice as fast as before.\nJarvo, 16:45\nKarta graficzna wraca do serwera jutro rano.\nco wy na to";
        assert_eq!(podzial(w).1, "co wy na to");
    }

    #[test]
    fn skopiowane_dymki_to_kontekst() {
        let w = "Ty, 16:3216:32\nwrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś\nOperator, 16:40\nOperator\n16:40\n\n3 kroki · 0:12\nDone: the new bakery page is live, and every order form was tested on a phone.\nco on gada";
        let (c, wlasne) = podzial(w);
        assert!(!c.is_empty());
        assert_eq!(wlasne, "co on gada");
    }

    #[test]
    fn dluga_wklejka_skraca_sie_a_slowa_wlasciciela_zostaja() {
        let raport: String = (0..200)
            .map(|i| format!("> Linia raportu numer {i} z wynikiem pomiaru.\n"))
            .collect();
        let tekst = format!(
            "> cytat wiadomości, którą napisał Operator, 09:15:\n{raport}\nWłaściciel dopisał:\nbierzemy wariant drugi, start w poniedziałek"
        );
        let krotki = z_krotszymi_cytatami(&tekst, 300);
        assert!(krotki.chars().count() < 600, "{}", krotki.chars().count());
        assert_eq!(
            slowa_wlasciciela(&krotki),
            "bierzemy wariant drugi, start w poniedziałek"
        );
        assert!(tresc_cytatow(&krotki).starts_with("Linia raportu numer 0"));
        assert_eq!(
            z_krotszymi_cytatami("zwykła wiadomość\n> z własnym znakiem", 5),
            "zwykła wiadomość\n> z w"
        );
    }

    #[test]
    fn tekst_dla_agenta_wraca_do_slow_wlasciciela() {
        let w = "dwie rzeczy\nPhotos load twice as fast as before. super\n> a to moje\nKate still has to approve the prices. ok";
        let c = rozpoznaj(w, &zrodla(), &[]);
        for (angielski, adresat, naglowek) in [
            (false, "Operator", "> cytat Twojej wiadomości z 09:15:\n> Photos load"),
            (
                false,
                "Jarvo",
                "> cytat wiadomości, którą napisał Operator, 09:15:\n> Photos load",
            ),
            (true, "Operator", "> quote of your message from 09:15:\n> Photos load"),
        ] {
            let t = dla_agenta(w, &c, adresat, angielski, |_| "09:15".into());
            assert!(t.contains(naglowek), "{t}");
            assert_eq!(
                slowa_wlasciciela(&t).replace("\n\n", "\n"),
                "dwie rzeczy\nsuper\n > a to moje\nok"
            );
            assert!(tresc_cytatow(&t).contains("approve the prices"));
        }
        assert_eq!(slowa_wlasciciela("> zwykły cytat\nmoje"), "> zwykły cytat\nmoje");
    }

    #[test]
    fn sama_godzina_lub_agent_pod_zdaniem_wlasciciela_nie_rozciaga_cytatu() {
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nprześlij fakturę Kowalskiemu najpóźniej o\n14:30";
        assert_eq!(podzial(w).1, "prześlij fakturę Kowalskiemu najpóźniej o\n14:30");

        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nzapytaj o cenę\nOperator";
        assert_eq!(podzial(w).1, "zapytaj o cenę\nOperator");

        // Dymek zakończony samą godziną pod rozpoznanym cytatem nadal jest w całości cytatem.
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\n16:40\nco o tym sądzisz";
        assert_eq!(podzial(w).1, "co o tym sądzisz");

        // Sama nazwa agenta albo godzina przed zdaniem właściciela nie otwiera zakresu cytatu.
        let w = "Operator\nprześlij fakturę Kowalskiemu\nOperator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.";
        assert_eq!(podzial(w).1, "Operator\nprześlij fakturę Kowalskiemu");

        let w = "14:30\nprześlij fakturę Kowalskiemu\nOperator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.";
        assert_eq!(podzial(w).1, "14:30\nprześlij fakturę Kowalskiemu");

        // `, 14:30` nie jest nagłówkiem dymka.
        let w = "wrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś\n, 14:30";
        assert_eq!(podzial(w).1, w);

        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone.\nwrzuć proszę tort bezowy z malinami na stronę główną sklepu jeszcze dziś\n, 14:30";
        assert_eq!(podzial(w).1, ", 14:30");

        // Dopisek właściciela na końcu linii z cytatem odcina kolejną linię z samą godziną.
        let w = "Operator, 16:40\nDone: the new bakery page is live, and every order form was tested on a phone. prześlij fakturę najpóźniej o\n14:30";
        assert_eq!(podzial(w).1, "prześlij fakturę najpóźniej o\n14:30");
    }

    #[test]
    fn sasiad_z_dopiskiem_wlasciciela_nie_przenosi_cytatu_na_kolejna_linie() {
        let z = vec![Zrodlo::nowe(
            Some("Jarvo".into()),
            1.0,
            "Pierwsza bardzo długa linia raportu o sprzedaży za cały poprzedni kwartał.\nRaport gotowy",
        )];
        let w = "Pierwsza bardzo długa linia raportu o sprzedaży za cały poprzedni kwartał. moje dopiski tutaj\nRaport gotowy wysłałem do księgowości";
        let c = rozpoznaj(w, &z, &["Jarvo".into()]);
        assert_eq!(
            bez_cytatow(w, &c),
            "moje dopiski tutaj\nRaport gotowy wysłałem do księgowości"
        );
        // `pod`: dopisek właściciela na początku kolejnej linii przed cytatem
        let w = "Raport gotowy\nmoje słowa wcześniej Pierwsza bardzo długa linia raportu o sprzedaży za cały poprzedni kwartał.";
        let c = rozpoznaj(w, &z, &["Jarvo".into()]);
        assert_eq!(bez_cytatow(w, &c), "Raport gotowy\nmoje słowa wcześniej");
    }
}
