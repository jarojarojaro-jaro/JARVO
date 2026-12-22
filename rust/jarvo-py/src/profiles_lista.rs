//! Wiązanie `jarvo.jarvo_rdzen.profiles_lista`: lista do wyboru (jarvo-narzedzia `profiles_lista`).

use std::io;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_lista as rdzen;
use pyo3::exceptions::{PyException, PyIndexError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyTuple};

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Lista do wyboru (produkty, oferty, opcje) z planem, pozycjami, sprawdzeniem linków i \
                        wynikiem ze stemplem; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_lista.rs).";

pyo3::create_exception!(
    jarvo.profiles_lista,
    Blad,
    PyException,
    "Błąd listy do wyboru (komunikat po polsku)."
);

fn z_przerwaniem<T, F>(py: Python<'_>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, jarvo_fundament::Blad> + Send,
{
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut zapamietany)));
    match (wynik, zapamietany) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// `str(obiekt or "")` dla argumentów przyjmowanych jak napis.
fn napis_swobodny(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        return Ok(String::new());
    }
    Ok(obj.str()?.to_string_lossy().into_owned())
}

/// `str(obiekt)` dla argumentów, które w oryginale szły przez `str(...)`.
fn napis_zwykly(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn pisz(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

fn reconfigure(py: Python<'_>) -> PyResult<()> {
    let sys = py.import("sys")?;
    for nazwa in ["stdout", "stderr"] {
        if let Ok(strumien) = sys.getattr(nazwa) {
            let kw = PyDict::new(py);
            let _ = kw.set_item("encoding", "utf-8");
            let _ = strumien.call_method("reconfigure", (), Some(&kw));
        }
    }
    Ok(())
}

fn lista_wartosci(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<serde_json::Value>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

/// Małe litery bez polskich znaków, reszta znaków bez zmian.
#[pyfunction]
fn bez_ogonkow(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::bez_ogonkow(&napis_swobodny(tekst)?))
}

/// Małe litery bez polskich znaków, wszystko poza literami i cyframi jako pojedyncza spacja.
#[pyfunction]
fn plasko(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::plasko(&napis_swobodny(tekst)?))
}

#[pyfunction]
fn klucz_sklepu(sklep: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::klucz_sklepu(&napis_swobodny(sklep)?))
}

/// Nazwa grupy właścicielskiej sklepu (GRUPY) albo klucz samego sklepu.
#[pyfunction]
fn grupa(sklep: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::grupa(&napis_swobodny(sklep)?))
}

/// Nazwa modelu bez koloru i rozmiaru.
#[pyfunction]
#[pyo3(signature = (model, kolor=None))]
fn klucz_modelu(model: &Bound<'_, PyAny>, kolor: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let model = napis_swobodny(model)?;
    let kolor = match kolor {
        Some(k) => napis_swobodny(k)?,
        None => String::new(),
    };
    Ok(rdzen::klucz_modelu(&model, &kolor))
}

#[pyfunction]
fn wlokno(slowo: &str) -> String {
    rdzen::wlokno(slowo).to_owned()
}

/// Pary procent + włókno z tekstu składu albo strony.
#[pyfunction]
fn sklad_procenty<'py>(py: Python<'py>, tekst: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let wynik = rdzen::sklad_procenty(&napis_swobodny(tekst)?);
    let dykt = PyDict::new(py);
    for (w, wartosci) in wynik {
        let zbior = PySet::new(py, wartosci.iter().copied())?;
        dykt.set_item(w, zbior)?;
    }
    Ok(dykt)
}

/// Strona bez znaczników HTML, z encjami i ucieczkami `\uXXXX` z JSON-a na znaki.
#[pyfunction]
fn tekst_strony(surowy: &str) -> String {
    rdzen::tekst_strony(surowy)
}

#[pyfunction]
fn ogolne(zrodlo: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::ogolne(&napis_swobodny(zrodlo)?))
}

#[pyfunction]
fn zakres(py: Python<'_>, tekst: &Bound<'_, PyAny>) -> PyResult<(i64, Option<i64>)> {
    let napis = napis_swobodny(tekst)?;
    let repr = tekst.repr()?.to_string_lossy().into_owned();
    py_wynik(py, rdzen::zakres_repr(&napis, &repr))
}

#[pyfunction]
fn lista_z_przecinkow(tekst: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    Ok(rdzen::lista_z_przecinkow(&napis_swobodny(tekst)?))
}

#[pyfunction]
fn po_grupach<'py>(py: Python<'py>, pozycje: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let lista = lista_wartosci(pozycje)?;
    let grupy = py_wynik(py, rdzen::po_grupach(&lista))?;
    let dykt = PyDict::new(py);
    for (g, wartosci) in grupy {
        let lista = PyList::new(
            py,
            wartosci.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?,
        )?;
        dykt.set_item(g, lista)?;
    }
    Ok(dykt)
}

/// „LPP (Reserved, House) 6” dla grupy, „Zalando 3” dla sklepu spoza grup.
#[pyfunction]
fn opis_grupy(py: Python<'_>, g: &str, pozycje: &Bound<'_, PyAny>) -> PyResult<String> {
    let lista = lista_wartosci(pozycje)?;
    if lista.is_empty() && !rdzen::GRUPY.iter().any(|(n, _)| *n == g) {
        return Err(PyIndexError::new_err("list index out of range"));
    }
    py_wynik(py, rdzen::opis_grupy(g, &lista))
}

#[pyfunction]
fn wczytaj<'py>(py: Python<'py>, plik: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    let wartosc = py_wynik(py, rdzen::wczytaj(&plik))?;
    z_json(py, &wartosc)
}

#[pyfunction]
fn zapisz(py: Python<'_>, plik: &Bound<'_, PyAny>, plan: &Bound<'_, PyAny>) -> PyResult<()> {
    let plik = sciezka_z(plik)?;
    let plan = wartosc_py(plan)?;
    py_wynik(py, rdzen::zapisz(&plik, &plan))
}

/// Odcisk planu i pozycji: `wynik` działa tylko na tym, co przeszło `sprawdz`.
#[pyfunction]
fn podpis(py: Python<'_>, plan: &Bound<'_, PyAny>) -> PyResult<String> {
    let plan = wartosc_py(plan)?;
    py_wynik(py, rdzen::podpis(&plan))
}

#[pyfunction]
fn kategoria_planu(py: Python<'_>, plan: &Bound<'_, PyAny>, kategoria: &Bound<'_, PyAny>) -> PyResult<String> {
    let plan = wartosc_py(plan)?;
    let kategoria = napis_swobodny(kategoria)?;
    py_wynik(py, rdzen::kategoria_planu(&plan, &kategoria))
}

#[pyfunction]
fn opis_materialu(py: Python<'_>, m: &Bound<'_, PyAny>) -> PyResult<String> {
    let m = wartosc_py(m)?;
    py_wynik(py, rdzen::opis_materialu(&m))
}

/// Plan z zamówienia: zapisuje kategorie, źródła, minimum sklepów i materiał.
#[pyfunction]
fn start(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<String> {
    let plik = sciezka_z(&a.getattr("plik")?)?;
    let zlecenie = napis_zwykly(&a.getattr("zlecenie")?)?;
    let ile = napis_zwykly(&a.getattr("ile")?)?;
    let kategorie = napis_zwykly(&a.getattr("kategorie")?)?;
    let zrodla = napis_zwykly(&a.getattr("zrodla")?)?;
    let min_zrodel_obj = a.getattr("min_zrodel")?;
    let min_zrodel = if min_zrodel_obj.is_none() {
        None
    } else {
        Some(min_zrodel_obj.extract::<i64>()?)
    };
    let material_obj = a.getattr("material")?;
    let material = if material_obj.is_none() {
        None
    } else {
        Some(napis_zwykly(&material_obj)?)
    };
    let min_procent_obj = a.getattr("min_procent")?;
    let min_procent = if min_procent_obj.is_none() {
        None
    } else {
        Some(min_procent_obj.extract::<f64>()?)
    };
    let od_nowa = a.getattr("od_nowa")?.is_truthy()?;
    let arg = rdzen::ArgumentyStart {
        plik,
        zlecenie,
        ile,
        kategorie,
        zrodla,
        min_zrodel,
        material,
        min_procent,
        od_nowa,
    };
    py_wynik(py, rdzen::start(&arg))
}

/// Jedna pozycja z flag albo wiele z pliku JSONL (`--z-pliku`).
#[pyfunction]
fn dodaj(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<(String, i32)> {
    let plik = sciezka_z(&a.getattr("plik")?)?;
    let z_obj = a.getattr("z_pliku")?;
    let z_pliku = if z_obj.is_none() {
        None
    } else {
        Some(sciezka_z(&z_obj)?)
    };
    let mut pola: [Option<String>; 7] = std::array::from_fn(|_| None);
    for (i, pole) in rdzen::POLA.iter().enumerate() {
        let v = a.getattr(*pole)?;
        if !v.is_none() {
            pola[i] = Some(napis_zwykly(&v)?);
        }
    }
    let kolor_obj = a.getattr("kolor")?;
    let kolor = if kolor_obj.is_none() {
        None
    } else {
        Some(napis_zwykly(&kolor_obj)?)
    };
    let widziane = a.getattr("widziane")?.is_truthy()?;
    let arg = rdzen::ArgumentyDodaj {
        plik,
        z_pliku,
        pola,
        kolor,
        widziane,
    };
    py_wynik(py, rdzen::dodaj(&arg))
}

#[pyfunction]
fn pomin(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<String> {
    let plik = sciezka_z(&a.getattr("plik")?)?;
    let zrodlo = napis_zwykly(&a.getattr("zrodlo")?)?;
    let powod = napis_zwykly(&a.getattr("powod")?)?;
    let arg = rdzen::ArgumentyPomin { plik, zrodlo, powod };
    py_wynik(py, rdzen::pomin(&arg))
}

/// (`ok` | `martwy` | `blokuje`, opis, tekst strony): GET jak przeglądarka z pierwszymi STRONA_MAKS bajtami.
#[pyfunction]
#[pyo3(signature = (url, timeout=8.0))]
fn status_linku(py: Python<'_>, url: &str, timeout: f64) -> PyResult<(String, String, String)> {
    let url = url.to_owned();
    z_przerwaniem(py, move |przerwanie| {
        rdzen::status_linku_z_przerwaniem(&url, timeout, przerwanie)
    })
}

/// Tabela warunków listy; kod 0 tylko, gdy wszystkie przechodzą.
#[pyfunction]
fn sprawdz(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<(String, i32)> {
    let plik = sciezka_z(&a.getattr("plik")?)?;
    z_przerwaniem(py, |przerwanie| rdzen::sprawdz_z_przerwaniem(&plik, przerwanie))
}

#[pyfunction]
fn stempel(py: Python<'_>, plan: &Bound<'_, PyAny>) -> PyResult<String> {
    let plan = wartosc_py(plan)?;
    py_wynik(py, rdzen::stempel(&plan))
}

/// Lista w Markdownie ze stemplem, tylko po udanym `sprawdz` bez zmian po nim.
#[pyfunction]
fn wynik(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<String> {
    let plik = sciezka_z(&a.getattr("plik")?)?;
    py_wynik(py, rdzen::wynik(&plik))
}

/// Polecenie CLI: wypisuje wynik albo pomoc i zwraca kod wyjścia (argparse kończy procesem).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    reconfigure(py)?;
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv0 = sys_argv
        .get_item(0)
        .ok()
        .and_then(|v| v.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(std::ffi::OsStr::new(&argv0))
        .to_string_lossy()
        .into_owned();
    let mut lista: Vec<String> = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
        }
        _ => {
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                let element = element?;
                if i > 0 {
                    lista.push(element.extract::<String>()?);
                }
            }
        }
    }
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::main_z_przerwaniem(&lista, &prog, przerwanie))?;
    match wynik {
        rdzen::WynikMain::Kod { kod, stdout, stderr } => {
            pisz(py, "stdout", &stdout)?;
            pisz(py, "stderr", &stderr)?;
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc { tekst } => {
            pisz(py, "stdout", &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow { tekst } => {
            pisz(py, "stderr", &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_lista`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PLIK", sciezka_py(py, &rdzen::plik_domyslny())?)?;
    m.add("TIMEOUT", rdzen::TIMEOUT)?;
    m.add("WATKI", rdzen::WATKI)?;
    m.add("STRONA_MAKS", rdzen::STRONA_MAKS)?;
    m.add("UDZIAL_GRUPY", rdzen::UDZIAL_GRUPY)?;
    m.add("PODLOGA_INNE", rdzen::PODLOGA_INNE)?;
    m.add("MIN_PROCENT", rdzen::MIN_PROCENT)?;
    m.add("STEMPEL", rdzen::STEMPEL)?;
    m.add("UA", rdzen::UA)?;
    let naglowki = PyDict::new(py);
    for (k, v) in rdzen::NAGLOWKI {
        naglowki.set_item(k, v)?;
    }
    m.add("NAGLOWKI", naglowki)?;
    m.add("BLOKUJE", PySet::new(py, rdzen::BLOKUJE.iter().copied())?)?;
    m.add("ZRODLA_OGOLNE", PySet::new(py, rdzen::ZRODLA_OGOLNE.iter().copied())?)?;
    m.add("SMIECI_SKLEPU", PySet::new(py, rdzen::SMIECI_SKLEPU.iter().copied())?)?;
    m.add("KOLORY_EN", PySet::new(py, rdzen::KOLORY_EN.iter().copied())?)?;
    m.add("ROZMIARY", PySet::new(py, rdzen::ROZMIARY.iter().copied())?)?;
    let grupy = PyDict::new(py);
    for (nazwa, sklepy) in rdzen::GRUPY {
        grupy.set_item(nazwa, PySet::new(py, sklepy.iter().copied())?)?;
    }
    m.add("GRUPY", grupy)?;
    let wlokna = PyDict::new(py);
    for (nazwa, wzor, dopelniacz) in rdzen::WLOKNA {
        wlokna.set_item(nazwa, PyTuple::new(py, [wzor, dopelniacz])?)?;
    }
    m.add("WLOKNA", wlokna)?;
    let re = py.import("re")?;
    m.add("KOLOR_PL", re.call_method1("compile", (rdzen::WZOR_KOLOR_PL,))?)?;
    m.add(
        "MATERIAL_W_ZLECENIU",
        re.call_method1("compile", (rdzen::WZOR_MATERIAL_W_ZLECENIU,))?,
    )?;
    m.add("PROCENT", re.call_method1("compile", (rdzen::WZOR_PROCENT,))?)?;
    m.add(
        "POWOD_ZAKAZANY",
        re.call_method1("compile", (rdzen::WZOR_POWOD_ZAKAZANY,))?,
    )?;
    m.add(
        "DUZE_ROZMIARY",
        re.call_method1("compile", (rdzen::WZOR_DUZE_ROZMIARY,))?,
    )?;
    m.add("POLA", PyTuple::new(py, rdzen::POLA)?)?;
    m.add("Blad", py.get_type::<Blad>())?;
    m.add_function(wrap_pyfunction!(bez_ogonkow, m)?)?;
    m.add_function(wrap_pyfunction!(plasko, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_sklepu, m)?)?;
    m.add_function(wrap_pyfunction!(grupa, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(wlokno, m)?)?;
    m.add_function(wrap_pyfunction!(sklad_procenty, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_strony, m)?)?;
    m.add_function(wrap_pyfunction!(ogolne, m)?)?;
    m.add_function(wrap_pyfunction!(zakres, m)?)?;
    m.add_function(wrap_pyfunction!(lista_z_przecinkow, m)?)?;
    m.add_function(wrap_pyfunction!(po_grupach, m)?)?;
    m.add_function(wrap_pyfunction!(opis_grupy, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(podpis, m)?)?;
    m.add_function(wrap_pyfunction!(kategoria_planu, m)?)?;
    m.add_function(wrap_pyfunction!(opis_materialu, m)?)?;
    m.add_function(wrap_pyfunction!(start, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj, m)?)?;
    m.add_function(wrap_pyfunction!(pomin, m)?)?;
    m.add_function(wrap_pyfunction!(status_linku, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(stempel, m)?)?;
    m.add_function(wrap_pyfunction!(wynik, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
