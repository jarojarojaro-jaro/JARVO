//! Rejestr zgód właściciela na płatności (`<dane>/jarvo/state/zgody-platnosci.json`): format, zasady ważności
//! i prośba agenta. Panel zapisuje kliknięcie właściciela, a Komputer sprawdza je przed zapłatą, więc obie strony
//! muszą tak samo rozumieć każdy wpis.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use crate::json::{dumps, wartosc_cyfry, zaokraglij};
use crate::przenosne::{self, Blokada, Zamek};
use crate::system;

pub const WAZNOSC_PLATNOSCI_S: f64 = 30.0 * 60.0;
/// Po pierwszym kliknięciu płatności: czas na dokończenie tej samej (np. 3-D Secure).
pub const DOKONCZENIE_PLATNOSCI_S: f64 = 5.0 * 60.0;
pub const PLIK_PLATNOSCI: &str = "jarvo/state/zgody-platnosci.json";
/// Domeny, które przyjmują pieniądze za wiele sklepów: zgoda na taką domenę objęłaby każdy z nich.
pub const POSREDNICY: &[&str] = &[
    "checkout.stripe.com",
    "buy.stripe.com",
    "paypal.com",
    "pay.google.com",
    "secure.payu.com",
    "payu.com",
    "przelewy24.pl",
    "tpay.com",
    "paddle.com",
    "paddle.net",
    "lemonsqueezy.com",
    "gumroad.com",
    "paynow.pl",
    "dotpay.pl",
    "bluemedia.pl",
    "autopay.pl",
    "revolut.com",
    "klarna.com",
    "adyen.com",
    "checkout.com",
];

static ODBIORCA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+\z").expect("wzór odbiorcy")
});

/// Prośba o zgodę na płatność w wiadomości agenta: `[[zgoda-platnosc: <kwota> | <domena sklepu>]]`.
static PROSBA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\[\[zgoda-platnosc:[\s\x1c-\x1f]*([^|\]\n]{1,120}?)[\s\x1c-\x1f]*",
        r"\|[\s\x1c-\x1f]*([^|\]\s\x1c-\x1f]{4,253})[\s\x1c-\x1f]*\]\]"
    ))
    .expect("wzór prośby o płatność")
});

pub(crate) type Zgoda = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BladRejestru {
    /// Treść rejestru, której nie wolno użyć.
    Wartosc(&'static str),
    System(String),
}

impl fmt::Display for BladRejestru {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BladRejestru::Wartosc(tekst) => tekst,
            BladRejestru::System(tekst) => tekst,
        })
    }
}

impl std::error::Error for BladRejestru {}

/// Chwila z JSON-a: liczba w zakresie [0, 1e12).
pub fn czas(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|t| czas_poprawny(*t)),
        _ => None,
    }
}

pub fn czas_poprawny(t: f64) -> bool {
    (0.0..1e12).contains(&t)
}

pub fn wartosc_czasu(sek: f64) -> Value {
    Number::from_f64(sek).map_or(Value::Null, Value::Number)
}

pub fn plik(dane: &Path) -> PathBuf {
    dane.join(PLIK_PLATNOSCI)
}

pub fn odbiorca_poprawny(odbiorca: &str) -> bool {
    (4..=253).contains(&odbiorca.len()) && ODBIORCA.is_match(odbiorca)
}

/// Domena małymi literami i bez `www.`.
pub fn odbiorca_z_tekstu(odbiorca: &str) -> String {
    let mut domena = system::py_strip(odbiorca).to_lowercase();
    if domena.starts_with("www.") {
        domena.drain(..4);
    }
    domena
}

/// Czy zgoda dla `sklep` obejmuje `domena`: ta sama domena albo jej poddomena.
pub fn sklep_obejmuje(sklep: &str, domena: &str) -> bool {
    domena
        .strip_suffix(sklep)
        .is_some_and(|przed| przed.is_empty() || przed.ends_with('.'))
}

pub fn posrednik(domena: &str) -> bool {
    POSREDNICY.iter().any(|d| sklep_obejmuje(d, domena))
}

fn ma_cyfre(kwota: &str) -> bool {
    kwota.chars().any(|c| wartosc_cyfry(c).is_some())
}

/// Kwota i odbiorca z jedynej prośby w wiadomości agenta.
pub fn prosba(tekst: &str) -> Option<(String, String)> {
    let cap = PROSBA.captures(tekst)?;
    if tekst.matches("[[zgoda-platnosc:").count() != 1 {
        return None;
    }
    let kwota = system::py_split(cap.get(1)?.as_str()).collect::<Vec<_>>().join(" ");
    let odbiorca = odbiorca_z_tekstu(cap.get(2)?.as_str());
    (odbiorca_poprawny(&odbiorca) && ma_cyfre(&kwota)).then_some((kwota, odbiorca))
}

pub fn poprawna(z: &Zgoda) -> bool {
    let napis = |v: Option<&Value>| matches!(v, Some(Value::String(s)) if !system::py_strip(s).is_empty());
    if !["id", "zrodlo", "kwota", "odbiorca"].iter().all(|k| napis(z.get(*k)))
        || z.contains_key("adresat") && !napis(z.get("adresat"))
    {
        return false;
    }
    let (Some(start), Some(koniec)) = (z.get("utworzona").and_then(czas), z.get("wazna_do").and_then(czas)) else {
        return false;
    };
    if !(start <= koniec && koniec <= zaokraglij(start + WAZNOSC_PLATNOSCI_S, 3)) {
        return false;
    }
    let kwota = z["kwota"].as_str().unwrap_or("");
    if !odbiorca_poprawny(z["odbiorca"].as_str().unwrap_or("")) || kwota.chars().count() > 120 || !ma_cyfre(kwota) {
        return false;
    }
    let (Some(Value::String(uzyta_przez)), None | Some(Value::Bool(_)), Some(uzyta_at)) =
        (z.get("uzyta_przez"), z.get("zlecenie"), z.get("uzyta_at"))
    else {
        return false;
    };
    if let Some(odmowa) = z.get("odmowa_at") {
        return czas(odmowa).is_some_and(|t| t >= start)
            && koniec == start
            && uzyta_at.is_null()
            && uzyta_przez.is_empty()
            && z.get("zlecenie") == Some(&Value::Bool(false));
    }
    if koniec == start {
        return false;
    }
    if uzyta_at.is_null() {
        return uzyta_przez.is_empty();
    }
    czas(uzyta_at).is_some_and(|uzyta| {
        zaokraglij(start, 3) <= uzyta && uzyta <= koniec && koniec <= uzyta + DOKONCZENIE_PLATNOSCI_S + 0.001
    })
}

/// Wszystkie zgody; jeden zły albo powtórzony wpis odrzuca cały rejestr. `parsuj` musi odrzucać powtórzone pola.
pub fn odczytaj<E: From<BladRejestru>>(
    dane: &Path,
    parsuj: impl FnOnce(&str) -> Result<Value, E>,
) -> Result<Vec<Zgoda>, E> {
    let bajty = match std::fs::read(plik(dane)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(BladRejestru::System(e.to_string()).into()),
    };
    let zly_rejestr = || BladRejestru::Wartosc("Niepoprawny rejestr zgód płatności");
    let tekst = String::from_utf8(bajty).map_err(|_| zly_rejestr())?;
    let Value::Object(mut mapa) = parsuj(&przenosne::nowe_linie(&tekst))? else {
        return Err(zly_rejestr().into());
    };
    if !matches!(mapa.get("wersja"), Some(Value::Number(n)) if n.as_i64() == Some(1)) {
        return Err(zly_rejestr().into());
    }
    let Some(Value::Array(lista)) = mapa.remove("zgody") else {
        return Err(zly_rejestr().into());
    };
    let mut wynik = Vec::with_capacity(lista.len());
    for v in lista {
        match v {
            Value::Object(z) if poprawna(&z) => wynik.push(z),
            _ => return Err(BladRejestru::Wartosc("Niepoprawna lub powtórzona zgoda na płatność").into()),
        }
    }
    for pole in ["id", "zrodlo"] {
        let rozne: HashSet<&str> = wynik.iter().filter_map(|z| z[pole].as_str()).collect();
        if rozne.len() != wynik.len() {
            return Err(BladRejestru::Wartosc("Niepoprawna lub powtórzona zgoda na płatność").into());
        }
    }
    Ok(wynik)
}

/// Treść pliku rejestru.
pub fn tresc(zgody: &[Zgoda]) -> String {
    let lista = zgody.iter().cloned().map(Value::Object).collect();
    let mapa = Map::from_iter([
        ("wersja".to_owned(), Value::from(1)),
        ("zgody".to_owned(), Value::Array(lista)),
    ]);
    let tekst = dumps(&Value::Object(mapa), false, false, Some(1));
    if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst
    }
}

/// Blokada rejestru między panelem a Komputerem.
pub fn blokada(dane: &Path) -> Result<Blokada, BladRejestru> {
    let plik = plik(dane);
    if let Some(katalog) = plik.parent() {
        std::fs::create_dir_all(katalog).map_err(|e| BladRejestru::System(e.to_string()))?;
    }
    Zamek::new(&plik.with_extension("lock"), true)
        .zajmij(&mut || Ok(()))
        .map_err(|e| BladRejestru::System(e.to_string()))
}

pub fn ze_zrodla(zgody: Vec<Zgoda>, zrodlo: &str) -> Option<Zgoda> {
    zgody
        .into_iter()
        .find(|z| !zrodlo.is_empty() && z.get("zrodlo").and_then(Value::as_str) == Some(zrodlo))
}

/// Nieużyte zgody w terminie, z adresatem i bez nowszej decyzji dla tego sklepu ani jego poddomeny.
pub fn aktywne(zgody: &[Zgoda], teraz: f64) -> Vec<Zgoda> {
    let mut nowsze: HashSet<&str> = HashSet::new();
    let mut wynik = Vec::new();
    for z in zgody.iter().rev() {
        let sklep = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        if !nowsze.insert(sklep) {
            continue;
        }
        let (od, kres) = (z.get("utworzona").and_then(czas), z.get("wazna_do").and_then(czas));
        let aktywna = z.get("zlecenie") == Some(&Value::Bool(true))
            && matches!(z.get("adresat"), Some(Value::String(s)) if !s.is_empty())
            && z.get("uzyta_at") == Some(&Value::Null)
            && od.is_some_and(|od| od <= teraz)
            && kres.is_some_and(|kres| teraz < kres);
        let poddomena = sklep.match_indices('.').any(|(i, _)| nowsze.contains(&sklep[i + 1..]));
        if aktywna && !poddomena && !posrednik(sklep) {
            wynik.push(z.clone());
        }
    }
    wynik.reverse();
    wynik
}

/// Po podmianie pliku utrwala wpis katalogu, żeby zgoda nie zniknęła ani nie wróciła po zaniku zasilania (POSIX).
pub fn utrwal_katalog(plik: &Path) -> Result<(), BladRejestru> {
    #[cfg(unix)]
    {
        let katalog = plik
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::File::open(katalog)
            .and_then(|f| f.sync_all())
            .map_err(|e| BladRejestru::System(e.to_string()))?;
    }
    #[cfg(not(unix))]
    let _ = plik;
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;

    fn wpis(zmiany: Value) -> Zgoda {
        let Value::Object(mut z) = json!({
            "id": "a", "zrodlo": "w:1", "kwota": "49 zł", "odbiorca": "sklep.pl", "adresat": "jarvo", "zlecenie": true,
            "utworzona": 100.0, "wazna_do": 1900.0, "uzyta_przez": "", "uzyta_at": null
        }) else {
            unreachable!()
        };
        if let Value::Object(zmiany) = zmiany {
            z.extend(zmiany);
        }
        z
    }

    #[test]
    fn poprawna_pilnuje_kazdego_pola() {
        for (dobry, zmiany) in [
            (true, json!({})),
            (true, json!({"zlecenie": false, "wazna_do": 100.5})),
            (true, json!({"uzyta_at": 200.0, "uzyta_przez": "b", "wazna_do": 500.0})),
            (true, json!({"odmowa_at": 101.0, "wazna_do": 100.0, "zlecenie": false})),
            (false, json!({"id": " "})),
            (false, json!({"adresat": ""})),
            (false, json!({"kwota": "dużo"})),
            (false, json!({"kwota": "1".repeat(121)})),
            (false, json!({"odbiorca": "Sklep.pl"})),
            (false, json!({"odbiorca": "sklep"})),
            (false, json!({"wazna_do": 1900.01})),
            (false, json!({"wazna_do": 100.0})),
            (false, json!({"utworzona": "100"})),
            (false, json!({"utworzona": -1})),
            (false, json!({"uzyta_przez": "b"})),
            (false, json!({"uzyta_at": 200.0, "uzyta_przez": "b"})),
            (false, json!({"zlecenie": 1})),
            (false, json!({"odmowa_at": 101.0, "wazna_do": 100.0})),
        ] {
            assert_eq!(poprawna(&wpis(zmiany.clone())), dobry, "{zmiany}");
        }
        let mut bez_uzycia = wpis(json!({}));
        bez_uzycia.remove("uzyta_at");
        assert!(!poprawna(&bez_uzycia));
    }

    #[test]
    fn odczyt_odrzuca_caly_rejestr_przez_jeden_zly_wpis() {
        let dom = Katalog::nowy();
        let odczyt = || {
            odczytaj(dom.sciezka(), |t| {
                serde_json::from_str(t).map_err(|_| BladRejestru::Wartosc("json"))
            })
        };
        assert_eq!(odczyt(), Ok(vec![]));
        let plik = plik(dom.sciezka());
        std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
        let drugi = wpis(json!({"id": "b", "zrodlo": "w:2"}));
        let dobre = vec![wpis(json!({})), drugi];
        std::fs::write(&plik, tresc(&dobre)).unwrap();
        assert_eq!(odczyt(), Ok(dobre));
        let zly = BladRejestru::Wartosc("Niepoprawna lub powtórzona zgoda na płatność");
        for drugi in [
            json!({"zrodlo": "w:2"}),
            json!({"id": "b"}),
            json!({"id": "b", "zrodlo": "w:2", "kwota": ""}),
        ] {
            std::fs::write(&plik, tresc(&[wpis(json!({})), wpis(drugi.clone())])).unwrap();
            assert_eq!(odczyt(), Err(zly.clone()), "{drugi}");
        }
        for (tekst, blad) in [
            (r#"{"wersja": 2, "zgody": []}"#, "Niepoprawny rejestr zgód płatności"),
            (r#"{"wersja": 1}"#, "Niepoprawny rejestr zgód płatności"),
            ("[]", "Niepoprawny rejestr zgód płatności"),
            ("{", "json"),
        ] {
            std::fs::write(&plik, tekst).unwrap();
            assert_eq!(odczyt(), Err(BladRejestru::Wartosc(blad)), "{tekst}");
        }
    }

    #[test]
    fn prosba_jest_jedna_z_kwota_i_domena() {
        let para = |k: &str, o: &str| Some((k.to_owned(), o.to_owned()));
        for (tekst, wynik) in [
            (
                "Kup: [[zgoda-platnosc: 49  zł | WWW.Sklep.pl ]]",
                para("49 zł", "sklep.pl"),
            ),
            ("[[zgoda-platnosc:٤٩ zł|a.sklep.pl]]", para("٤٩ zł", "a.sklep.pl")),
            ("[[zgoda-platnosc: ² zł | sklep.pl]]", None),
            ("[[zgoda-platnosc: 49 zł | sklep]]", None),
            ("[[zgoda-platnosc: 49 zł | https://sklep.pl]]", None),
            ("[[zgoda-platnosc: 1 zł | a.pl]] [[zgoda-platnosc: 2 zł | b.pl]]", None),
            ("bez prośby", None),
        ] {
            assert_eq!(prosba(tekst), wynik, "{tekst}");
        }
    }

    #[test]
    fn domena_sklepu_i_posrednika() {
        for (sklep, domena, obejmuje) in [
            ("sklep.pl", "sklep.pl", true),
            ("sklep.pl", "kasa.sklep.pl", true),
            ("sklep.pl", "zlysklep.pl", false),
            ("kasa.sklep.pl", "sklep.pl", false),
        ] {
            assert_eq!(sklep_obejmuje(sklep, domena), obejmuje, "{sklep} {domena}");
        }
        assert!(posrednik("paypal.com") && posrednik("www.paypal.com"));
        assert!(!posrednik("niepaypal.com") && !posrednik("stripe.com"));
    }

    #[test]
    fn aktywna_jest_tylko_najnowsza_nieuzyta_zgoda_na_sklep() {
        let ids = |zgody: &[Zgoda], teraz: f64| -> Vec<String> {
            aktywne(zgody, teraz)
                .iter()
                .map(|z| z["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(&[wpis(json!({}))], 100.0), ["a"]);
        assert!(ids(&[wpis(json!({}))], 99.0).is_empty());
        assert!(ids(&[wpis(json!({}))], 1900.0).is_empty());
        for zmiany in [
            json!({"zlecenie": false}),
            json!({"adresat": ""}),
            json!({"uzyta_at": 150.0}),
            json!({"odbiorca": "paypal.com"}),
        ] {
            assert!(ids(&[wpis(zmiany.clone())], 200.0).is_empty(), "{zmiany}");
        }
        let odmowa = wpis(json!({"id": "b", "zlecenie": false}));
        assert!(ids(&[wpis(json!({})), odmowa.clone()], 200.0).is_empty());
        let poddomena = wpis(json!({"id": "c", "odbiorca": "kasa.sklep.pl"}));
        assert!(ids(&[poddomena.clone(), odmowa.clone()], 200.0).is_empty());
        assert_eq!(ids(&[odmowa, poddomena], 200.0), ["c"]);
    }
}
