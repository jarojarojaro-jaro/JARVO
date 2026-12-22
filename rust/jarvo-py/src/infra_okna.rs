//! Wiązanie `jarvo.jarvo_rdzen.infra_okna`: okna X11 pulpitu Komputera Jarva (jarvo-logika-komputera `infra_okna`).

use std::io;

use jarvo_fundament::Blad;
use jarvo_logika_komputera::infra_okna as rdzen;
use pyo3::ffi;
use pyo3::prelude::*;

use crate::wspolne::{przerwanie_py, wyjatek};

pub const OPIS: &str = "Okna X11 pulpitu Komputera Jarva (docs/KOMPUTER.md §6): gdzie naprawdę trafi kliknięcie w \
                        punkt; logika w jarvo-logika-komputera (rust/jarvo-logika-komputera/src/infra_okna.rs).";

/// Okna X11 pulpitu (DISPLAY i XAUTHORITY ze środowiska pulpitu). Bez libX11 albo serwera X: None.
#[pyclass(module = "jarvo.jarvo_rdzen.infra_okna", name = "X11", frozen)]
struct X11 {
    rdzen: rdzen::X11,
}

/// Identyfikator okna z Pythona jak `ctypes.c_ulong`: wartość zawinięta do szerokości `unsigned long`.
fn okno_z(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Okno> {
    let py = obiekt.py();
    // SAFETY: `obiekt` jest żywym obiektem Pythona, a GIL jest trzymany.
    let wartosc = unsafe { ffi::PyLong_AsUnsignedLongMask(obiekt.as_ptr()) };
    if PyErr::occurred(py) {
        return Err(PyErr::fetch(py));
    }
    Ok(wartosc)
}

/// Wywołuje operację rdzenia bez GIL, sprawdzając sygnały Pythona przy czekaniu na zamek; przerwanie oddaje
/// oryginalny wyjątek (np. KeyboardInterrupt), nie zamienia go na OSError.
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(wynik), _) => Ok(wynik),
        (Err(_), Some(blad)) => Err(blad),
        (Err(blad), None) => Err(wyjatek(py, blad)),
    }
}

#[pymethods]
impl X11 {
    #[new]
    fn new(py: Python<'_>) -> Self {
        X11 {
            rdzen: py.detach(rdzen::X11::new),
        }
    }

    /// (x, y, szerokość, wysokość) okna na ekranie: początek okna tak, jak liczy go sterownik.
    fn geometria(slf: &Bound<'_, Self>, okno: &Bound<'_, PyAny>) -> PyResult<Option<(i32, i32, i32, i32)>> {
        let py = slf.py();
        let this = slf.get();
        let okno = okno_z(okno)?;
        z_przerwaniem(py, |przerwanie| this.rdzen.geometria(okno, przerwanie))
    }

    /// Rozmiar ekranu (okno główne).
    fn ekran(slf: &Bound<'_, Self>) -> PyResult<Option<(i32, i32)>> {
        let py = slf.py();
        let this = slf.get();
        z_przerwaniem(py, |przerwanie| this.rdzen.ekran(przerwanie))
    }

    /// Czy kliknięcie w punkcie ekranu dostanie okno najwyższego poziomu zawierające `okno` (ramka menedżera
    /// okien z klientem). Okno w punkcie wskazuje serwer X (XTranslateCoordinates z okna głównego): najwyższe
    /// widoczne, które przyjmuje wskaźnik, więc nakładka sterownika z kursorem agenta, przezroczysta dla
    /// kliknięć, nie przesłania celu. False, gdy kliknięcie dostałoby inne okno albo okienko podręczne (lista,
    /// menu, podpowiedź przeglądarki: override-redirect); None, gdy nie da się tego sprawdzić.
    fn na_wierzchu(slf: &Bound<'_, Self>, px: f64, py: f64, okno: &Bound<'_, PyAny>) -> PyResult<Option<bool>> {
        let py_token = slf.py();
        let this = slf.get();
        let okno = okno_z(okno)?;
        z_przerwaniem(py_token, |przerwanie| this.rdzen.na_wierzchu(px, py, okno, przerwanie))
    }
}

/// Wypełnia podmoduł `infra_okna`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("MAPA_WIDOCZNE", rdzen::MAPA_WIDOCZNE)?;
    m.add_class::<X11>()?;
    Ok(())
}
