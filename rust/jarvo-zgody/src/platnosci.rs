//! Płatność i zakup narzędziem bez własnej bramki: obca wtyczka MCP albo nowe narzędzie Hermesa.
//! Rozpoznanie bez modelu: słowa nazwy i czynności, argumenty (kwota, odbiorca, karta, adres API), a gdy one
//! nie rozstrzygają, opis narzędzia z rejestru Hermesa. Prośba idzie tą samą drogą co potwierdzenie telefonu.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::decyzje::USUN_KONTO;
use crate::powloka::PLATNOSC;
use crate::sciezki::poczatek;
use crate::urzadzenia::{Czynnosc, bez_wlasciciela, platnosc_na_polecenie, prosba_jednorazowa};

/// Pierwsze słowo odczytu albo obliczenia: takie wywołanie niczego nie kupuje.
const ODCZYT: &str = "\
    get list search find read fetch show view check describe count export download preview quote estimate \
    calculate compute convert compare lookup query retrieve verify validate track watch monitor browse simulate \
    explain summarize status history is has can pobierz pokaz lista wylistuj szukaj wyszukaj znajdz sprawdz \
    odczytaj czytaj historia podglad wycen oblicz policz przelicz porownaj sledz zweryfikuj wyswietl podaj";
/// Ostatnie słowo odczytu: `payment_history`, `order_status`, `zamowienia_lista`.
const ODCZYT_KONIEC: &str = "\
    status history historia list lista info detail details szczegoly method methods metody preview podglad quote \
    wycena price prices cena ceny report raport summary count schema search get read";
/// Zmiany bez wydawania pieniędzy.
const NIE_PLACI: &str = "\
    cancel anuluj delete usun remove update zmien edit edytuj add dodaj remind przypomnij archive archiwizuj tag \
    label save zapisz log record zaloguj import importuj sync draft close zamknij reject odrzuc void analyze \
    analizuj set ustaw generate wygeneruj wystaw print drukuj parse";
const CZASOWNIKI: &str = "\
    pay buy purchase donate topup bid spend remit zaplac placic oplac kup kupic kupuj kupuje wykup przelej \
    doladuj zamow zamowic zamawiam subskrybuj wplac wyplac obciaz licytuj";
/// Znaczą płatność, chyba że wywołanie mówi o gicie, baterii albo pliku.
const DWUZNACZNE: &str = "checkout charge";
const INNE_ZNACZENIE: &str = "git branch ref commit repo repository worktree battery bateria device file";
const INNE_KLUCZE: &str = "git branch commit repo repository worktree battery bateria";
const RZECZOWNIKI: &str = "\
    payment payout refund order platnosc platnosci przelew przelewy przelewu zakup zakupy zakupu zamowienie \
    zamowienia oplata oplate oplaty";
/// Znaczą wydatek tylko przy pieniądzach: `transfer_file` i `start_transaction` to nie płatność.
const RZECZOWNIKI_SLABE: &str = "\
    transfer transaction transakcja transakcje subscribe subscription subskrypcja subskrypcje tip";
const DZIALANIA: &str = "\
    create place submit make new confirm send start execute capture finalize complete approve authorize process \
    schedule post do initiate upgrade renew zloz utworz stworz nowe nowy nowa potwierdz wykonaj zrob wyslij zlec \
    finalizuj zatwierdz zrealizuj zaplanuj odnow";
/// Co się zamawia: samo `order` z takim polem to zakup, a `orders` ze stroną wyników to lista.
const KLUCZE_TOWARU: &str = "item items product produkt sku cart koszyk quantity ilosc";
/// `order_pizza` to zakup, a te słowa po `order` tylko nazywają zamówienie albo kolejność.
const PO_ORDER: &str = "by book id number line entry tracking";
/// Pismo o płatności, a nie płatność.
const PISMA: &str = "reminder przypomnienie notification powiadomienie receipt paragon";
const SRODKI: &str = "fund funds credit credits money srodki pieniadze kredyty";
const KLUCZE_PIENIEDZY: &str = "iban currency waluta price cena card karta cvv cvc payment platnosc bank";
const KLUCZE_KWOTY: &str = "amount kwota total suma price cena cost koszt";
const KLUCZE_CENY: &str = "price cena unit jednostkowa jednostkowy";
const KLUCZE_SUMY: &str = "total subtotal suma razem sum line";
const POLA_KWOTY: [&str; 4] = ["value", "amount", "total", "kwota"];
const KLUCZE_WALUTY_I_METODY: &str = "currency waluta payment platnosc platnosci card karta";
const KLUCZE_KONTA: &str = "iban account konto wallet";
const KLUCZE_ODBIORCY: &str = "\
    komu odbiorca recipient payee beneficiary merchant seller sprzedawca vendor sklep shop store to do dla iban \
    account konto destination address adres wallet domain customer client klient";
const KLUCZE_TYTULU: &str = "tytul title item items product produkt sku plan description opis";
const KLUCZE_CZYNNOSCI: &str = "action akcja operation operacja op command polecenie";
const KLUCZE_ADRESU: &str = "url uri path endpoint";
const KLUCZE_NARZEDZIA: &str = "tool tool_name toolName narzedzie function";
const KLUCZE_ARGUMENTOW: &str = "arguments args params parameters input argumenty";
const KLUCZE_PRZEKAZU: &str = "body payload data request params parameters arguments args";
const SLOWA_KARTY: &str = "card karta karty cardnumber pan cvv cvc";
const KLIKNIECIA: &str = "click tap press kliknij nacisnij dotknij";
const WALUTY: &[(&str, &str)] = &[
    ("zl", "zł"),
    ("pln", "PLN"),
    ("eur", "EUR"),
    ("euro", "EUR"),
    ("usd", "USD"),
    ("gbp", "GBP"),
    ("chf", "CHF"),
    ("cent", "(w centach)"),
    ("cents", "(w centach)"),
    ("centy", "(w centach)"),
    ("centow", "(w centach)"),
    ("centach", "(w centach)"),
    ("grosz", "(w groszach)"),
    ("grosze", "(w groszach)"),
    ("groszy", "(w groszach)"),
    ("groszach", "(w groszach)"),
];
const GLEBOKOSC: usize = 4;

/// Opis (małe litery, bez polskich znaków), którego zdanie zaczyna się od wydania pieniędzy.
static OPIS_PLACI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\W*(?:this tool |to narzedzie |narzedzie |use (?:this )?to |sluzy do )?(?:pays?|charges?|buys?|purchases?|donates?|checks? out|tops? up|places? (?:an? |the |your )?(?:\w+ )?orders?|submits? (?:an? |the |your )?(?:\w+ )?(?:orders?|payments?)|sends? (?:\w+ )?(?:money|funds|payments?)|transfers? (?:\w+ )?(?:money|funds)|makes? (?:an? |the )?(?:\w+ )?(?:payment|purchase)|completes? (?:an? |the |your )?(?:\w+ )?(?:purchase|checkout|order|payment)|placi|zaplac|zaplacenia|oplaca|kupuje|kup|kupowania|zamawia|zamow|sklada zamowieni[ea]|wykonuje (?:przelew|platnosc)|wysyla (?:przelew|pieniadze)|zleca przelew|przelewa|obciaza|doladowuje|finalizuje (?:zakup|zamowienie|platnosc))\b",
    )
    .expect("wzór opisu płatności")
});
static OPIS_OBCIAZA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\bcharges? (?:the |your |an? )(?:\w+ ){0,3}(?:card|account|wallet)\b|\bobciaza (?:\w+ ){0,2}(?:karte|konto)\b|\bspends? real money\b|\bprawdziwe pieniadze\b",
    )
    .expect("wzór obciążenia w opisie")
});
static OPIS_BEZPLATNY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:(?:not|never|doesn't|does not|won't|will not|don't|do not|cannot|can't|nie) (?:(?:actually|automatically|yet|automatycznie|jeszcze) )?(?:charg(?:e|es|ing)|pay(?:s|ing)?|buy(?:s|ing)?|purchas(?:e|es|ing)|spend(?:s|ing)?|bill(?:s|ing)?|plac\w*|oplac\w*|kup\w*|obciaz\w*|zamaw\w*|pobier\w* (?:zadnych )?(?:oplat\w*|pieniedzy|srodkow))|without (?:charging|paying|buying|purchasing|spending|billing)|bez (?:obciazania|placenia|oplacania|kupowania|zamawiania|pobierania oplat))\b",
    )
    .expect("wzór zaprzeczenia w opisie")
});
static OPIS_O_PIENIADZACH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:money|funds?|pay|pays|paid|payments?|purchases?|buys?|bank|currency|prices?|cards?|cart|billing|przelew\w*|pieni\w+|plat\w+|zakup\w*|kart[aey]|koszyk\w*|cen[aey])\b",
    )
    .expect("wzór pieniędzy w opisie")
});
static OPIS_INNE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:git|branch(?:es)?|commit|repo|repository|worktree|battery|bateria|device|file)\b")
        .expect("wzór innego znaczenia w opisie")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ocena {
    Odczyt,
    Placi,
    NiePlaci,
    Nieznane,
}

fn bez_ogonkow(c: char) -> char {
    match c {
        'ą' => 'a',
        'ć' => 'c',
        'ę' => 'e',
        'ł' => 'l',
        'ń' => 'n',
        'ó' => 'o',
        'ś' => 's',
        'ź' | 'ż' => 'z',
        _ => c,
    }
}

fn uproszczony(tekst: &str) -> String {
    tekst.chars().flat_map(char::to_lowercase).map(bez_ogonkow).collect()
}

/// Słowa nazwy: `placeOrder`, `place_order` i `place-order` dają to samo.
fn slowa(tekst: &str) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    let mut slowo = String::new();
    let mut po_malej = false;
    for c in tekst.chars() {
        if (!c.is_alphanumeric() || (c.is_uppercase() && po_malej)) && !slowo.is_empty() {
            wynik.push(std::mem::take(&mut slowo));
        }
        if c.is_alphanumeric() {
            slowo.extend(c.to_lowercase().map(bez_ogonkow));
        }
        po_malej = c.is_lowercase();
    }
    if !slowo.is_empty() {
        wynik.push(slowo);
    }
    for (a, b) in [("check", "out"), ("top", "up")] {
        if let Some(i) = wynik.windows(2).position(|p| p[0] == a && p[1] == b) {
            wynik[i].push_str(b);
            wynik.remove(i + 1);
        }
    }
    wynik
}

/// Listy słów to napisy ze spacjami.
fn jest(lista: &str, slowo: &str) -> bool {
    lista.split(' ').any(|w| w == slowo)
}

fn jest_rzeczownik(lista: &str, slowo: &str) -> bool {
    jest(lista, slowo) || slowo.strip_suffix('s').is_some_and(|s| jest(lista, s))
}

fn ktores(lista: &str, s: &[String]) -> bool {
    s.iter().any(|w| jest(lista, w))
}

fn ktorys_rzeczownik(lista: &str, s: &[String]) -> bool {
    s.iter().any(|w| jest_rzeczownik(lista, w))
}

/// Obiekty argumentów w głąb, z ograniczeniem głębokości.
fn kazdy_obiekt<'a>(args: &'a Value, glebokosc: usize, f: &mut dyn FnMut(usize, &'a Map<String, Value>)) {
    match args {
        Value::Object(mapa) => {
            f(glebokosc, mapa);
            if glebokosc < GLEBOKOSC {
                mapa.values().for_each(|v| kazdy_obiekt(v, glebokosc + 1, f));
            }
        }
        Value::Array(lista) if glebokosc < GLEBOKOSC => {
            lista.iter().for_each(|v| kazdy_obiekt(v, glebokosc + 1, f));
        }
        _ => {}
    }
}

/// Klucze i wartości argumentów w głąb.
fn kazde_pole<'a>(args: &'a Value, f: &mut dyn FnMut(usize, &'a str, &'a Value)) {
    kazdy_obiekt(args, 0, &mut |g, mapa| mapa.iter().for_each(|(k, v)| f(g, k, v)));
}

/// Pierwsze pole, którego klucz ma słowo z listy; główny poziom ma pierwszeństwo przed zagnieżdżonym.
fn pole<'a>(args: &'a Value, lista: &str, dobre: impl Fn(&Value) -> bool) -> Option<(&'a str, &'a Value)> {
    let mut najlepsze: Option<(usize, usize, &'a str, &'a Value)> = None;
    kazde_pole(args, &mut |g, k, v| {
        let w = slowa(k);
        if let Some(i) = lista.split(' ').position(|x| w.iter().any(|s| s == x))
            && najlepsze.is_none_or(|(jg, ji, _, _)| (g, i) < (jg, ji))
            && dobre(v)
        {
            najlepsze = Some((g, i, k, v));
        }
    });
    najlepsze.map(|(_, _, k, v)| (k, v))
}

fn krotki_tekst(v: &Value) -> Option<String> {
    let t = match v {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!t.is_empty()).then_some(t)
}

/// Kwota jako tekst, także z obiektu `{"value": "15.00", "currency": "USD"}` (PayPal, Adyen, Mollie).
fn tekst_kwoty(v: &Value) -> Option<String> {
    match v.as_object() {
        Some(m) => POLA_KWOTY.iter().filter_map(|k| m.get(*k)).find_map(krotki_tekst),
        None => krotki_tekst(v),
    }
}

fn pole_kwoty(args: &Value) -> Option<(&str, &Value)> {
    pole(args, KLUCZE_KWOTY, |v| {
        tekst_kwoty(v).is_some_and(|t| t.chars().count() <= 40 && t.chars().any(|c| c.is_ascii_digit()))
    })
}

/// Wartość do porównania kwot; `None`, gdy zapisu nie da się odczytać na pewno (`10,000`, `10k`).
fn liczba_kwoty(tekst: &str) -> Option<f64> {
    // słowo inne niż waluta może mnożyć albo dzielić kwotę: „10k”, „1,5 mln”, „5000 groszy”
    if uproszczony(tekst)
        .split(|c: char| !c.is_alphabetic())
        .any(|w| !w.is_empty() && !WALUTY.iter().any(|(s, z)| *s == w && !z.starts_with('(')))
    {
        return None;
    }
    let czyste: String = tekst
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == ',')
        .collect();
    if czyste.is_empty() {
        return None;
    }
    let norm = match (czyste.rfind('.'), czyste.rfind(',')) {
        (Some(p), Some(k)) if k > p => czyste.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => czyste.replace(',', ""),
        (p, k) => match p.or(k) {
            Some(_) if czyste.matches(['.', ',']).count() > 1 => czyste.replace(['.', ','], ""),
            // jeden separator i trzy cyfry: tysiące albo ułamek
            Some(i) if czyste.len() - i == 4 => return None,
            _ => czyste.replace(',', "."),
        },
    };
    norm.parse::<f64>().ok().filter(|x| x.is_finite())
}

/// Ta sama waluta zapisana różnie („50 zł”, „50 PLN”) daje ten sam kod; pusty, gdy jej nie podano.
fn kod_waluty(tekst: &str) -> String {
    let kod: String = uproszczony(tekst)
        .chars()
        .filter(|c| c.is_alphabetic() || "$€£".contains(*c))
        .collect();
    let znany = match kod.as_str() {
        "zl" => "pln",
        "euro" | "€" => "eur",
        "$" => "usd",
        "£" => "gbp",
        _ => return kod,
    };
    znany.to_owned()
}

fn waluta_z_mapy(mapa: &Map<String, Value>) -> Option<String> {
    ["currency_code", "currency", "waluta"]
        .into_iter()
        .find_map(|k| mapa.get(k))
        .filter(|v| v.is_string())
        .and_then(krotki_tekst)
}

struct Kwota {
    glebokosc: usize,
    pozycja: bool,
    rozbieznosc: bool,
    ilosc: Option<f64>,
    tekst: String,
    wartosc: f64,
    waluta: String,
}

/// Tekst kwoty z walutą, jej wartość i kod waluty; `waluta` to waluta z obiektu kwoty albo najbliższego nad nim.
fn sformatuj_kwote(klucz: &str, v: &Value, waluta: Option<&str>, root: &Value) -> Option<(String, f64, String)> {
    let liczba = krotki_tekst(v)?;
    if liczba.chars().count() > 40 || !liczba.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    // nieodczytana idzie na czoło dosłownie i nie chowa pozostałych
    let wartosc = liczba_kwoty(&liczba).unwrap_or(f64::INFINITY);
    if liczba.chars().any(|c| c.is_alphabetic() || "$€£".contains(c)) {
        let kod = kod_waluty(&liczba);
        return Some((liczba, wartosc, kod));
    }
    let w = slowa(klucz);
    let z_klucza = |jednostka: bool| {
        let mut znane = WALUTY.iter().filter(|(_, z)| z.starts_with('(') == jednostka);
        znane.find(|(s, _)| w.iter().any(|x| x == s)).map(|(_, z)| *z)
    };
    // `price_eur` mówi więcej niż wspólne pole waluty, a `amount_cents` mówi tylko o jednostce
    let waluta = z_klucza(false)
        .or(waluta)
        .map(str::to_owned)
        .or_else(|| pole(root, "currency waluta", Value::is_string).and_then(|(_, v)| krotki_tekst(v)))
        .unwrap_or_default();
    let mut tekst = poczatek(format!("{liczba} {waluta}").trim_end(), 40);
    let Some(jednostka) = z_klucza(true) else {
        return Some((tekst, wartosc, kod_waluty(&waluta)));
    };
    // 5000 centów to 50 dolarów: jednostka stoi w prośbie, a porównania i sumy liczą pełną walutę
    let _ = write!(tekst, " {jednostka}");
    Some((tekst, wartosc / 100.0, kod_waluty(&waluta)))
}

fn json_obiekt_lub_tablica(v: &Value) -> Option<Value> {
    let s = v.as_str()?.trim();
    if !(s.starts_with('{') || s.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<Value>(s)
        .ok()
        .filter(|x| x.is_object() || x.is_array())
}

/// Pole, którego tekst JSON jest częścią wywołania; treść pliku czy wiadomości nią nie jest.
fn pole_przekazu(klucz: &str) -> bool {
    jest(KLUCZE_ARGUMENTOW, klucz) || jest(KLUCZE_PRZEKAZU, klucz)
}

/// Obiekty i listy zapisane tekstem JSON w polach przekazu, na każdej głębokości.
fn przekazy_z_tekstu(args: &Value) -> Vec<Value> {
    let mut wynik = Vec::new();
    kazde_pole(args, &mut |_, k, v| {
        if pole_przekazu(k) {
            wynik.extend(json_obiekt_lub_tablica(v));
        }
    });
    wynik
}

fn pole_ilosci(mapa: &Map<String, Value>) -> Option<&Value> {
    ["quantity", "ilosc", "ilość"].iter().find_map(|k| mapa.get(*k))
}

/// Mnożnik ceny jednostkowej z tej samej pozycji. Nie mnożymy sumy całego koszyka.
fn ilosc_pozycji(ilosc: Option<&Value>, tekst: &mut String, wartosc: &mut f64) -> Option<f64> {
    let v = ilosc?;
    let q = krotki_tekst(v).unwrap_or_else(|| "?".to_owned());
    let liczba = v.as_f64().or_else(|| {
        q.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
            .then(|| liczba_kwoty(&q))?
    });
    if let Some(n) = liczba.filter(|n| n.is_finite() && *n > 0.0) {
        return Some(n);
    }
    // Zapis niejednoznaczny: pokazujemy go dosłownie, nie zgadujemy wyniku.
    *tekst = format!("{} × {tekst}", poczatek(&q, 20));
    *wartosc = f64::INFINITY;
    Some(1.0)
}

/// `ilosc`: ilość pozycji, która trzyma cenę w obiekcie niżej (`{"price_data": {"unit_amount": 10}, "quantity": 2}`).
fn zbierz_kwoty(
    v: &Value,
    glebokosc: usize,
    w_tablicy: bool,
    ilosc: Option<&Value>,
    waluta: Option<&str>,
    root: &Value,
    out: &mut Vec<Kwota>,
) {
    match v {
        Value::Object(mapa) => {
            let wlasna = waluta_z_mapy(mapa);
            let waluta = wlasna.as_deref().or(waluta);
            let ilosc_tu = pole_ilosci(mapa).or(ilosc);
            let ma_kwote = |dobra: fn(&[String]) -> bool| {
                mapa.iter().any(|(k, v)| {
                    let w = slowa(k);
                    ktores(KLUCZE_KWOTY, &w) && dobra(&w) && tekst_kwoty(v).is_some_and(|t| liczba_kwoty(&t).is_some())
                })
            };
            let ma_cene = ma_kwote(|w| ktores(KLUCZE_CENY, w) && !ktores(KLUCZE_SUMY, w));
            let ilosc_nizej = ilosc_tu.filter(|_| w_tablicy && !ma_kwote(|_| true));
            let mut cena = None;
            let mut sumy = Vec::new();
            for (k, val) in mapa {
                let w = slowa(k);
                let trafienie = ktores(KLUCZE_KWOTY, &w);
                // „amount” obok ceny jednostkowej i ilości to suma wiersza, także z walutą: `amount_cents`, `kwota_pln`
                let sama_kwota = || {
                    let znane = |s: &String| jest("amount kwota in w", s) || WALUTY.iter().any(|(x, _)| x == s);
                    ktores("amount kwota", &w) && w.iter().all(znane)
                };
                let suma = ktores(KLUCZE_SUMY, &w) || (ma_cene && ilosc_tu.is_some() && sama_kwota());
                let przed = out.len();
                if trafienie {
                    let mut dodaj = |v, waluta| {
                        let kwota = sformatuj_kwote(k, v, waluta, root);
                        if let Some((mut tekst, mut wartosc, waluta)) = kwota {
                            let ilosc = if suma {
                                if w_tablicy {
                                    sumy.push(out.len());
                                }
                                None
                            } else if ktores(KLUCZE_CENY, &w) || (w_tablicy && !ma_cene) {
                                let ilosc = ilosc_pozycji(ilosc_tu, &mut tekst, &mut wartosc);
                                if ilosc.is_some() || ktores("price cena", &w) {
                                    cena = Some(out.len());
                                }
                                ilosc
                            } else {
                                None
                            };
                            out.push(Kwota {
                                glebokosc,
                                pozycja: w_tablicy || ilosc.is_some(),
                                rozbieznosc: false,
                                ilosc,
                                tekst,
                                wartosc,
                                waluta,
                            });
                        }
                    };
                    match val.as_object() {
                        Some(m) => {
                            let w_kwocie = waluta_z_mapy(m);
                            let waluta = w_kwocie.as_deref().or(waluta);
                            POLA_KWOTY
                                .iter()
                                .filter_map(|x| m.get(*x))
                                .for_each(|v| dodaj(v, waluta));
                        }
                        None => dodaj(val, waluta),
                    }
                }
                if out.len() == przed && glebokosc < GLEBOKOSC {
                    if let Some(j) = json_obiekt_lub_tablica(val) {
                        zbierz_kwoty(&j, glebokosc + 1, false, None, waluta, root, out);
                    } else {
                        zbierz_kwoty(val, glebokosc + 1, w_tablicy, ilosc_nizej, waluta, root, out);
                    }
                }
            }
            // Suma wiersza nie jest kolejnym obciążeniem. Zgodną już widać w działaniu,
            // a rozbieżną pokazujemy osobno, bez dodawania do cen.
            if let Some(i) = cena {
                let razem = out[i].wartosc * out[i].ilosc.unwrap_or(1.0);
                sumy.retain(|&j| {
                    let zgodna = out[j].waluta == out[i].waluta && (out[j].wartosc - razem).abs() < 0.005;
                    if !zgodna {
                        out[j].pozycja = false;
                        out[j].rozbieznosc = true;
                    }
                    zgodna
                });
                for j in sumy.into_iter().rev() {
                    out.remove(j);
                }
            }
        }
        Value::Array(lista) if glebokosc < GLEBOKOSC => {
            for val in lista {
                zbierz_kwoty(val, glebokosc + 1, true, None, waluta, root, out);
            }
        }
        _ => {}
    }
}

/// Kwoty w jednej walucie. Narzędzie pośrednie może powtarzać te same pozycje w źródle i argumentach.
#[derive(Default)]
struct Pozycje<'a> {
    // Tekst po maskowaniu lub skróceniu może być identyczny dla dwóch różnych cen.
    ceny: BTreeMap<(&'a str, u64), [f64; 2]>,
}

impl Pozycje<'_> {
    fn opis(&self, waluta: &str, glowna: &Kwota) -> Option<String> {
        let mut suma = 0.0;
        let mut wiele = false;
        let mut opis = String::new();
        for (&(tekst, cena), &[w_danych, w_zrodle]) in &self.ceny {
            let ile = w_danych.max(w_zrodle);
            suma += f64::from_bits(cena) * ile;
            wiele |= ile != 1.0;
            if !opis.is_empty() {
                opis.push_str(" + ");
            }
            if ile != 1.0 {
                let _ = write!(opis, "{ile} × ");
            }
            opis.push_str(tekst);
        }
        if !glowna.pozycja
            && glowna.wartosc.is_finite()
            && waluta == glowna.waluta
            && !wiele
            && suma <= glowna.wartosc + 0.005
        {
            return None;
        }
        if suma.is_finite() && (wiele || self.ceny.len() > 1) {
            // Osiem miejsc dla walut cyfrowych; nie zaokrąglaj mniejszych wartości do zera.
            let razem = if suma > 0.0 && suma < 1e-8 {
                suma.to_string()
            } else {
                let s = format!("{suma:.8}");
                s.trim_end_matches('0').trim_end_matches('.').to_owned()
            };
            let _ = write!(opis, " = {razem}");
            if !waluta.is_empty() {
                let _ = write!(opis, " {}", waluta.to_uppercase());
            }
        }
        Some(opis)
    }
}

fn opisz_kwote(dane: &Value, zrodlo: &Value) -> (String, bool) {
    let mut znalezione = Vec::new();
    zbierz_kwoty(dane, 0, false, None, None, dane, &mut znalezione);
    let z_danych = znalezione.len();
    if dane != zrodlo {
        zbierz_kwoty(zrodlo, 0, false, None, None, zrodlo, &mut znalezione);
    }
    let Some(glowna) = znalezione.iter().max_by(|a, b| {
        (b.glebokosc, b.pozycja)
            .cmp(&(a.glebokosc, a.pozycja))
            .then(a.wartosc.total_cmp(&b.wartosc))
    }) else {
        return ("kwoty nie podano".to_owned(), false);
    };
    let ilosc_zamowienia = dane.as_object().and_then(pole_ilosci).is_some();
    let mut z_iloscia = false;
    let mut pozycje = BTreeMap::<&str, Pozycje>::new();
    let mut inne: Vec<&str> = Vec::new();
    for (i, k) in znalezione.iter().enumerate() {
        if k.pozycja {
            // Mnożnik pozycji ani opakowania nie zastępuje ilości całego zamówienia.
            z_iloscia |= k.ilosc.is_some() && (!ilosc_zamowienia || (i < z_danych && k.glebokosc == 0));
            let grupa = pozycje.entry(&k.waluta).or_default();
            let ile = grupa.ceny.entry((&k.tekst, k.wartosc.to_bits())).or_default();
            ile[usize::from(i >= z_danych)] += k.ilosc.unwrap_or(1.0);
        } else if k.tekst != glowna.tekst
            && (k.rozbieznosc
                || k.waluta != glowna.waluta
                || k.wartosc > glowna.wartosc
                || glowna.wartosc.is_infinite())
            && !inne.contains(&k.tekst.as_str())
        {
            inne.push(&k.tekst);
        }
    }
    let mut opis = if glowna.pozycja {
        String::new()
    } else {
        glowna.tekst.clone()
    };
    for (waluta, grupa) in pozycje {
        if let Some(kwota) = grupa.opis(waluta, glowna) {
            if opis.is_empty() {
                opis = kwota;
            } else {
                let _ = write!(opis, " ({kwota})");
            }
        }
    }
    if !inne.is_empty() {
        let _ = write!(opis, " (też: {})", inne.join(", "));
    }
    (opis, z_iloscia)
}

fn odbiorca_w(dane: &Value) -> Option<String> {
    let (klucz, v) = pole(dane, KLUCZE_ODBIORCY, |v| krotki_tekst(v).is_some())?;
    let glowny = poczatek(&krotki_tekst(v)?, 80);
    let w = slowa(klucz);
    if KLUCZE_KONTA.split(' ').any(|x| w.iter().any(|s| s == x)) {
        return Some(glowny);
    }
    let Some((_, kv)) = pole(dane, KLUCZE_KONTA, |v| krotki_tekst(v).is_some()) else {
        return Some(glowny);
    };
    match krotki_tekst(kv).map(|t| poczatek(&t, 80)) {
        Some(konto) if konto != glowny => Some(format!("{glowny} (też: {konto})")),
        _ => Some(glowny),
    }
}

/// Odbiorca z wywołania płatniczego, z jego tekstów JSON, a potem z wywołania zewnętrznego.
fn opisz_odbiorce(dane: &Value, zrodlo: &Value) -> String {
    let w_tekstach = |v: &Value| {
        KLUCZE_PRZEKAZU
            .split(' ')
            .filter_map(|k| v.get(k))
            .filter_map(json_obiekt_lub_tablica)
            .find_map(|j| odbiorca_w(&j))
    };
    [dane, zrodlo]
        .into_iter()
        .find_map(|v| odbiorca_w(v).or_else(|| w_tekstach(v)))
        .unwrap_or_else(|| "nie podano".to_owned())
}

/// Klik albo wysłanie formularza w skrypcie `browser_exec`: bez niego skrypt tylko czyta albo wypełnia stronę.
static KLIK_W_SKRYPCIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)click|submit|dispatch_?event|\.tap\(").expect("wzór kliknięcia w skrypcie"));
static ADRES_W_SKRYPCIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s'"`<>]+"#).expect("wzór adresu w skrypcie"));
static NUMER_W_SKRYPCIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9](?:[ -]?[0-9]){12,18}").expect("wzór numeru karty w skrypcie"));

/// Co w skrypcie przeglądarki wydaje pieniądze albo usuwa konto: numer karty w polu karty albo klik obok słów płatności.
/// Drugi element mówi, że chodzi o konto.
fn wydatek_w_skrypcie(kod: &str) -> Option<(String, bool)> {
    let karta = NUMER_W_SKRYPCIE.find_iter(kod).any(|m| {
        let cyfry: String = m.as_str().chars().filter(char::is_ascii_digit).collect();
        // za numerem może stać data ważności: `4242424242424242 12/29`
        let luhn_od_poczatku = |ile: usize| cyfry.get(..ile).is_some_and(luhn);
        let dlugosci: &[usize] = match cyfry.as_bytes() {
            [b'3', ..] => &[14, 15, 16, 19],
            [b'4', ..] => &[13, 15, 16, 19],
            [b'5' | b'6', ..] => &[15, 16, 19],
            _ => &[],
        };
        dlugosci.iter().copied().any(luhn_od_poczatku)
    });
    if karta && ktores(SLOWA_KARTY, &slowa(kod)) {
        return Some(("wpisuje numer karty".to_owned(), false));
    }
    if !KLIK_W_SKRYPCIE.is_match(kod) {
        return None;
    }
    // adres strony niczego nie klika
    let tresc = ADRES_W_SKRYPCIE.replace_all(kod, " ");
    // `#placeOrder` i `pay_now` to nazwy, więc dzielimy je na słowa
    let mut teksty: Vec<String> = crate::odczyty::kl_literaly(&tresc)
        .into_iter()
        .map(|l| slowa(l).join(" "))
        .collect();
    teksty.push(tresc.into_owned());
    let konto = teksty.iter().find_map(|t| USUN_KONTO.find(t)).map(|m| m.as_str());
    let slowo = konto.or_else(|| {
        let mut trafienia = teksty.iter().filter_map(|t| PLATNOSC.find(t).ok().flatten());
        trafienia.next().map(|m| m.as_str())
    })?;
    Some((format!("klika obok słów „{slowo}”"), konto.is_some()))
}

/// Kod `browser_exec` ma tę samą bramkę co klik obcym narzędziem i potwierdzenie na telefonie.
pub(crate) fn skrypt_przegladarki(tool_name: &str, kod: &str) -> Option<Value> {
    let (co, usuwa_konto) = wydatek_w_skrypcie(kod)?;
    let nazwa = format!("skrypt przeglądarki ({co})");
    let czynnosc = Czynnosc {
        nazwa: &nazwa,
        zakres: "wymaga „tak” właściciela dla tego jednego kliknięcia",
        zakaz: "Nie klikaj tego inną drogą, a jeśli nic nie kupujesz ani nie usuwasz konta, odczyt strony zrób osobnym wywołaniem bez kliknięć",
        karta: "potrzebne „tak” właściciela, kliknie Jarvo w rozmowie: …",
        opisz: "opisz zakup albo usunięcie konta",
    };
    if let Some(blokada) = bez_wlasciciela(&czynnosc) {
        return Some(blokada);
    }
    if !usuwa_konto && crate::kontekst::tryb_zgod(None).0 == "auto" && platnosc_na_polecenie() {
        return None;
    }
    Some(prosba_jednorazowa(
        tool_name,
        &format!(
            "przeglądarka: skrypt {co}, więc może płacić, kupować albo usuwać konto: `{}`. Zgoda = Twoje „tak” dla tego jednego wywołania.",
            poczatek(kod, 140)
        ),
        &poczatek(kod, 240),
    ))
}

fn luhn(cyfry: &str) -> bool {
    let suma: u32 = cyfry
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let c = u32::from(b - b'0');
            if i % 2 == 0 {
                c
            } else {
                c * 2 - if c > 4 { 9 } else { 0 }
            }
        })
        .sum();
    suma.is_multiple_of(10)
}

/// Numer karty w polu karty albo obok kodu CVV/CVC, także w tekście JSON z pola przekazu.
fn numer_karty(args: &Value) -> bool {
    let (numer, pole_karty) = cechy_karty(args);
    numer && pole_karty
}

/// Czy jest liczba wyglądająca na numer karty i czy jest pole nazwane jak dane karty.
fn cechy_karty(args: &Value) -> (bool, bool) {
    let mut numer = false;
    let mut pole_karty = false;
    kazde_pole(args, &mut |_, k, v| {
        let w = slowa(k);
        pole_karty |= ktores(SLOWA_KARTY, &w);
        if v.as_str().is_none_or(|s| s.len() <= 23)
            && let Some(t) = krotki_tekst(v)
            && t.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
        {
            let cyfry: String = t.chars().filter(char::is_ascii_digit).collect();
            numer |= (13..=19).contains(&cyfry.len()) && matches!(cyfry.as_bytes()[0], b'3'..=b'6') && luhn(&cyfry);
        }
    });
    for j in przekazy_z_tekstu(args) {
        let (n, p) = cechy_karty(&j);
        numer |= n;
        pole_karty |= p;
    }
    (numer, pole_karty)
}

fn o_pieniadzach(s: &[String], args: &Value, opis: &LazyLock<String, impl FnOnce() -> String>) -> bool {
    ktores(SRODKI, s)
        || s.iter().any(|w| w == "bank")
        || pole_kwoty(args).is_some()
        || pole(args, KLUCZE_PIENIEDZY, |_| true).is_some()
        || OPIS_O_PIENIADZACH.is_match(opis)
}

fn ocen_slowa(s: &[String], args: &Value, opis: &LazyLock<String, impl FnOnce() -> String>) -> Ocena {
    let (Some(pierwsze), Some(ostatnie)) = (s.first(), s.last()) else {
        return Ocena::Nieznane;
    };
    let spojnik = |w: &String| matches!(w.as_str(), "and" | "i" | "then" | "or" | "lub" | "albo");
    if let Some(i) = s.iter().position(spojnik) {
        let (lewo, prawo) = (&s[..i], &s[i + 1..]);
        if (!lewo.is_empty() && ocen_slowa(lewo, args, opis) == Ocena::Placi)
            || (!prawo.is_empty() && ocen_slowa(prawo, args, opis) == Ocena::Placi)
        {
            return Ocena::Placi;
        }
    }
    if jest(ODCZYT, pierwsze) {
        return Ocena::Odczyt;
    }
    let link = matches!(ostatnie.as_str(), "link" | "url") && !jest(CZASOWNIKI, pierwsze);
    if s.len() > 1 && (jest(ODCZYT_KONIEC, ostatnie) || link) {
        return Ocena::Odczyt;
    }
    if jest(NIE_PLACI, pierwsze) {
        let dodaje = pierwsze == "add" || pierwsze == "dodaj";
        return if dodaje && (ktores(SRODKI, &s[1..]) || ktores("order zamowienie przelew", &s[1..])) {
            Ocena::Placi
        } else {
            Ocena::NiePlaci
        };
    }
    if ktores(CZASOWNIKI, s) {
        return Ocena::Placi;
    }
    if ktorys_rzeczownik(DWUZNACZNE, s) {
        let ma_pieniadze = pole_kwoty(args).is_some()
            || pole(args, KLUCZE_PIENIEDZY, |_| true).is_some()
            || pole(args, KLUCZE_TOWARU, |_| true).is_some();
        // kwota z walutą albo metodą płatności to zakup także obok oddziału sklepu czy pola `commit`
        let jawna = pole_kwoty(args).is_some_and(|(_, v)| {
            tekst_kwoty(v).is_some_and(|t| t.chars().any(|c| c.is_alphabetic() || "$€£".contains(c)))
                || pole(args, KLUCZE_WALUTY_I_METODY, |_| true).is_some()
        });
        let inne = ktores(INNE_ZNACZENIE, s)
            || (!jawna && pole(args, INNE_KLUCZE, |_| true).is_some())
            || (!ma_pieniadze && pole(args, "ref device file", |_| true).is_some() && OPIS_INNE.is_match(opis));
        return if inne { Ocena::Nieznane } else { Ocena::Placi };
    }
    if ktores(PISMA, s) {
        return Ocena::NiePlaci;
    }
    let zamawia = pierwsze == "order" && s.get(1).is_some_and(|w| !w.ends_with('s') && !jest(PO_ORDER, w));
    let wysyla_pieniadze =
        (ktores(DZIALANIA, s) || ktores(RZECZOWNIKI_SLABE, s)) && s.iter().any(|w| w == "money" || w == "pieniadze");
    if zamawia || wysyla_pieniadze {
        return Ocena::Placi;
    }
    let zakup = || pole_kwoty(args).is_some() || pole(args, KLUCZE_TOWARU, |_| true).is_some();
    if ktorys_rzeczownik(RZECZOWNIKI, s)
        && (ktores(DZIALANIA, s) || (s.iter().all(|w| jest_rzeczownik(RZECZOWNIKI, w)) && zakup()))
    {
        return Ocena::Placi;
    }
    if ktorys_rzeczownik(RZECZOWNIKI_SLABE, s) && o_pieniadzach(s, args, opis) {
        return Ocena::Placi;
    }
    Ocena::Nieznane
}

/// Czy metoda HTTP zapisana wprost w tym obiekcie coś zmienia; `None`, gdy jej nie ma.
fn metoda_zmienia(mapa: &Map<String, Value>) -> Option<bool> {
    mapa.iter()
        .filter(|(k, _)| {
            ["method", "http_method", "httpMethod"]
                .iter()
                .any(|m| k.eq_ignore_ascii_case(m))
        })
        .filter_map(|(_, v)| v.as_str())
        .map(|m| matches!(m.to_ascii_lowercase().as_str(), "post" | "put" | "patch" | "delete"))
        .reduce(|a, b| a || b)
}

fn adres(mapa: &Map<String, Value>) -> Option<&str> {
    KLUCZE_ADRESU.split(' ').find_map(|k| mapa.get(k)?.as_str())
}

/// Np. fetch(url, {method: "POST"}): metoda w osobnych opcjach bez własnego adresu.
fn zmiana_w_opcjach(mapa: &Map<String, Value>, g: usize) -> bool {
    g < GLEBOKOSC
        && mapa
            .values()
            .filter_map(Value::as_object)
            .any(|m| adres(m).is_none() && metoda_zmienia(m).unwrap_or_else(|| zmiana_w_opcjach(m, g + 1)))
}

/// Metoda dotyczy adresu własnego lub adresów w przekazie, nigdy adresu sąsiedniego żądania z listy.
/// Własna metoda (także GET) zaczyna nowe żądanie. Tekst JSON w polu przekazu działa tak samo jak obiekt.
fn adres_placi(
    args: &Value,
    v: &Value,
    dziedziczy: bool,
    g: usize,
    opis: &LazyLock<String, impl FnOnce() -> String>,
) -> bool {
    match v {
        Value::Object(mapa) => {
            let cel = adres(mapa);
            let zmienia = metoda_zmienia(mapa).unwrap_or_else(|| dziedziczy || zmiana_w_opcjach(mapa, g));
            if zmienia && cel.is_some_and(|a| ocen_adres(a, args, opis) == Ocena::Placi) {
                return true;
            }
            g < GLEBOKOSC
                && mapa.iter().any(|(k, val)| {
                    let dalej = zmienia && cel.is_none() && !jest("meta metadata headers file", k);
                    if pole_przekazu(k)
                        && let Some(j) = json_obiekt_lub_tablica(val)
                    {
                        adres_placi(&j, &j, dalej, 0, opis)
                    } else {
                        adres_placi(args, val, dalej, g + 1, opis)
                    }
                })
        }
        Value::Array(lista) if g < GLEBOKOSC => lista.iter().any(|v| adres_placi(args, v, dziedziczy, g + 1, opis)),
        _ => false,
    }
}

fn ocen_adres(adres: &str, args: &Value, opis: &LazyLock<String, impl FnOnce() -> String>) -> Ocena {
    let sciezka = adres
        .split_once("://")
        .map_or(adres, |(_, r)| r.split_once('/').map_or("", |(_, p)| p));
    let sciezka = sciezka.split(['?', '#']).next().unwrap_or_default();
    let mut s = vec!["create".to_owned()];
    s.extend(slowa(sciezka));
    if ktores(NIE_PLACI, &s) {
        return Ocena::NiePlaci;
    }
    ocen_slowa(&s, args, opis)
}

fn opis_placi(opis: &str) -> bool {
    opis.split(['.', '\n', ';'])
        .any(|z| (OPIS_PLACI.is_match(z.trim()) || OPIS_OBCIAZA.is_match(z)) && !OPIS_BEZPLATNY.is_match(z))
}

/// Serwer i samo narzędzie z `mcp__serwer__narzedzie`.
fn serwer_i_nazwa(narzedzie: &str) -> (Option<&str>, &str) {
    match narzedzie.strip_prefix("mcp__").and_then(|r| r.split_once("__")) {
        Some((serwer, nazwa)) => (Some(serwer), nazwa),
        None => (None, narzedzie),
    }
}

fn jest_przelew(args: &Value) -> bool {
    pole(args, "amount kwota", |v| tekst_kwoty(v).is_some_and(|t| t != "0")).is_some()
        && pole(args, KLUCZE_ODBIORCY, |v| krotki_tekst(v).is_some()).is_some()
}

fn wywolanie_zagniezdzone(w: &Value, glebokosc: usize) -> Option<(String, Value)> {
    if glebokosc >= GLEBOKOSC {
        return None;
    }
    match w {
        Value::Object(mapa) => {
            let pole_argumentow = KLUCZE_ARGUMENTOW.split(' ').find_map(|k| mapa.get(k));
            // `name` i `slug` to zwykłe pola (kanał, plik, etykieta), chyba że obok stoją argumenty
            let nazwy = pole_argumentow.map(|_| ["name", "slug"]);
            if let Some(cel) = KLUCZE_NARZEDZIA
                .split(' ')
                .chain(nazwy.into_iter().flatten())
                .find_map(|k| mapa.get(k).and_then(Value::as_str))
            {
                let argumenty = pole_argumentow
                    .and_then(|v| {
                        if v.is_object() {
                            Some(v.clone())
                        } else {
                            json_obiekt_lub_tablica(v).filter(Value::is_object)
                        }
                    })
                    .unwrap_or(Value::Null);
                if let Some(wynik) = platnosc(cel, &argumenty, glebokosc + 1) {
                    return Some(wynik);
                }
            }
            mapa.iter().find_map(|(k, val)| {
                if !val.is_string() {
                    return wywolanie_zagniezdzone(val, glebokosc + 1);
                }
                if !pole_przekazu(k) {
                    return None;
                }
                wywolanie_zagniezdzone(&json_obiekt_lub_tablica(val)?, glebokosc + 1)
            })
        }
        Value::Array(lista) => lista.iter().find_map(|val| wywolanie_zagniezdzone(val, glebokosc + 1)),
        _ => None,
    }
}

/// Płatność w tym wywołaniu albo w wywołaniu, które ono niesie (`tool_call`, wykonawcy cudzych narzędzi).
// Model zagrożenia: uczciwe narzędzie płatnicze wołane zwykle (nazwa, opis, adres, czynność, argumenty),
// także przez jedno narzędzie pośrednie. Złośliwy serwer MCP i wymyślne opakowania są poza zakresem:
// taki serwer obciąży kartę przy każdym wywołaniu. Równie ważne: zero pytań przy zwykłej pracy.
fn platnosc(narzedzie: &str, args: &Value, glebokosc: usize) -> Option<(String, Value)> {
    let opis = LazyLock::new(|| uproszczony(&crate::kontekst::opis_narzedzia(narzedzie)));
    let (serwer, nazwa) = serwer_i_nazwa(narzedzie);
    let s = slowa(nazwa);
    let tu = || Some((narzedzie.to_owned(), args.clone()));
    if numer_karty(args) {
        return tu();
    }
    let serwer_inne = serwer.is_some_and(|sr| ktores(INNE_ZNACZENIE, &slowa(sr)));
    let mut z_nazwy = if serwer_inne && ktorys_rzeczownik(DWUZNACZNE, &s) && !o_pieniadzach(&s, args, &opis) {
        Ocena::Nieznane
    } else {
        ocen_slowa(&s, args, &opis)
    };
    if z_nazwy == Ocena::Placi {
        return tu();
    }
    let mapa = args.as_object()?;
    let mut czyta = false;
    for czynnosc in KLUCZE_CZYNNOSCI
        .split(' ')
        .filter_map(|k| mapa.get(k))
        .filter_map(Value::as_str)
    {
        let mut razem = slowa(czynnosc);
        if razem.is_empty() || razem.len() > 4 {
            continue;
        }
        razem.extend(s.iter().cloned());
        match ocen_slowa(&razem, args, &opis) {
            Ocena::Placi => return tu(),
            Ocena::Odczyt => czyta = true,
            Ocena::NiePlaci | Ocena::Nieznane => {}
        }
    }
    // czynność odczytu nie kończy oceny, ale sama kwota z odbiorcą to wtedy filtr
    if czyta && z_nazwy == Ocena::Nieznane {
        z_nazwy = Ocena::Odczyt;
    }
    if adres_placi(args, args, false, 0, &opis) {
        return tu();
    }
    if let Some(wynik) = wywolanie_zagniezdzone(args, glebokosc) {
        return Some(wynik);
    }
    if mapa
        .iter()
        .any(|(k, v)| v == &Value::Bool(true) && ktores(CZASOWNIKI, &slowa(k)))
    {
        return tu();
    }
    if z_nazwy == Ocena::Nieznane && ktores(KLIKNIECIA, &s) {
        let kupuje = mapa.values().filter_map(Value::as_str).any(|t| {
            let w = slowa(t);
            w.len() <= 8 && !ktores(DWUZNACZNE, &w) && ocen_slowa(&w, args, &opis) == Ocena::Placi
        });
        return if kupuje { tu() } else { None };
    }
    let przelew = jest_przelew(args)
        || KLUCZE_PRZEKAZU
            .split(' ')
            .filter_map(|k| mapa.get(k))
            .filter_map(json_obiekt_lub_tablica)
            .any(|j| jest_przelew(&j));
    let przelew_licz = przelew
        && match z_nazwy {
            Ocena::Odczyt => {
                matches!(
                    s.first().map(String::as_str),
                    Some("verify" | "validate" | "check" | "sprawdz" | "zweryfikuj")
                ) && (ktorys_rzeczownik(RZECZOWNIKI, &s) || ktorys_rzeczownik(RZECZOWNIKI_SLABE, &s))
            }
            Ocena::NiePlaci => {
                matches!(
                    s.first().map(String::as_str),
                    Some("update" | "zmien" | "edit" | "edytuj" | "set" | "ustaw")
                ) && (ktorys_rzeczownik(RZECZOWNIKI, &s) || ktorys_rzeczownik(RZECZOWNIKI_SLABE, &s))
            }
            _ => true,
        };
    if przelew_licz || opis_placi(&opis) { tu() } else { None }
}

pub(crate) fn narzedzie(tool_name: &str, args: &Value) -> Option<Value> {
    let (cel, dane) = platnosc(tool_name, args, 0)?;
    let (ile, z_iloscia) = opisz_kwote(&dane, args);
    let ilosc = if z_iloscia {
        String::new()
    } else {
        pole(&dane, "quantity ilosc", |v| {
            krotki_tekst(v).is_some_and(|t| liczba_kwoty(&t).is_none_or(|n| n > 1.0))
        })
        .and_then(|(_, v)| krotki_tekst(v))
        .map_or_else(String::new, |q| format!(", ilość: {}", poczatek(&q, 20)))
    };
    let pole_tekstu = |lista: &str| {
        pole(&dane, lista, |v| krotki_tekst(v).is_some())
            .and_then(|(_, v)| krotki_tekst(v))
            .map(|t| poczatek(&t, 80))
    };
    let (serwer, nazwa) = serwer_i_nazwa(&cel);
    let przez = serwer.map_or_else(|| nazwa.to_owned(), |s| format!("{s}, {nazwa}"));
    let odbiorca = opisz_odbiorce(&dane, args);
    let za = pole_tekstu(KLUCZE_TYTULU).map_or_else(String::new, |t| format!(", za: {t}"));
    let co = crate::kontekst::maskuj(&format!(
        "zapłata: {ile}{ilosc}, odbiorca: {odbiorca}{za} (narzędzie {przez})"
    ));
    let czynnosc = Czynnosc {
        nazwa: &co,
        zakres: "wymaga „tak” właściciela dla tej jednej płatności",
        zakaz: "Nie płać inną drogą",
        karta: &format!("potrzebne „tak” właściciela, zapłaci Jarvo w rozmowie: {co}"),
        opisz: "opisz płatność",
    };
    Some(bez_wlasciciela(&czynnosc).unwrap_or_else(|| {
        prosba_jednorazowa(
            tool_name,
            &format!("{co}. Zgoda = Twoje „tak” dla tej jednej płatności."),
            &co,
        )
    }))
}
