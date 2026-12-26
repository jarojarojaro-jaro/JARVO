//! Planer: czy test albo kampania przy danym budżecie coś rozstrzygnie i co przyniesie.
//!
//! Logika bez Pythona dla `jarvo skrypt planer`: liczebność testu dwóch proporcji i dwóch
//! częstości Poissona (alfa 0,05 dwustronnie, moc 80%), prognoza wyświetleń, kliknięć, konwersji i kosztów oraz
//! raporty i kody wyjścia CLI (parser argparse buduje tymczasowe wiązanie PyO3).

use std::fmt::Write as _;

use serde_json::{Map, Number, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, repr_float};

/// `Z = 1.959964 + 0.841621`: alfa 0,05 dwustronnie i moc 80%.
pub(crate) const Z: f64 = 1.959964 + 0.841621;

/// Jednostka wyniku dla każdej metryki.
pub(crate) const METR: [(&str, &str); 4] = [
    ("hook", "wyświetleń"),
    ("ctr", "wyświetleń"),
    ("cvr", "kliknięć"),
    ("cpa", "konwersji"),
];

/// Opis z dokumentacji modułu; ta sama treść trafia do pomocy CLI.
pub(crate) const OPIS_CLI: &str = concat!(
    "Planer: czy test albo kampania przy danym budżecie coś rozstrzygnie i co przyniesie.\n",
    "\n",
    "  jarvo skrypt planer test --metryka hook --warianty 5 --budzet-dzienny 100 --dni 5 --bazowa 0.25 --roznica 0.2\n",
    "  jarvo skrypt planer test --metryka cpa  --warianty 3 --budzet-dzienny 150 --dni 7 --cpa 40 --roznica 0.3\n",
    "  jarvo skrypt planer prognoza --budzet 1500 --dni 14 --cpm 20 --ctr 0.012 --cvr 0.04\n",
    "\n",
    "Założenia (CPM, CTR, CVR) podawaj z eksportu konta klienta albo oznacz jako założenie.\n",
    "Liczebność: test dwóch proporcji / dwóch częstości Poissona, alfa 0,05 (dwustronnie), moc 80%.\n",
    "Kod wyjścia: 0 = test wykonalny w czasie, 1 = niewykonalny (z rekomendacją), 2 = złe dane. --json dla maszyn."
);

/// Schemat parsera CLI `jarvo skrypt planer` dla `jarvo_argumenty::parsuj_skrypt`.
pub fn schemat_cli() -> Value {
    let pomoc = json!({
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
    });
    let flaga_json = json!({
        "flagi": ["--json"],
        "dest": "json",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    });
    let test = json!({
        "skrypt": true,
        "prog": "jarvo skrypt planer test",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                pomoc.clone(),
                {
                    "flagi": ["--metryka"],
                    "dest": "metryka",
                    "nargs": null,
                    "metavar": null,
                    "wybory": ["hook", "ctr", "cvr", "cpa"],
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                },
                {
                    "flagi": ["--warianty"],
                    "dest": "warianty",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "int",
                    "domyslna": null
                },
                {
                    "flagi": ["--budzet-dzienny"],
                    "dest": "budzet_dzienny",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--dni"],
                    "dest": "dni",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "int",
                    "domyslna": null
                },
                {
                    "flagi": ["--cpm"],
                    "dest": "cpm",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": 20.0
                },
                {
                    "flagi": ["--bazowa"],
                    "dest": "bazowa",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--ctr"],
                    "dest": "ctr",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--cpa"],
                    "dest": "cpa",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--roznica"],
                    "dest": "roznica",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": "względna różnica do wykrycia (0.2 = 20%%)",
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": 0.2
                },
                flaga_json.clone()
            ]
        }]
    });
    let prognoza = json!({
        "skrypt": true,
        "prog": "jarvo skrypt planer prognoza",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                pomoc.clone(),
                {
                    "flagi": ["--budzet"],
                    "dest": "budzet",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--dni"],
                    "dest": "dni",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "int",
                    "domyslna": null
                },
                {
                    "flagi": ["--cpm"],
                    "dest": "cpm",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": 20.0
                },
                {
                    "flagi": ["--ctr"],
                    "dest": "ctr",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                {
                    "flagi": ["--cvr"],
                    "dest": "cvr",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "float",
                    "domyslna": null
                },
                flaga_json
            ]
        }]
    });
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt planer",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "tryb",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "test", "aliasy": [], "pomoc": null, "parser": test},
                        {"nazwa": "prognoza", "aliasy": [], "pomoc": null, "parser": prognoza}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {"tytul": "options", "akcje": [pomoc]}
        ]
    })
}

fn dziel(a: f64, b: f64) -> Result<f64, Blad> {
    if b == 0.0 {
        return Err(Blad::komunikat(Rodzaj::ZeroDzielenie, "float division by zero"));
    }
    Ok(a / b)
}

fn logarytm(stosunek: f64) -> Result<f64, Blad> {
    if stosunek <= 0.0 {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "math domain error"));
    }
    Ok(stosunek.ln())
}

fn round_places(x: f64, miejsca: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{:.*}", miejsca, x).parse().unwrap_or(x)
}

fn round_int(x: f64) -> Result<i64, Blad> {
    if x.is_nan() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float NaN to integer",
        ));
    }
    if x.is_infinite() {
        return Err(Blad::komunikat(
            Rodzaj::Przekroczenie,
            "cannot convert float infinity to integer",
        ));
    }
    Ok(x.round_ties_even() as i64)
}

fn math_ceil(x: f64) -> Result<i64, Blad> {
    if x.is_nan() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float NaN to integer",
        ));
    }
    if x.is_infinite() {
        return Err(Blad::komunikat(
            Rodzaj::Przekroczenie,
            "cannot convert float infinity to integer",
        ));
    }
    Ok(x.ceil() as i64)
}

fn liczba_zmienna(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Liczba z argumentu Pythona z zachowaniem typu w JSON (int zostaje int, float zostaje float).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Liczba {
    /// Wartość całkowita.
    Calkowita(i64),
    /// Wartość zmiennoprzecinkowa.
    Zmienna(f64),
}

impl Liczba {
    /// Wartość jako `float` do obliczeń.
    pub(crate) fn jako_f64(self) -> f64 {
        match self {
            Liczba::Calkowita(i) => i as f64,
            Liczba::Zmienna(f) => f,
        }
    }

    /// Wartość w wyniku JSON z zachowanym typem.
    pub(crate) fn do_json(self) -> Value {
        match self {
            Liczba::Calkowita(i) => Value::from(i),
            Liczba::Zmienna(f) => liczba_zmienna(f),
        }
    }
}

/// Liczebność na wariant dla dwóch proporcji: `Z ** 2 * (p1*(1-p1) + p2*(1-p2)) / (p2-p1) ** 2`.
pub(crate) fn n_proporcje(p1: f64, p2: f64) -> Result<f64, Blad> {
    let licznik = Z.powf(2.0) * (p1 * (1.0 - p1) + p2 * (1.0 - p2));
    dziel(licznik, (p2 - p1).powf(2.0))
}

/// Liczebność na wariant dla dwóch częstości Poissona: `2 * (Z / log(stosunek)) ** 2`.
pub(crate) fn n_poisson(stosunek: f64) -> Result<f64, Blad> {
    let log = logarytm(stosunek)?;
    let iloraz = dziel(Z, log)?;
    Ok(2.0 * iloraz.powf(2.0))
}

/// Pola obiektu przekazywanego do `test` (w Pythonie `argparse.Namespace` albo dowolny obiekt z atrybutami).
pub(crate) trait PolaTestu {
    /// Błąd odczytu pola (w wiązaniu wyjątek Pythona, w rdzeniu `Blad`).
    type Blad;

    /// `a.warianty`
    fn warianty(&self) -> Result<i64, Self::Blad>;
    /// `a.budzet_dzienny`
    fn budzet_dzienny(&self) -> Result<f64, Self::Blad>;
    /// `a.metryka`
    fn metryka(&self) -> Result<String, Self::Blad>;
    /// `a.cpa`
    fn cpa(&self) -> Result<Option<f64>, Self::Blad>;
    /// `a.bazowa`
    fn bazowa(&self) -> Result<Option<f64>, Self::Blad>;
    /// `a.roznica`
    fn roznica(&self) -> Result<f64, Self::Blad>;
    /// `a.cpm`
    fn cpm(&self) -> Result<f64, Self::Blad>;
    /// `a.ctr`
    fn ctr(&self) -> Result<Option<f64>, Self::Blad>;
    /// `a.dni`
    fn dni(&self) -> Result<i64, Self::Blad>;
}

/// Pola obiektu przekazywanego do `prognoza`.
pub(crate) trait PolaPrognozy {
    /// Błąd odczytu pola.
    type Blad;

    /// `a.budzet`
    fn budzet(&self) -> Result<Liczba, Self::Blad>;
    /// `a.cpm`
    fn cpm(&self) -> Result<Liczba, Self::Blad>;
    /// `a.dni`
    fn dni(&self) -> Result<i64, Self::Blad>;
    /// `a.ctr`
    fn ctr(&self) -> Result<Option<f64>, Self::Blad>;
    /// `a.cvr`
    fn cvr(&self) -> Result<Option<f64>, Self::Blad>;
}

/// Pola wywołania `test` w CLI i w testach rdzenia.
#[derive(Debug, Clone)]
pub struct TestParametry {
    /// Metryka: `hook`, `ctr`, `cvr` albo `cpa`.
    pub metryka: String,
    /// Liczba wariantów.
    pub warianty: i64,
    /// Budżet dzienny w złotych.
    pub budzet_dzienny: f64,
    /// Planowana liczba dni.
    pub dni: i64,
    /// CPM (domyślnie 20.0).
    pub cpm: f64,
    /// Bazowy wskaźnik (dla metryk innych niż `cpa`).
    pub bazowa: Option<f64>,
    /// Bazowy CTR (dla `cvr`).
    pub ctr: Option<f64>,
    /// Bazowy koszt wyniku (dla `cpa`).
    pub cpa: Option<f64>,
    /// Względna różnica do wykrycia.
    pub roznica: f64,
}

impl PolaTestu for TestParametry {
    type Blad = Blad;

    fn warianty(&self) -> Result<i64, Blad> {
        Ok(self.warianty)
    }

    fn budzet_dzienny(&self) -> Result<f64, Blad> {
        Ok(self.budzet_dzienny)
    }

    fn metryka(&self) -> Result<String, Blad> {
        Ok(self.metryka.clone())
    }

    fn cpa(&self) -> Result<Option<f64>, Blad> {
        Ok(self.cpa)
    }

    fn bazowa(&self) -> Result<Option<f64>, Blad> {
        Ok(self.bazowa)
    }

    fn roznica(&self) -> Result<f64, Blad> {
        Ok(self.roznica)
    }

    fn cpm(&self) -> Result<f64, Blad> {
        Ok(self.cpm)
    }

    fn ctr(&self) -> Result<Option<f64>, Blad> {
        Ok(self.ctr)
    }

    fn dni(&self) -> Result<i64, Blad> {
        Ok(self.dni)
    }
}

/// Pola wywołania `prognoza` w CLI i w testach rdzenia.
#[derive(Debug, Clone)]
pub struct PrognozaParametry {
    /// Budżet kampanii.
    pub budzet: Liczba,
    /// Liczba dni.
    pub dni: i64,
    /// CPM (domyślnie 20.0).
    pub cpm: Liczba,
    /// CTR (opcjonalny).
    pub ctr: Option<f64>,
    /// CVR (opcjonalny).
    pub cvr: Option<f64>,
}

impl PolaPrognozy for PrognozaParametry {
    type Blad = Blad;

    fn budzet(&self) -> Result<Liczba, Blad> {
        Ok(self.budzet)
    }

    fn cpm(&self) -> Result<Liczba, Blad> {
        Ok(self.cpm)
    }

    fn dni(&self) -> Result<i64, Blad> {
        Ok(self.dni)
    }

    fn ctr(&self) -> Result<Option<f64>, Blad> {
        Ok(self.ctr)
    }

    fn cvr(&self) -> Result<Option<f64>, Blad> {
        Ok(self.cvr)
    }
}

fn pole<'a>(pola: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    pola.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned()))
}

fn pole_tekst(pola: &Map<String, Value>, klucz: &str) -> Result<String, Blad> {
    pole(pola, klucz)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("pole {klucz}: oczekiwano napisu")))
}

fn pole_f64(pola: &Map<String, Value>, klucz: &str) -> Result<f64, Blad> {
    pole(pola, klucz)?
        .as_f64()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("pole {klucz}: oczekiwano liczby")))
}

fn pole_i64(pola: &Map<String, Value>, klucz: &str) -> Result<i64, Blad> {
    match pole(pola, klucz)? {
        Value::Number(liczba) => liczba
            .as_i64()
            .or_else(|| liczba.as_u64().and_then(|u| i64::try_from(u).ok()))
            .ok_or_else(|| Blad::komunikat(Rodzaj::Przekroczenie, format!("pole {klucz}: liczba poza zakresem"))),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("pole {klucz}: oczekiwano liczby całkowitej"),
        )),
    }
}

fn pole_opcjonalne_f64(pola: &Map<String, Value>, klucz: &str) -> Result<Option<f64>, Blad> {
    match pole(pola, klucz)? {
        Value::Null => Ok(None),
        wartosc => wartosc
            .as_f64()
            .map(Some)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("pole {klucz}: oczekiwano liczby"))),
    }
}

/// Pola `test` z wyniku `jarvo_argumenty::parsuj_skrypt`.
pub fn parametry_testu_z_pol(pola: &Map<String, Value>) -> Result<TestParametry, Blad> {
    Ok(TestParametry {
        metryka: pole_tekst(pola, "metryka")?,
        warianty: pole_i64(pola, "warianty")?,
        budzet_dzienny: pole_f64(pola, "budzet_dzienny")?,
        dni: pole_i64(pola, "dni")?,
        cpm: pole_f64(pola, "cpm")?,
        bazowa: pole_opcjonalne_f64(pola, "bazowa")?,
        ctr: pole_opcjonalne_f64(pola, "ctr")?,
        cpa: pole_opcjonalne_f64(pola, "cpa")?,
        roznica: pole_f64(pola, "roznica")?,
    })
}

/// Pola `prognoza` z wyniku `jarvo_argumenty::parsuj_skrypt`.
pub fn parametry_prognozy_z_pol(pola: &Map<String, Value>) -> Result<PrognozaParametry, Blad> {
    Ok(PrognozaParametry {
        budzet: Liczba::Zmienna(pole_f64(pola, "budzet")?),
        dni: pole_i64(pola, "dni")?,
        cpm: Liczba::Zmienna(pole_f64(pola, "cpm")?),
        ctr: pole_opcjonalne_f64(pola, "ctr")?,
        cvr: pole_opcjonalne_f64(pola, "cvr")?,
    })
}

/// Moc testu: czy przy budżecie i liczbie wariantów da się rozstrzygnąć różnicę w planowanym czasie.
pub(crate) fn test<P: PolaTestu>(a: &P) -> Result<Value, P::Blad>
where
    P::Blad: From<Blad>,
{
    let warianty = a.warianty()?;
    if warianty < 2 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "test wymaga ≥ 2 wariantów (pojedynczą reklamę planuj jako kampanię: `prognoza`)",
        )
        .into());
    }
    let budzet_dzienny = a.budzet_dzienny()?;
    let na_wariant_dzien = dziel(budzet_dzienny, warianty as f64)?;
    let metryka = a.metryka()?;
    let (potrzeba, dziennie) = if metryka == "cpa" {
        let cpa = match a.cpa()? {
            Some(x) if x != 0.0 => x,
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "--cpa (bazowy koszt wyniku) wymagany dla metryki cpa",
                )
                .into());
            }
        };
        let potrzeba = n_poisson(1.0 + a.roznica()?)?;
        let dziennie = dziel(na_wariant_dzien, cpa)?;
        (potrzeba, dziennie)
    } else {
        let bazowa = match a.bazowa()? {
            Some(x) if x != 0.0 => x,
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "--bazowa (bazowy wskaźnik, np. 0.25 dla hook rate) wymagany",
                )
                .into());
            }
        };
        let potrzeba = n_proporcje(bazowa, bazowa * (1.0 + a.roznica()?))?;
        let wysw = dziel(na_wariant_dzien, a.cpm()?)? * 1000.0;
        let dziennie = if metryka == "hook" || metryka == "ctr" {
            wysw
        } else {
            let ctr = match a.ctr()? {
                Some(x) if x != 0.0 => x,
                _ => 0.01,
            };
            wysw * ctr
        };
        (potrzeba, dziennie)
    };
    let dni_potrzeba = if dziennie > 0.0 {
        dziel(potrzeba, dziennie)?
    } else {
        f64::INFINITY
    };
    let dni = a.dni()?;
    let koszt = dni_potrzeba * a.budzet_dzienny()?;
    let wykonalny = dni_potrzeba <= dni as f64;
    let mut rekomendacje = Vec::new();
    if !wykonalny {
        if warianty > 2 {
            let dni_dwa = math_ceil(dziel(dni_potrzeba * 2.0, warianty as f64)?)?;
            rekomendacje.push(format!("mniej wariantów: przy 2 potrzeba ~{dni_dwa} dni"));
        }
        let tansza = match metryka.as_str() {
            "cpa" => Some("cvr/ctr"),
            "cvr" => Some("ctr"),
            "ctr" => Some("hook (jeśli wideo)"),
            _ => None,
        };
        if let Some(tansza) = tansza {
            rekomendacje.push(format!(
                "tańsza metryka: {tansza}, a {metryka} potwierdzić tylko na zwycięzcy"
            ));
        }
        let budzet_dzienny = math_ceil(dziel(koszt, dni as f64)?)?;
        rekomendacje.push(format!(
            "większa różnica do wykrycia albo budżet ~{budzet_dzienny} zł/dzień na {dni} dni"
        ));
    }
    let potrzeba_na_wariant = math_ceil(potrzeba)?;
    let jednostka = METR
        .iter()
        .find(|(klucz, _)| *klucz == metryka.as_str())
        .map(|(_, wartosc)| *wartosc)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, metryka.clone()))?;
    let dziennie_na_wariant = round_places(dziennie, 1);
    let dni_potrzeba_zaokraglone = round_places(dni_potrzeba, 1);
    let koszt_rozstrzygniecia = round_int(koszt)?;
    let mut wynik = Map::new();
    wynik.insert("tryb".to_owned(), Value::String("test".to_owned()));
    wynik.insert("metryka".to_owned(), Value::String(metryka));
    wynik.insert("warianty".to_owned(), Value::from(warianty));
    wynik.insert("potrzeba_na_wariant".to_owned(), Value::from(potrzeba_na_wariant));
    wynik.insert("jednostka".to_owned(), Value::String(jednostka.to_owned()));
    wynik.insert("dziennie_na_wariant".to_owned(), liczba_zmienna(dziennie_na_wariant));
    wynik.insert("dni_potrzeba".to_owned(), liczba_zmienna(dni_potrzeba_zaokraglone));
    wynik.insert("dni_planowane".to_owned(), Value::from(dni));
    wynik.insert(
        "koszt_rozstrzygniecia_zl".to_owned(),
        Value::from(koszt_rozstrzygniecia),
    );
    wynik.insert("wykonalny".to_owned(), Value::Bool(wykonalny));
    wynik.insert(
        "rekomendacje".to_owned(),
        Value::Array(rekomendacje.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(wynik))
}

/// Prognoza wyświetleń, kliknięć, konwersji i kosztów przy zadanych CPM, CTR i CVR.
pub(crate) fn prognoza<P: PolaPrognozy>(a: &P) -> Result<Value, P::Blad>
where
    P::Blad: From<Blad>,
{
    let budzet = a.budzet()?;
    let cpm = a.cpm()?;
    let wysw = dziel(budzet.jako_f64(), cpm.jako_f64())? * 1000.0;
    let dni = a.dni()?;
    let mut wynik = Map::new();
    wynik.insert("tryb".to_owned(), Value::String("prognoza".to_owned()));
    wynik.insert("budzet".to_owned(), budzet.do_json());
    wynik.insert("dni".to_owned(), Value::from(dni));
    wynik.insert("cpm".to_owned(), cpm.do_json());
    wynik.insert("wyswietlenia".to_owned(), Value::from(round_int(wysw)?));
    let ctr = a.ctr()?;
    if let Some(ctr) = ctr.filter(|x| *x != 0.0) {
        let kl = wysw * ctr;
        wynik.insert("klikniecia".to_owned(), Value::from(round_int(kl)?));
        let cpc = if kl != 0.0 {
            Some(round_places(dziel(budzet.jako_f64(), kl)?, 2))
        } else {
            None
        };
        wynik.insert("cpc".to_owned(), cpc.map_or(Value::Null, liczba_zmienna));
        let cvr = a.cvr()?;
        if let Some(cvr) = cvr.filter(|x| *x != 0.0) {
            let konw = kl * cvr;
            wynik.insert("konwersje".to_owned(), Value::from(round_int(konw)?));
            wynik.insert(
                "konwersje_widelki".to_owned(),
                Value::Array(vec![
                    Value::from(round_int(konw * 0.6)?),
                    Value::from(round_int(konw * 1.4)?),
                ]),
            );
            let cpa = if konw != 0.0 {
                Some(round_places(dziel(budzet.jako_f64(), konw)?, 2))
            } else {
                None
            };
            wynik.insert("cpa".to_owned(), cpa.map_or(Value::Null, liczba_zmienna));
        }
    }
    let konwersje = wynik.get("konwersje").and_then(Value::as_f64).unwrap_or(0.0);
    let na_tydzien = (dni as f64 / 7.0).max(1.0);
    let faza = if konwersje / na_tydzien >= 50.0 {
        "ok"
    } else {
        "ryzyko: < 50 wyników/tydzień na zestaw reklam, Meta może nie wyjść z fazy uczenia"
    };
    wynik.insert("faza_uczenia".to_owned(), Value::String(faza.to_owned()));
    Ok(Value::Object(wynik))
}

/// Wynik uruchomienia CLI: kod wyjścia oraz teksty na wyjście i błąd.
#[derive(Debug)]
pub struct Uruchomienie {
    /// Kod wyjścia.
    pub kod: i32,
    /// Tekst na standardowe wyjście.
    pub wyjscie: String,
    /// Tekst na standardowe wyjście błędów.
    pub bledy: String,
}

fn raport_json(wynik: &Value) -> String {
    format!("{}\n", dumps(wynik, false, false, Some(2)))
}

fn raport_testu(r: &Value) -> String {
    let metryka = r.get("metryka").and_then(Value::as_str).unwrap_or("");
    let warianty = r.get("warianty").and_then(Value::as_i64).unwrap_or(0);
    let potrzeba = r.get("potrzeba_na_wariant").and_then(Value::as_i64).unwrap_or(0);
    let jednostka = r.get("jednostka").and_then(Value::as_str).unwrap_or("");
    let dni_potrzeba = r.get("dni_potrzeba").and_then(Value::as_f64).unwrap_or(0.0);
    let dni_planowane = r.get("dni_planowane").and_then(Value::as_i64).unwrap_or(0);
    let koszt = r.get("koszt_rozstrzygniecia_zl").and_then(Value::as_i64).unwrap_or(0);
    let wykonalny = r.get("wykonalny").and_then(Value::as_bool).unwrap_or(false);
    let mut out = String::new();
    writeln!(
        out,
        "Test {metryka}, {warianty} wariantów: potrzeba ~{potrzeba} {jednostka} na wariant, przy budżecie ~{} dni (plan: {dni_planowane}), koszt rozstrzygnięcia ~{koszt} zł.",
        repr_float(dni_potrzeba)
    )
    .unwrap();
    out.push_str(if wykonalny {
        "✓ wykonalny\n"
    } else {
        "✗ niewykonalny w planowanym czasie\n"
    });
    if let Some(rekomendacje) = r.get("rekomendacje").and_then(Value::as_array) {
        for x in rekomendacje {
            if let Some(tekst) = x.as_str() {
                writeln!(out, "  → {tekst}").unwrap();
            }
        }
    }
    out
}

fn blad_value_error(tekst: String) -> Uruchomienie {
    Uruchomienie {
        kod: 2,
        wyjscie: String::new(),
        bledy: format!("✗ {tekst}\n"),
    }
}

fn uruchom_wynik(
    wynik: Result<Value, Blad>,
    raport: impl FnOnce(&Value) -> (String, i32),
) -> Result<Uruchomienie, Blad> {
    match wynik {
        Ok(wartosc) => {
            let (wyjscie, kod) = raport(&wartosc);
            Ok(Uruchomienie {
                kod,
                wyjscie,
                bledy: String::new(),
            })
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            tekst,
        }) => Ok(blad_value_error(tekst)),
        Err(blad) => Err(blad),
    }
}

/// Wynik testu w CLI: raport, komunikat `ValueError` i kod wyjścia (0 wykonalny, 1 niewykonalny, 2 złe dane).
pub fn uruchom_test(a: &TestParametry, json: bool) -> Result<Uruchomienie, Blad> {
    uruchom_wynik(test(a), |wynik| {
        let wyjscie = if json { raport_json(wynik) } else { raport_testu(wynik) };
        let kod = if wynik.get("wykonalny").and_then(Value::as_bool).unwrap_or(true) {
            0
        } else {
            1
        };
        (wyjscie, kod)
    })
}

/// Wynik prognozy w CLI: raport JSON i kod wyjścia 0 (błąd `ValueError` daje kod 2).
pub fn uruchom_prognoza(a: &PrognozaParametry) -> Result<Uruchomienie, Blad> {
    uruchom_wynik(prognoza(a), |wynik| (raport_json(wynik), 0))
}

#[cfg(test)]
mod testy {
    use super::*;

    fn parametry_testu(metryka: &str, warianty: i64, budzet_dzienny: f64, dni: i64) -> TestParametry {
        TestParametry {
            metryka: metryka.to_owned(),
            warianty,
            budzet_dzienny,
            dni,
            cpm: 20.0,
            bazowa: Some(0.25),
            ctr: None,
            cpa: None,
            roznica: 0.2,
        }
    }

    #[test]
    fn liczebnosc_proporcji_i_poissona() {
        let proporcje = n_proporcje(0.25, 0.3).unwrap();
        assert!((proporcje - 1_247.971_683_443_775_6).abs() < 1e-6);
        let poisson = n_poisson(1.2).unwrap();
        assert!((poisson - 472.238_685_802_292_1).abs() < 1e-6);
        assert!(matches!(
            n_proporcje(0.2, 0.2),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));
        assert!(matches!(
            n_poisson(0.0),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            })
        ));
        assert!(matches!(
            n_poisson(1.0),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));
    }

    #[test]
    fn test_walidacja_i_rekomendacje() {
        let za_malo = test(&parametry_testu("hook", 1, 100.0, 7)).unwrap_err();
        assert_eq!(
            za_malo.to_string(),
            "test wymaga ≥ 2 wariantów (pojedynczą reklamę planuj jako kampanię: `prognoza`)"
        );

        let mut cpa = parametry_testu("cpa", 3, 50.0, 10);
        cpa.roznica = 0.3;
        assert_eq!(
            test(&cpa).unwrap_err().to_string(),
            "--cpa (bazowy koszt wyniku) wymagany dla metryki cpa"
        );
        cpa.cpa = Some(25.0);
        let wynik = test(&cpa).unwrap();
        assert_eq!(wynik["wykonalny"], serde_json::json!(false));
        assert_eq!(wynik["potrzeba_na_wariant"], serde_json::json!(229));
        assert_eq!(wynik["dziennie_na_wariant"], serde_json::json!(0.7));
        assert_eq!(wynik["dni_potrzeba"], serde_json::json!(342.1));
        assert_eq!(wynik["koszt_rozstrzygniecia_zl"], serde_json::json!(17104));
        assert_eq!(
            wynik["rekomendacje"],
            serde_json::json!([
                "mniej wariantów: przy 2 potrzeba ~229 dni",
                "tańsza metryka: cvr/ctr, a cpa potwierdzić tylko na zwycięzcy",
                "większa różnica do wykrycia albo budżet ~1711 zł/dzień na 10 dni"
            ])
        );

        let mut cvr = parametry_testu("cvr", 3, 100.0, 14);
        cvr.bazowa = None;
        assert_eq!(
            test(&cvr).unwrap_err().to_string(),
            "--bazowa (bazowy wskaźnik, np. 0.25 dla hook rate) wymagany"
        );
        cvr.bazowa = Some(0.04);
        cvr.ctr = Some(0.012);
        let wynik = test(&cvr).unwrap();
        assert_eq!(wynik["jednostka"], serde_json::json!("kliknięć"));
        assert_eq!(wynik["potrzeba_na_wariant"], serde_json::json!(10314));
        assert_eq!(wynik["wykonalny"], serde_json::json!(false));

        let hook = parametry_testu("hook", 3, 200.0, 14);
        let hook = TestParametry {
            bazowa: Some(0.2),
            roznica: 0.25,
            ..hook
        };
        let wynik = test(&hook).unwrap();
        assert_eq!(wynik["potrzeba_na_wariant"], serde_json::json!(1091));
        assert_eq!(wynik["dni_potrzeba"], serde_json::json!(0.3));
        assert_eq!(wynik["wykonalny"], serde_json::json!(true));
        assert_eq!(wynik["rekomendacje"], serde_json::json!([]));
    }

    #[test]
    fn test_nieznana_metryka_i_zero_roznicy() {
        let mut p = parametry_testu("inna", 2, 100.0, 7);
        assert!(matches!(
            test(&p),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            })
        ));
        p.metryka = "hook".to_owned();
        p.roznica = 0.0;
        assert!(matches!(
            test(&p),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));
    }

    #[test]
    fn prognoza_pelna_i_bez_konwersji() {
        let pelna = prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(1500.0),
            dni: 14,
            cpm: Liczba::Zmienna(20.0),
            ctr: Some(0.012),
            cvr: Some(0.04),
        })
        .unwrap();
        assert_eq!(
            dumps(&pelna, false, false, Some(2)),
            concat!(
                "{\n",
                "  \"tryb\": \"prognoza\",\n",
                "  \"budzet\": 1500.0,\n",
                "  \"dni\": 14,\n",
                "  \"cpm\": 20.0,\n",
                "  \"wyswietlenia\": 75000,\n",
                "  \"klikniecia\": 900,\n",
                "  \"cpc\": 1.67,\n",
                "  \"konwersje\": 36,\n",
                "  \"konwersje_widelki\": [\n",
                "    22,\n",
                "    50\n",
                "  ],\n",
                "  \"cpa\": 41.67,\n",
                "  \"faza_uczenia\": \"ryzyko: < 50 wyników/tydzień na zestaw reklam, Meta może nie wyjść z fazy uczenia\"\n",
                "}"
            )
        );

        let bez_ctr = prognoza(&PrognozaParametry {
            budzet: Liczba::Calkowita(1000),
            dni: 7,
            cpm: Liczba::Calkowita(20),
            ctr: None,
            cvr: Some(0.04),
        })
        .unwrap();
        assert_eq!(bez_ctr["wyswietlenia"], serde_json::json!(50000));
        assert_eq!(
            bez_ctr["faza_uczenia"],
            serde_json::json!("ryzyko: < 50 wyników/tydzień na zestaw reklam, Meta może nie wyjść z fazy uczenia")
        );
        assert!(bez_ctr.get("klikniecia").is_none());
        assert_eq!(bez_ctr["budzet"], serde_json::json!(1000));

        let pelna_szybka = prognoza(&PrognozaParametry {
            budzet: Liczba::Calkowita(2000),
            dni: 7,
            cpm: Liczba::Calkowita(10),
            ctr: Some(0.01),
            cvr: Some(0.04),
        })
        .unwrap();
        assert_eq!(pelna_szybka["klikniecia"], serde_json::json!(2000));
        assert_eq!(pelna_szybka["cpc"], serde_json::json!(1.0));
        assert_eq!(pelna_szybka["konwersje"], serde_json::json!(80));
        assert_eq!(pelna_szybka["konwersje_widelki"], serde_json::json!([48, 112]));
        assert_eq!(pelna_szybka["cpa"], serde_json::json!(25.0));
        assert_eq!(pelna_szybka["faza_uczenia"], serde_json::json!("ok"));
    }

    #[test]
    fn prognoza_zero_cpm_i_zerowe_klikniecia() {
        let zly = prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(100.0),
            dni: 7,
            cpm: Liczba::Zmienna(0.0),
            ctr: Some(0.01),
            cvr: None,
        });
        assert!(matches!(
            zly,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));

        let zerowe = prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(100.0),
            dni: 7,
            cpm: Liczba::Zmienna(20.0),
            ctr: Some(0.0),
            cvr: Some(0.04),
        })
        .unwrap();
        assert!(zerowe.get("klikniecia").is_none());

        let zero_wynikow = prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(0.0),
            dni: 7,
            cpm: Liczba::Zmienna(20.0),
            ctr: Some(0.01),
            cvr: Some(0.04),
        })
        .unwrap();
        assert_eq!(zero_wynikow["klikniecia"], serde_json::json!(0));
        assert_eq!(zero_wynikow["cpc"], serde_json::Value::Null);
        assert_eq!(zero_wynikow["konwersje"], serde_json::json!(0));
        assert_eq!(zero_wynikow["cpa"], serde_json::Value::Null);
    }

    #[test]
    fn cli_raport_testu_i_kody() {
        let hook = TestParametry {
            bazowa: Some(0.2),
            roznica: 0.25,
            ..parametry_testu("hook", 3, 200.0, 14)
        };
        let ok = uruchom_test(&hook, false).unwrap();
        assert_eq!(ok.kod, 0);
        assert!(ok.bledy.is_empty());
        assert_eq!(
            ok.wyjscie,
            concat!(
                "Test hook, 3 wariantów: potrzeba ~1091 wyświetleń na wariant, przy budżecie ~0.3 dni (plan: 14), ",
                "koszt rozstrzygnięcia ~65 zł.\n",
                "✓ wykonalny\n"
            )
        );

        let json = uruchom_test(&hook, true).unwrap();
        assert_eq!(json.kod, 0);
        assert!(
            json.wyjscie
                .starts_with("{\n  \"tryb\": \"test\",\n  \"metryka\": \"hook\",")
        );
        assert!(json.wyjscie.contains("\"wykonalny\": true"));
        assert!(json.wyjscie.ends_with("}\n"));

        let mut cpa = parametry_testu("cpa", 3, 50.0, 10);
        cpa.cpa = Some(25.0);
        cpa.roznica = 0.3;
        let nie = uruchom_test(&cpa, false).unwrap();
        assert_eq!(nie.kod, 1);
        assert!(nie.bledy.is_empty());
        assert!(nie.wyjscie.contains("\n✗ niewykonalny w planowanym czasie\n"));
        assert!(nie.wyjscie.contains("  → mniej wariantów: przy 2 potrzeba ~229 dni\n"));

        let blad = uruchom_test(&parametry_testu("cpa", 2, 100.0, 7), false).unwrap();
        assert_eq!(blad.kod, 2);
        assert!(blad.wyjscie.is_empty());
        assert_eq!(blad.bledy, "✗ --cpa (bazowy koszt wyniku) wymagany dla metryki cpa\n");

        let mut zly = parametry_testu("hook", 2, 100.0, 7);
        zly.roznica = 0.0;
        assert!(matches!(
            uruchom_test(&zly, false),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));
    }

    #[test]
    fn cli_raport_prognozy_i_value_error() {
        let ok = uruchom_prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(1500.0),
            dni: 14,
            cpm: Liczba::Zmienna(20.0),
            ctr: Some(0.012),
            cvr: Some(0.04),
        })
        .unwrap();
        assert_eq!(ok.kod, 0);
        assert!(ok.bledy.is_empty());
        assert!(
            ok.wyjscie
                .starts_with("{\n  \"tryb\": \"prognoza\",\n  \"budzet\": 1500.0,")
        );
        assert!(ok.wyjscie.ends_with("}\n"));

        let nan = uruchom_prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(f64::NAN),
            dni: 7,
            cpm: Liczba::Zmienna(20.0),
            ctr: Some(0.01),
            cvr: None,
        })
        .unwrap();
        assert_eq!(nan.kod, 2);
        assert!(nan.wyjscie.is_empty());
        assert_eq!(nan.bledy, "✗ cannot convert float NaN to integer\n");

        let zly = uruchom_prognoza(&PrognozaParametry {
            budzet: Liczba::Zmienna(100.0),
            dni: 7,
            cpm: Liczba::Zmienna(0.0),
            ctr: Some(0.01),
            cvr: None,
        });
        assert!(matches!(
            zly,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZeroDzielenie,
                ..
            })
        ));
    }

    #[test]
    fn schemat_cli_i_parametry_z_pola() {
        let schemat = schemat_cli();
        assert_eq!(schemat["skrypt"], serde_json::json!(true));
        assert_eq!(schemat["surowy_opis"], serde_json::json!(true));
        let dziecko = &schemat["grupy"][0]["akcje"][0]["dzieci"];
        assert_eq!(dziecko[0]["parser"]["skrypt"], serde_json::json!(true));
        assert_eq!(dziecko[1]["parser"]["skrypt"], serde_json::json!(true));

        let test = serde_json::json!({
            "metryka": "hook",
            "warianty": 5,
            "budzet_dzienny": 100.0,
            "dni": 7,
            "cpm": 20.0,
            "bazowa": 0.25,
            "ctr": null,
            "cpa": null,
            "roznica": 0.2,
            "json": false
        });
        let p = parametry_testu_z_pol(test.as_object().unwrap()).unwrap();
        assert_eq!(p.metryka, "hook");
        assert_eq!(p.warianty, 5);
        assert_eq!(p.budzet_dzienny, 100.0);
        assert_eq!(p.dni, 7);
        assert_eq!(p.cpm, 20.0);
        assert_eq!(p.bazowa, Some(0.25));
        assert_eq!(p.ctr, None);
        assert_eq!(p.cpa, None);
        assert_eq!(p.roznica, 0.2);

        let prognoza = serde_json::json!({
            "budzet": 1500.0,
            "dni": 14,
            "cpm": 20.0,
            "ctr": 0.012,
            "cvr": null,
            "json": false
        });
        let p = parametry_prognozy_z_pol(prognoza.as_object().unwrap()).unwrap();
        assert_eq!(p.budzet, Liczba::Zmienna(1500.0));
        assert_eq!(p.dni, 14);
        assert_eq!(p.cpm, Liczba::Zmienna(20.0));
        assert_eq!(p.ctr, Some(0.012));
        assert_eq!(p.cvr, None);
    }
}
