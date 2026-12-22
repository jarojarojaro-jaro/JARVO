//! Natywne wejście `decyzja.py`: potrzeby firmy → rekomendacja „natywna czy PWA” z kosztami.
//!
//! Logika i teksty pochodzą z `profiles/jarvo-mobile/scripts/decyzja.py` (wyrocznia 0a30e08f).
//! Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, YAML `jarvo_build::yaml`, datę i zapis
//! plików `jarvo_rdzen::profiles_mobile_lib`. Moduł wypisuje identyczne stdout/stderr i kod wyjścia.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{self, Write};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::zlacz;
use jarvo_rdzen::profiles_mobile_lib as ml;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use serde_json::{Map, Value, json};

const OPIS_CLI: &str = r#"„Natywna czy PWA?”: potrzeby firmy → uczciwa rekomendacja z kosztami, zanim powstanie jakikolwiek kod.

    decyzja.py szablon > potrzeby.yaml                 # pusty kwestionariusz do wypełnienia z właścicielem
    decyzja.py funkcje                                 # katalog funkcji i co je obsługuje
    decyzja.py ocen potrzeby.yaml [--out katalog] [--json]

Rozwiązania: lepsza strona, PWA (strona z ikoną na ekranie głównym), karta w Apple/Google Wallet, gotowa platforma
(Booksy, Pyszne, Wolt…), aplikacja natywna w sklepach (Expo). Dla każdej funkcji z potrzeb sprawdza, co ją obsługuje
(2 = w pełni, 1 = z ograniczeniami, 0 = wcale), odrzuca rozwiązania bez funkcji „musi”, waży częstotliwość używania
i ryzyko odrzucenia w sklepie (4.2: aplikacja, która nie daje więcej niż strona). Wynik: REKOMENDACJA.md i decyzja.json.
Koszty licencji sprawdzone 2026-10-01 (Apple Developer 99 $/rok, Google Play 25 $ raz, EAS Free / Starter 19 $/mies.,
Supabase Free / Pro 25 $/mies.); czas pracy to szacunek, nie wycena.
"#;

const ROZWIAZANIA: [(&str, &str); 5] = [
    ("strona", "lepsza strona mobilna"),
    ("pwa", "PWA (strona z ikoną na ekranie głównym)"),
    ("wallet", "karta w Apple Wallet i Google Wallet"),
    ("platforma", "gotowa platforma branżowa"),
    ("natywna", "aplikacja w App Store i Google Play"),
];

struct Funkcja {
    klucz: &'static str,
    opis: &'static str,
    wsparcie: &'static [(&'static str, i64)],
    uwaga: &'static str,
}

const FUNKCJE: &[Funkcja] = &[
    Funkcja {
        klucz: "rezerwacje",
        opis: "rezerwacja wizyt i terminów",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 2), ("natywna", 2)],
        uwaga: "platforma (np. Booksy) daje też ruch z wyszukiwarki platformy, ale bierze abonament",
    },
    Funkcja {
        klucz: "zamowienia",
        opis: "zamawianie (jedzenie, produkty) z historią",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 2), ("natywna", 2)],
        uwaga: "platformy dostaw biorą prowizję od zamówienia",
    },
    Funkcja {
        klucz: "platnosci",
        opis: "płatność w aplikacji (BLIK, karta, Przelewy24)",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 2), ("natywna", 2)],
        uwaga: "w natywnej: towary fizyczne i usługi przez Stripe/P24, treści cyfrowe tylko przez zakupy Apple/Google",
    },
    Funkcja {
        klucz: "powiadomienia",
        opis: "powiadomienia push (przypomnienia, promocje, status)",
        wsparcie: &[("pwa", 1), ("wallet", 1), ("platforma", 1), ("natywna", 2)],
        uwaga: "PWA na iPhonie dostaje powiadomienia tylko po dodaniu do ekranu głównego (iOS 16.4+); \
                Wallet tylko o zmianie karty; platforma wysyła swoje, nie Twoje",
    },
    Funkcja {
        klucz: "karta-lojalnosciowa",
        opis: "karta stałego klienta, pieczątki, punkty",
        wsparcie: &[("strona", 1), ("pwa", 1), ("wallet", 2), ("natywna", 2)],
        uwaga: "Wallet: karta na ekranie blokady bez instalowania czegokolwiek",
    },
    Funkcja {
        klucz: "karnety-bilety",
        opis: "karnety, bilety, vouchery z kodem",
        wsparcie: &[("pwa", 1), ("wallet", 2), ("natywna", 2)],
        uwaga: "",
    },
    Funkcja {
        klucz: "offline",
        opis: "działanie bez internetu",
        wsparcie: &[("pwa", 1), ("natywna", 2)],
        uwaga: "PWA trzyma dane w przeglądarce, iOS może je usunąć po kilku tygodniach nieużywania",
    },
    Funkcja {
        klucz: "aparat",
        opis: "aparat, zdjęcia dokumentacji, skaner kodów",
        wsparcie: &[("strona", 1), ("pwa", 1), ("natywna", 2)],
        uwaga: "w przeglądarce aparat działa, skanowanie kodów jest wolniejsze i słabsze na iPhonie",
    },
    Funkcja {
        klucz: "nfc",
        opis: "NFC (tagi, karty)",
        wsparcie: &[("natywna", 2)],
        uwaga: "Web NFC działa tylko w Chrome na Androidzie",
    },
    Funkcja {
        klucz: "lokalizacja",
        opis: "mapa, najbliższy punkt, dojazd",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 1), ("natywna", 2)],
        uwaga: "",
    },
    Funkcja {
        klucz: "lokalizacja-w-tle",
        opis: "lokalizacja w tle, geofencing (np. „jesteś blisko salonu”)",
        wsparcie: &[("natywna", 2)],
        uwaga: "wymaga mocnego uzasadnienia w sklepach (deklaracja w Google Play, 5.1.1 u Apple)",
    },
    Funkcja {
        klucz: "bluetooth",
        opis: "urządzenia Bluetooth (drukarki, czujniki)",
        wsparcie: &[("natywna", 2)],
        uwaga: "Web Bluetooth nie działa na iPhonie",
    },
    Funkcja {
        klucz: "biometria",
        opis: "logowanie twarzą lub odciskiem",
        wsparcie: &[("strona", 1), ("pwa", 1), ("natywna", 2)],
        uwaga: "w przeglądarce przez klucze dostępu (passkeys)",
    },
    Funkcja {
        klucz: "widget",
        opis: "widżet na ekranie głównym",
        wsparcie: &[("natywna", 2)],
        uwaga: "",
    },
    Funkcja {
        klucz: "podpis",
        opis: "podpis klienta na ekranie, protokoły",
        wsparcie: &[("strona", 2), ("pwa", 2), ("natywna", 2)],
        uwaga: "",
    },
    Funkcja {
        klucz: "czat",
        opis: "czat z firmą",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 1), ("natywna", 2)],
        uwaga: "",
    },
    Funkcja {
        klucz: "kalendarz",
        opis: "dodanie terminu do kalendarza",
        wsparcie: &[("strona", 2), ("pwa", 2), ("platforma", 2), ("natywna", 2)],
        uwaga: "w przeglądarce przez plik .ics",
    },
    Funkcja {
        klucz: "praca-w-terenie",
        opis: "narzędzie dla ekipy w terenie (zlecenia, zdjęcia, offline, synchronizacja)",
        wsparcie: &[("pwa", 1), ("natywna", 2)],
        uwaga: "PWA wystarcza przy dobrym zasięgu i bez skanera",
    },
    Funkcja {
        klucz: "obecnosc-w-sklepie",
        opis: "„chcę być w App Store i Google Play”",
        wsparcie: &[("pwa", 1), ("natywna", 2)],
        uwaga: "PWA trafi do Google Play (Trusted Web Activity), do App Store nie; sama obecność w sklepie bez funkcji ponad stronę to częste odrzucenie (Apple 4.2)",
    },
];

const NATYWNE_WARTOSCI: [&str; 11] = [
    "powiadomienia",
    "offline",
    "aparat",
    "nfc",
    "lokalizacja-w-tle",
    "bluetooth",
    "biometria",
    "widget",
    "praca-w-terenie",
    "karta-lojalnosciowa",
    "karnety-bilety",
];

const SZABLON: &str = r#"# Potrzeby firmy do decyzji „natywna czy PWA?” (decyzja.py ocen potrzeby.yaml)
firma: "Nazwa firmy"
branza: uslugi            # uslugi | gastronomia | handel | b2b | zdrowie | edukacja | inne
cel: "co aplikacja ma załatwić, jednym zdaniem"
odbiorcy: klienci         # klienci | pracownicy
klienci:
  powracajacy: tak        # czy ci sami ludzie wracają regularnie
  czestotliwosc: miesiac  # dzien | tydzien | miesiac | rzadziej (jak często typowy klient użyje aplikacji)
  liczba: 300             # ilu realnie by jej używało
funkcje:                  # klucze z `decyzja.py funkcje`; „musi” odrzuca rozwiązania, które ich nie obsługują
  musi: [rezerwacje, powiadomienia]
  fajnie: [karta-lojalnosciowa]
juz_ma: [strona]          # strona | sklep-internetowy | booksy | pyszne | wolt | glovo | aplikacja | ...
budzet_roczny_usd: 300    # ile może kosztować rocznie w licencjach (bez pracy)
"#;

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Inny(String),
}

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn blad_inny(tekst: impl Into<String>) -> BladSkryptu {
    BladSkryptu::Inny(tekst.into())
}

fn z_rdzenia(blad: jarvo_rdzen::Blad) -> BladSkryptu {
    blad_inny(blad.to_string())
}

fn funkcja(klucz: &str) -> Option<&'static Funkcja> {
    FUNKCJE.iter().find(|f| f.klucz == klucz)
}

fn wsparcie(klucz: &str, rozwiazanie: &str) -> i64 {
    funkcja(klucz)
        .and_then(|f| f.wsparcie.iter().find(|(r, _)| *r == rozwiazanie))
        .map(|(_, v)| *v)
        .unwrap_or(0)
}

fn nazwa_rozwiazania(klucz: &str) -> &'static str {
    ROZWIAZANIA
        .iter()
        .find(|(k, _)| *k == klucz)
        .map(|(_, v)| *v)
        .unwrap_or("")
}

fn kto(klucz: &str) -> &'static str {
    match klucz {
        "strona" | "pwa" => "jarvo-web",
        "wallet" | "natywna" => "jarvo-mobile",
        "platforma" => "właściciel",
        _ => "",
    }
}

fn koszty(klucz: &str) -> Value {
    let (licencje_rok, praca, utrzymanie) = match klucz {
        "strona" => (
            "0 $",
            "w ramach strony (Web)",
            "jak strona",
        ),
        "pwa" => (
            "0 $",
            "1–3 dni Weba (manifest, ikony, tryb offline, powiadomienia)",
            "jak strona",
        ),
        "wallet" => (
            "99 $/rok (konto Apple Developer do podpisu kart); Google Wallet 0 $",
            "2–4 dni (projekt karty, serwer kart, aktualizacje)",
            "certyfikat co rok",
        ),
        "platforma" => (
            "abonament albo prowizja platformy (sprawdź cennik)",
            "konfiguracja profilu",
            "zależność od platformy, klienci są jej, nie Twoi",
        ),
        _ => (
            "Apple 99 $/rok + Google 25 $ raz; EAS 0 $ (15 buildów/mies.) albo 19 $/mies.; backend Supabase 0 $ albo 25 $/mies. na produkcji",
            "prototyp w dniach, pierwsza wersja w sklepach 2–6 tygodni (recenzje, testy, konta)",
            "10–20 h/rok: aktualizacja SDK raz w roku, terminy sklepów (docelowe API Androida, Xcode)",
        ),
    };
    let mut m = Map::new();
    m.insert("licencje_rok".to_owned(), Value::String(licencje_rok.to_owned()));
    m.insert("praca".to_owned(), Value::String(praca.to_owned()));
    m.insert("utrzymanie".to_owned(), Value::String(utrzymanie.to_owned()));
    Value::Object(m)
}

fn czestotliwosc(wartosc: &str) -> i64 {
    match wartosc {
        "dzien" => 3,
        "tydzien" => 2,
        "miesiac" => 1,
        "rzadziej" => 0,
        _ => 1,
    }
}

fn tekst_z(v: Option<&Value>) -> String {
    match v {
        Some(x) => tekst_pythona(x),
        None => String::new(),
    }
}

fn iteruj_wartosci(v: &Value, filtruj: bool) -> Result<Vec<String>, BladSkryptu> {
    match v {
        Value::Array(a) => Ok(if filtruj {
            a.iter()
                .filter(|x| prawdziwa(x))
                .map(tekst_pythona)
                .collect()
        } else {
            a.iter().map(tekst_pythona).collect()
        }),
        Value::String(s) => Ok(if filtruj {
            s.chars()
                .filter(|c| !c.is_empty())
                .map(|c| c.to_string())
                .collect()
        } else {
            s.chars().map(|c| c.to_string()).collect()
        }),
        Value::Object(m) => Ok(if filtruj {
            m.keys()
                .filter(|k| !k.is_empty())
                .cloned()
                .collect()
        } else {
            m.keys().cloned().collect()
        }),
        inne => Err(blad_inny(format!(
            "Traceback (most recent call last):\n  TypeError: '{}' object is not iterable\n",
            jarvo_rdzen::fundament::json::typ_pythona(inne)
        ))),
    }
}

fn lista_wartosci(v: Option<&Value>, filtruj: bool) -> Result<Vec<String>, BladSkryptu> {
    match v {
        Some(x) if prawdziwa(x) => iteruj_wartosci(x, filtruj),
        _ => Ok(Vec::new()),
    }
}

fn budzet_mniejszy_99(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i < 99
            } else if let Some(u) = n.as_u64() {
                u < 99
            } else if let Some(f) = n.as_f64() {
                f < 99.0
            } else {
                false
            }
        }
        _ => false,
    }
}

fn ocen(p: &Value) -> Result<Value, BladSkryptu> {
    let mapa = p.as_object().ok_or_else(|| {
        blad_inny(format!(
            "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'get'\n",
            jarvo_rdzen::fundament::json::typ_pythona(p)
        ))
    })?;
    let pusta_fun = Map::new();
    let fun = match mapa.get("funkcje") {
        Some(x) if prawdziwa(x) => x.as_object().ok_or_else(|| {
            blad_inny(format!(
                "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'get'\n",
                jarvo_rdzen::fundament::json::typ_pythona(x)
            ))
        })?,
        _ => &pusta_fun,
    };
    let musi = lista_wartosci(fun.get("musi"), true)?;
    let fajnie = lista_wartosci(fun.get("fajnie"), true)?;
    let znane: BTreeSet<&str> = FUNKCJE.iter().map(|f| f.klucz).collect();
    let nieznane: Vec<String> = musi
        .iter()
        .chain(fajnie.iter())
        .filter(|f| !znane.contains(f.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !nieznane.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "Nieznane funkcje: {} (lista: decyzja.py funkcje)",
            nieznane.join(", ")
        )));
    }
    let pracownicy = mapa.get("odbiorcy").and_then(Value::as_str) == Some("pracownicy");
    let pusta_kl = Map::new();
    let kl = match mapa.get("klienci") {
        Some(x) if prawdziwa(x) => x.as_object().ok_or_else(|| {
            blad_inny(format!(
                "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'get'\n",
                jarvo_rdzen::fundament::json::typ_pythona(x)
            ))
        })?,
        _ => &pusta_kl,
    };
    let czest_tekst = match kl.get("czestotliwosc") {
        Some(v) => tekst_pythona(v),
        None => "miesiac".to_owned(),
    };
    let czest = czestotliwosc(&czest_tekst);
    let ma: BTreeSet<String> = lista_wartosci(mapa.get("juz_ma"), false)?
        .into_iter()
        .map(|x| x.to_lowercase())
        .collect();
    let budzet = mapa.get("budzet_roczny_usd");
    let mut wyniki = Map::new();
    let mut kolejnosc: Vec<&str> = Vec::new();
    for (r, _) in ROZWIAZANIA.iter() {
        let r = *r;
        if r == "platforma"
            && (pracownicy
                || !(musi.iter().any(|f| f == "rezerwacje")
                    || musi.iter().any(|f| f == "zamowienia")))
        {
            continue;
        }
        let braki: Vec<String> = musi
            .iter()
            .filter(|f| wsparcie(f, r) == 0)
            .cloned()
            .collect();
        let ograniczenia: Vec<String> = musi
            .iter()
            .chain(fajnie.iter())
            .filter(|f| wsparcie(f, r) == 1)
            .cloned()
            .collect();
        let pokrycie_fajnie: i64 = fajnie.iter().map(|f| wsparcie(f, r)).sum();
        let mut punkty: i64 = 70
            - 40 * braki.len() as i64
            - 8 * musi.iter().filter(|f| wsparcie(f, r) == 1).count() as i64
            + 3 * pokrycie_fajnie;
        let mut powody: Vec<String> = Vec::new();
        let mut ryzyka: Vec<String> = Vec::new();
        if r == "natywna" {
            let wartosc: Vec<String> = musi
                .iter()
                .filter(|f| {
                    NATYWNE_WARTOSCI.contains(&f.as_str()) && wsparcie(f, "pwa") < 2
                })
                .cloned()
                .collect();
            if !wartosc.is_empty() {
                powody.push(format!(
                    "przeglądarka nie zrobi tego dobrze: {}",
                    wartosc
                        .iter()
                        .map(|f| funkcja(f).map(|x| x.opis).unwrap_or(""))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if wartosc.is_empty() && !pracownicy {
                punkty -= 35;
                ryzyka.push("żadna funkcja „musi” nie wymaga aplikacji: w sklepie Apple to typowe odrzucenie 4.2 („przepakowana strona”), a klienci rzadko instalują aplikację, która robi to samo co strona".to_owned());
            }
            if czest <= 1 && !pracownicy {
                punkty -= if czest == 1 { 15 } else { 30 };
                ryzyka.push("klient używałby jej raz w miesiącu albo rzadziej: aplikacja zostanie odinstalowana albo nigdy nie zainstalowana; lepiej przypominać SMS-em, e-mailem albo kartą w Wallet".to_owned());
            }
            if czest >= 2 && kl.get("powracajacy").is_some_and(prawdziwa) {
                punkty += 10;
                powody.push("częste, powtarzalne użycie przez tych samych klientów: aplikacja na ekranie głównym zarabia".to_owned());
            }
            if pracownicy {
                punkty += 5;
                powody.push("narzędzie dla pracowników: bez walki o instalację; dystrybucja przez TestFlight (wersje ważne 90 dni) albo prywatne aplikacje Google Play".to_owned());
            }
            if let Some(b) = budzet
                && budzet_mniejszy_99(b)
            {
                punkty -= 20;
                ryzyka.push(format!(
                    "budżet {} $/rok nie pokrywa konta Apple Developer (99 $/rok)",
                    tekst_pythona(b)
                ));
            }
        }
        if r == "pwa" {
            if musi.iter().any(|f| f == "powiadomienia") {
                ryzyka.push("na iPhonie powiadomienia działają dopiero po dodaniu strony do ekranu głównego (trzeba to klientom pokazać); Android bez ograniczeń".to_owned());
            }
            if czest >= 2 {
                punkty += 5;
            }
            if ma.contains("strona") {
                punkty += 5;
                powody.push("buduje na istniejącej stronie: najtańsza droga do ikony na telefonie".to_owned());
            }
        }
        if r == "wallet" {
            if !(musi.iter().chain(fajnie.iter()).any(|f| f == "karta-lojalnosciowa")
                || musi.iter().chain(fajnie.iter()).any(|f| f == "karnety-bilety"))
            {
                punkty -= 50;
            } else {
                powody.push("karta na ekranie blokady bez instalowania aplikacji; działa na iPhonie i Androidzie".to_owned());
            }
        }
        if r == "platforma" {
            if ["booksy", "pyszne", "wolt", "glovo", "uber-eats"]
                .iter()
                .any(|x| ma.contains(*x))
            {
                punkty += 5;
                powody.push("firma już jest na platformie: najpierw wykorzystać to, co jest".to_owned());
            }
            ryzyka.push("klienci i dane należą do platformy; prowizja od każdego zamówienia albo abonament".to_owned());
        }
        if r == "strona" && czest <= 1 {
            punkty += 10;
            powody.push("rzadkie użycie: wystarczy szybka strona z rezerwacją i przypomnieniami SMS/e-mail".to_owned());
        }
        if !braki.is_empty() {
            ryzyka.insert(
                0,
                format!(
                    "nie obsługuje funkcji „musi”: {}",
                    braki
                        .iter()
                        .map(|f| funkcja(f).map(|x| x.opis).unwrap_or(""))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        let uwagi: Vec<Value> = ograniczenia
            .iter()
            .filter_map(|f| {
                funkcja(f)
                    .map(|x| x.uwaga)
                    .filter(|u| !u.is_empty())
                    .map(|u| Value::String(u.to_owned()))
            })
            .collect();
        let mut obj = Map::new();
        obj.insert("rozwiazanie".to_owned(), Value::String(nazwa_rozwiazania(r).to_owned()));
        obj.insert("punkty".to_owned(), Value::from(punkty.max(0)));
        obj.insert("odpada".to_owned(), Value::Bool(!braki.is_empty()));
        obj.insert("braki".to_owned(), Value::Array(braki.into_iter().map(Value::String).collect()));
        obj.insert(
            "ograniczenia".to_owned(),
            Value::Array(ograniczenia.into_iter().map(Value::String).collect()),
        );
        obj.insert("uwagi".to_owned(), Value::Array(uwagi));
        obj.insert("powody".to_owned(), Value::Array(powody.into_iter().map(Value::String).collect()));
        obj.insert("ryzyka".to_owned(), Value::Array(ryzyka.into_iter().map(Value::String).collect()));
        obj.insert("koszty".to_owned(), koszty(r));
        obj.insert("kto".to_owned(), Value::String(kto(r).to_owned()));
        wyniki.insert(r.to_owned(), Value::Object(obj));
        kolejnosc.push(r);
    }
    let punkty_z = |r: &str| -> i64 {
        wyniki
            .get(r)
            .and_then(|v| v.get("punkty"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let odpada_z = |r: &str| -> bool {
        wyniki
            .get(r)
            .and_then(|v| v.get("odpada"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let mut ranking = kolejnosc.clone();
    ranking.sort_by(|a, b| {
        odpada_z(a)
            .cmp(&odpada_z(b))
            .then_with(|| punkty_z(b).cmp(&punkty_z(a)))
    });
    let pierwsza = *ranking.first().unwrap_or(&"strona");
    let mut uzupelnienie = Value::Null;
    if matches!(pierwsza, "strona" | "pwa" | "platforma")
        && (musi.iter().chain(fajnie.iter()).any(|f| f == "karta-lojalnosciowa")
            || musi.iter().chain(fajnie.iter()).any(|f| f == "karnety-bilety"))
    {
        uzupelnienie = Value::String("wallet".to_owned());
    }
    let nastepny = match pierwsza {
        "strona" => "karta dla jarvo-web: strona mobilna (audyt-strony, nowa-strona)",
        "pwa" => "karta dla jarvo-web: PWA (manifest, ikony, offline, powiadomienia web push)",
        "wallet" => "Twórca aplikacji: projekt karty Wallet (po założeniu konta Apple Developer)",
        "platforma" => "właściciel: profil na platformie; Web dodaje link i widżet na stronie",
        _ => "Twórca aplikacji: nowa-aplikacja (plan z profilem zgodności, prototyp na telefonie, bez kont)",
    };
    let blisko: Vec<Value> = ranking[1..]
        .iter()
        .filter(|r| {
            let r = **r;
            !odpada_z(r) && punkty_z(pierwsza) - punkty_z(r) <= 5
        })
        .map(|r| Value::String((*r).to_owned()))
        .collect();
    let mut wynik = Map::new();
    wynik.insert(
        "firma".to_owned(),
        mapa.get("firma").cloned().unwrap_or(Value::Null),
    );
    wynik.insert(
        "cel".to_owned(),
        mapa.get("cel").cloned().unwrap_or(Value::Null),
    );
    wynik.insert(
        "odbiorcy".to_owned(),
        mapa.get("odbiorcy")
            .cloned()
            .unwrap_or_else(|| Value::String("klienci".to_owned())),
    );
    wynik.insert("blisko".to_owned(), Value::Array(blisko));
    wynik.insert(
        "musi".to_owned(),
        Value::Array(musi.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "fajnie".to_owned(),
        Value::Array(fajnie.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "ranking".to_owned(),
        Value::Array(ranking.into_iter().map(|r| Value::String(r.to_owned())).collect()),
    );
    wynik.insert(
        "rekomendacja".to_owned(),
        Value::String(pierwsza.to_owned()),
    );
    wynik.insert("uzupelnienie".to_owned(), uzupelnienie);
    wynik.insert(
        "nastepny_krok".to_owned(),
        Value::String(nastepny.to_owned()),
    );
    wynik.insert("wyniki".to_owned(), Value::Object(wyniki));
    Ok(Value::Object(wynik))
}

fn pole<'a>(v: &'a Value, klucz: &str) -> &'a Value {
    static PUSTE: Value = Value::Null;
    v.get(klucz).unwrap_or(&PUSTE)
}

fn pole_str<'a>(v: &'a Value, klucz: &str) -> &'a str {
    v.get(klucz).and_then(Value::as_str).unwrap_or("")
}

fn pole_arr<'a>(v: &'a Value, klucz: &str) -> &'a [Value] {
    v.get(klucz).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn pole_i64(v: &Value, klucz: &str) -> i64 {
    v.get(klucz).and_then(Value::as_i64).unwrap_or(0)
}

fn lista_tekstow(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(tekst_pythona).collect())
        .unwrap_or_default()
}

fn tekst_lub(v: Option<&Value>, domyslna: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslna.to_owned(),
    }
}

fn raport_md(w: &Value) -> String {
    let wyniki = pole(w, "wyniki");
    let rekomendacja = pole_str(w, "rekomendacja");
    let r = pole(wyniki, rekomendacja);
    let firma = tekst_lub(w.get("firma"), "firma");
    let cel = tekst_lub(w.get("cel"), "?");
    let r_nazwa = pole_str(r, "rozwiazanie");
    let uzup = pole(w, "uzupelnienie");
    let uzup_tekst = if prawdziwa(uzup) {
        let k = tekst_pythona(uzup);
        format!(" + {}", pole_str(pole(wyniki, &k), "rozwiazanie"))
    } else {
        String::new()
    };
    let mut l: Vec<String> = vec![
        format!("# Natywna czy PWA: {firma}"),
        String::new(),
        format!("Cel: {cel}"),
        String::new(),
        format!("**Rekomendacja: {r_nazwa}**{uzup_tekst}"),
        String::new(),
    ];
    let powody = lista_tekstow(pole(r, "powody"));
    if powody.is_empty() {
        l.push("- najlepiej pokrywa potrzeby najmniejszym kosztem".to_owned());
    } else {
        for x in powody {
            l.push(format!("- {x}"));
        }
    }
    for b in pole_arr(w, "blisko") {
        let x = pole(wyniki, &tekst_pythona(b));
        let powody_x = lista_tekstow(pole(x, "powody"));
        let opis = if powody_x.is_empty() {
            "podobnie pokrywa potrzeby".to_owned()
        } else {
            powody_x.join("; ")
        };
        l.push(String::new());
        l.push(format!(
            "**Blisko:** {} ({} pkt wobec {}): {}. Tu decyduje właściciel.",
            pole_str(x, "rozwiazanie"),
            pole_i64(x, "punkty"),
            pole_i64(r, "punkty"),
            opis
        ));
    }
    l.push(String::new());
    l.push(format!(
        "**Następny krok:** {}",
        pole_str(w, "nastepny_krok")
    ));
    l.push(String::new());
    l.push("## Porównanie".to_owned());
    l.push(String::new());
    l.push("| Rozwiązanie | Punkty | Funkcje „musi” | Licencje | Praca | Ryzyka |".to_owned());
    l.push("|---|---|---|---|---|---|".to_owned());
    for k in pole_arr(w, "ranking") {
        let k = tekst_pythona(k);
        let x = pole(wyniki, &k);
        let braki = lista_tekstow(pole(x, "braki"));
        let ograniczenia = lista_tekstow(pole(x, "ograniczenia"));
        let musi = if !braki.is_empty() {
            format!("✗ brak: {}", braki.join(", "))
        } else if !ograniczenia.is_empty() {
            format!("⚠ z ograniczeniami: {}", ograniczenia.join(", "))
        } else {
            "✓ wszystkie".to_owned()
        };
        let ryzyka = lista_tekstow(pole(x, "ryzyka"));
        let ryzyka = if ryzyka.is_empty() {
            "—".to_owned()
        } else {
            ryzyka.join("; ")
        };
        let koszty = pole(x, "koszty");
        l.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            pole_str(x, "rozwiazanie"),
            pole_i64(x, "punkty"),
            musi,
            pole_str(koszty, "licencje_rok"),
            pole_str(koszty, "praca"),
            ryzyka
        ));
    }
    l.push(String::new());
    l.push("## Funkcje i co je obsługuje".to_owned());
    l.push(String::new());
    l.push(format!(
        "| Funkcja | {} |",
        ROZWIAZANIA
            .iter()
            .map(|(_, v)| *v)
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    l.push(format!(
        "|---|{}",
        "---|".repeat(ROZWIAZANIA.len())
    ));
    let znak = |v: i64| -> &'static str {
        match v {
            2 => "✓",
            1 => "⚠",
            _ => "✗",
        }
    };
    let musi_glowne = lista_tekstow(pole(w, "musi"));
    for f in pole_arr(w, "musi").iter().chain(pole_arr(w, "fajnie").iter()) {
        let klucz = tekst_pythona(f);
        let opis = funkcja(&klucz).map(|x| x.opis).unwrap_or("");
        let sufiks = if musi_glowne.iter().any(|x| *x == klucz) {
            " (musi)"
        } else {
            ""
        };
        let kolumny = ROZWIAZANIA
            .iter()
            .map(|(r, _)| znak(wsparcie(&klucz, r)))
            .collect::<Vec<_>>()
            .join(" | ");
        l.push(format!("| {opis}{sufiks} | {kolumny} |"));
    }
    let mut uwagi: BTreeSet<String> = BTreeSet::new();
    for k in pole_arr(w, "ranking") {
        let x = pole(wyniki, &tekst_pythona(k));
        for u in lista_tekstow(pole(x, "uwagi")) {
            uwagi.insert(u);
        }
    }
    if !uwagi.is_empty() {
        l.push(String::new());
        l.push("Ograniczenia (⚠):".to_owned());
        for u in uwagi {
            l.push(format!("- {u}"));
        }
    }
    l.push(String::new());
    l.push("Punkty: 70 na start, −40 za każdą brakującą funkcję „musi”, −8 za każdą „musi” z ograniczeniami, +3/+6 za funkcje „fajnie”, korekty za częstotliwość użycia, istniejącą stronę i ryzyko odrzucenia w sklepie.".to_owned());
    l.push("Koszty licencji sprawdzone 2026-10-01; czas pracy to szacunek. Decyzja należy do właściciela.".to_owned());
    l.push(String::new());
    l.join("\n")
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_pozycyjna(dest: &str) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn akcja_opcji(flagi: &[&str], dest: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn podparser(prog: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn schemat_argumentow() -> Value {
    let szablon = podparser(
        "decyzja.py szablon",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy()]})],
    );
    let funkcje = podparser(
        "decyzja.py funkcje",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy()]})],
    );
    let ocen = podparser(
        "decyzja.py ocen",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("potrzeby")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--out"], "out"),
                    akcja_flaga(&["--json"], "json")
                ]
            }),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "decyzja.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "szablon", "aliasy": [], "pomoc": null, "parser": szablon},
                        {"nazwa": "funkcje", "aliasy": [], "pomoc": null, "parser": funkcje},
                        {"nazwa": "ocen", "aliasy": [], "pomoc": null, "parser": ocen}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [akcja_pomocy()]
            }
        ]
    })
}

fn uruchom_pola(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    match cmd {
        "szablon" => {
            wypisz_stdout(SZABLON);
            Ok(0)
        }
        "funkcje" => {
            for f in FUNKCJE {
                let wsp: Vec<String> = f
                    .wsparcie
                    .iter()
                    .map(|(r, v)| format!("{r}:{v}"))
                    .collect();
                let mut linia = format!(
                    "{:<22} {}  [{}]",
                    f.klucz,
                    f.opis,
                    wsp.join(", ")
                );
                if !f.uwaga.is_empty() {
                    linia.push_str(&format!("  ({})", f.uwaga));
                }
                wypisz_stdout(&format!("{linia}\n"));
            }
            Ok(0)
        }
        "ocen" => {
            let sciezka_arg = pola
                .get("potrzeby")
                .and_then(Value::as_str)
                .unwrap_or("");
            let sciezka = system::pathlib(OsStr::new(sciezka_arg));
            let tekst = przenosne::czytaj_tekst(&sciezka, Kodowanie::Utf8, 10)
                .map_err(z_rdzenia)?;
            let wartosc = yaml::parsuj(&tekst)
                .map_err(|e| blad_inny(format!("Traceback (most recent call last):\n  yaml.YAMLError: {e}\n")))?;
            let p = if prawdziwa(&wartosc) {
                wartosc
            } else {
                Value::Object(Map::new())
            };
            let w = ocen(&p)?;
            let md = raport_md(&w);
            let out_arg = pola.get("out").and_then(Value::as_str).filter(|s| !s.is_empty());
            if let Some(out_arg) = out_arg {
                let out = system::pathlib(OsStr::new(out_arg));
                std::fs::create_dir_all(&out).map_err(|e| blad_inny(e.to_string()))?;
                let rekom = zlacz(&out, "REKOMENDACJA.md");
                ml::zapisz(&rekom, &md).map_err(z_rdzenia)?;
                let decyzja = zlacz(&out, "decyzja.json");
                let json_tekst = dumps(&w, false, false, Some(2));
                ml::zapisz(&decyzja, &json_tekst).map_err(z_rdzenia)?;
                let sciezka_posix = rekom.to_string_lossy().replace('\\', "/");
                let rozwiazanie = pole_str(
                    pole(pole(&w, "wyniki"), pole_str(&w, "rekomendacja")),
                    "rozwiazanie",
                );
                wypisz_stderr(&format!("✓ {sciezka_posix}: {rozwiazanie}\n"));
            }
            let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
            if json {
                wypisz_stdout(&format!("{}\n", dumps(&w, false, false, Some(2))));
            } else {
                wypisz_stdout(&format!("{md}\n"));
            }
            Ok(0)
        }
        _ => Ok(2),
    }
}

/// Uruchamia `decyzja.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_stderr(&format!("✗ {blad}\n"));
            return 1;
        }
    };
    match uruchom_pola(&pola) {
        Ok(kod) => kod,
        Err(BladSkryptu::SystemExit(msg)) => {
            wypisz_stderr(&format!("{msg}\n"));
            1
        }
        Err(BladSkryptu::Inny(msg)) => {
            wypisz_stderr(&msg);
            if !msg.ends_with('\n') {
                wypisz_stderr("\n");
            }
            1
        }
    }
}
