//! Okna X11 pulpitu Komputera Jarva (docs/KOMPUTER.md §6): gdzie naprawdę trafi kliknięcie w punkt.
//!
//! wejscie.py pyta tu o położenie okna na ekranie (to samo XTranslateCoordinates, którego używa sterownik przy
//! kliknięciu w punkt okna) i o to, które okno leży na wierzchu w punkcie ekranu. Bez nowych zależności: libX11
//! ładowana w czasie działania programu przez dlopen (libc). Każde połączenie z serwerem X jest osobne i krótkie
//! (pod blokadą), a błędy X (okno zniknęło) dają None, nigdy wyjście procesu: obsługa błędów Xlib domyślnie kończy
//! program.

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::fmt;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::{LazyLock, Mutex, MutexGuard, TryLockError};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::{KROK_PRZERWANIA, sprawdz_przerwanie};

/// Identyfikator okna X11 (`Window`, `unsigned long`).
pub type Okno = c_ulong;

/// Stan mapy okna `IsViewable`.
pub(crate) const MAPA_WIDOCZNE: c_int = 2;

/// XWindowAttributes (Xlib.h).
#[repr(C)]
struct Atrybuty {
    _x: c_int,
    _y: c_int,
    width: c_int,
    height: c_int,
    _border_width: c_int,
    _depth: c_int,
    _visual: *mut c_void,
    _root: Okno,
    _class: c_int,
    _bit_gravity: c_int,
    _win_gravity: c_int,
    _backing_store: c_int,
    _backing_planes: c_ulong,
    _backing_pixel: c_ulong,
    _save_under: c_int,
    _colormap: c_ulong,
    _map_installed: c_int,
    map_state: c_int,
    _all_event_masks: c_long,
    _your_event_mask: c_long,
    _do_not_propagate_mask: c_long,
    override_redirect: c_int,
    _screen: *mut c_void,
}

impl Atrybuty {
    fn nowe() -> Self {
        // SAFETY: same zera są poprawną wartością dla liczb całkowitych i wskaźników (null) w strukturze C.
        unsafe { std::mem::zeroed() }
    }
}

type FnOtworzDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type FnZamknijDisplay = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnDomyslneOkno = unsafe extern "C" fn(*mut c_void) -> Okno;
type FnDrzewo = unsafe extern "C" fn(*mut c_void, Okno, *mut Okno, *mut Okno, *mut *mut Okno, *mut c_uint) -> c_int;
type FnAtrybuty = unsafe extern "C" fn(*mut c_void, Okno, *mut Atrybuty) -> c_int;
type FnPrzetlumacz =
    unsafe extern "C" fn(*mut c_void, Okno, Okno, c_int, c_int, *mut c_int, *mut c_int, *mut Okno) -> c_int;
type FnZwolnij = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnObslugaBledu = extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type FnUstawObsluge = unsafe extern "C" fn(Option<FnObslugaBledu>) -> Option<FnObslugaBledu>;

#[derive(Clone, Copy)]
struct Xlib {
    otworz_display: FnOtworzDisplay,
    zamknij_display: FnZamknijDisplay,
    domyslne_okno: FnDomyslneOkno,
    drzewo_okien: FnDrzewo,
    atrybuty_okna: FnAtrybuty,
    przetlumacz_wspolrzedne: FnPrzetlumacz,
    zwolnij: FnZwolnij,
    ustaw_obsluge_bledu: FnUstawObsluge,
}

thread_local! {
    static BLAD_X11: Cell<bool> = const { Cell::new(false) };
}

/// Obsługa błędów Xlib: zapamiętuje błąd w bieżącym wątku i nie kończy programu (domyślna obsługa kończy).
extern "C" fn obsluga_bledu(_display: *mut c_void, _zdarzenie: *mut c_void) -> c_int {
    BLAD_X11.with(|b| b.set(true));
    0
}

#[cfg(unix)]
fn zaladuj_biblioteke() -> Option<Xlib> {
    use std::ffi::CString;

    #[cfg(target_os = "macos")]
    const KANDYDACI: &[&str] = &[
        "libX11.dylib",
        "/opt/X11/lib/libX11.dylib",
        "/opt/X11/lib/libX11.6.dylib",
        "/usr/X11/lib/libX11.dylib",
    ];
    #[cfg(not(target_os = "macos"))]
    const KANDYDACI: &[&str] = &["libX11.so.6", "libX11.so"];

    for nazwa in KANDYDACI {
        let Ok(nazwa) = CString::new(*nazwa) else {
            continue;
        };
        // SAFETY: `nazwa` to poprawny napis C zakończony zerem; `dlopen` zwraca uchwyt albo NULL.
        let uchwyt = unsafe { libc::dlopen(nazwa.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if uchwyt.is_null() {
            continue;
        }
        if let Some(xlib) = symbole_biblioteki(uchwyt) {
            // Uchwyt zostaje otwarty do końca procesu, jak biblioteka w ctypes.CDLL.
            return Some(xlib);
        }
        // SAFETY: uchwyt pochodzi z udanego `dlopen` i nie jest już używany.
        unsafe {
            libc::dlclose(uchwyt);
        }
    }
    None
}

#[cfg(unix)]
fn symbole_biblioteki(uchwyt: *mut c_void) -> Option<Xlib> {
    use std::ffi::CString;

    macro_rules! symbol {
        ($nazwa:literal, $typ:ty) => {{
            let nazwa = CString::new($nazwa).ok()?;
            // SAFETY: `uchwyt` pochodzi z `dlopen`, a `nazwa` to poprawny napis C zakończony zerem.
            let wskaznik = unsafe { libc::dlsym(uchwyt, nazwa.as_ptr()) };
            if wskaznik.is_null() {
                return None;
            }
            // SAFETY: symbol libX11 ma sygnaturę C zgodną z typem `$typ`.
            unsafe { std::mem::transmute::<*mut c_void, $typ>(wskaznik) }
        }};
    }

    Some(Xlib {
        otworz_display: symbol!("XOpenDisplay", FnOtworzDisplay),
        zamknij_display: symbol!("XCloseDisplay", FnZamknijDisplay),
        domyslne_okno: symbol!("XDefaultRootWindow", FnDomyslneOkno),
        drzewo_okien: symbol!("XQueryTree", FnDrzewo),
        atrybuty_okna: symbol!("XGetWindowAttributes", FnAtrybuty),
        przetlumacz_wspolrzedne: symbol!("XTranslateCoordinates", FnPrzetlumacz),
        zwolnij: symbol!("XFree", FnZwolnij),
        ustaw_obsluge_bledu: symbol!("XSetErrorHandler", FnUstawObsluge),
    })
}

#[cfg(not(unix))]
fn zaladuj_biblioteke() -> Option<Xlib> {
    None
}

static BIBLIOTEKA: LazyLock<Option<Xlib>> = LazyLock::new(zaladuj_biblioteke);

fn biblioteka() -> Option<Xlib> {
    *BIBLIOTEKA
}

/// Zapytania o okna pulpitu (DISPLAY i XAUTHORITY ze środowiska pulpitu). Bez libX11 albo serwera X: None.
pub struct X11 {
    zamek: Mutex<()>,
    xlib: Option<Xlib>,
}

impl fmt::Debug for X11 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X11").field("biblioteka", &self.xlib.is_some()).finish()
    }
}

impl Default for X11 {
    fn default() -> Self {
        Self::new()
    }
}

fn zajmij_zamek<'a>(
    zamek: &'a Mutex<()>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<MutexGuard<'a, ()>, Blad> {
    loop {
        match zamek.try_lock() {
            Ok(blokada) => return Ok(blokada),
            Err(TryLockError::Poisoned(blad)) => return Ok(blad.into_inner()),
            Err(TryLockError::WouldBlock) => {
                sprawdz_przerwanie(przerwanie)?;
                std::thread::sleep(KROK_PRZERWANIA);
            }
        }
    }
}

/// Rodzic okna albo None (okno zniknęło).
fn rodzic(x: &Xlib, d: *mut c_void, okno: Okno) -> Option<Okno> {
    let mut korzen: Okno = 0;
    let mut rodzic: Okno = 0;
    let mut dzieci: *mut Okno = null_mut();
    let mut n: c_uint = 0;
    // SAFETY: `d` to otwarte połączenie X; wskaźniki wyjściowe wskazują lokalne zmienne.
    let ok = unsafe { (x.drzewo_okien)(d, okno, &mut korzen, &mut rodzic, &mut dzieci, &mut n) };
    if ok == 0 {
        return None;
    }
    if !dzieci.is_null() {
        // SAFETY: tablicę `dzieci` przydzielił XQueryTree i zwalnia ją XFree.
        unsafe {
            (x.zwolnij)(dzieci.cast());
        }
    }
    Some(rodzic)
}

impl X11 {
    /// Tworzy obiekt zapytań o okna; bez libX11 wszystkie metody zwracają None.
    pub fn new() -> Self {
        let xlib = biblioteka();
        if let Some(x) = xlib {
            // SAFETY: `x` pochodzi z załadowanej libX11; rejestrujemy funkcję o sygnaturze XErrorHandler.
            unsafe {
                (x.ustaw_obsluge_bledu)(Some(obsluga_bledu));
            }
        }
        X11 {
            zamek: Mutex::new(()),
            xlib,
        }
    }

    fn zapytaj<T>(
        &self,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
        zapytanie: impl FnOnce(&Xlib, *mut c_void, Okno) -> Option<T>,
    ) -> Result<Option<T>, Blad> {
        let Some(x) = self.xlib else {
            return Ok(None);
        };
        let _blokada = zajmij_zamek(&self.zamek, przerwanie)?;
        // SAFETY: XOpenDisplay(NULL) zwraca połączenie z serwerem X albo NULL; wskaźnik jest ważny do XCloseDisplay.
        let d = unsafe { (x.otworz_display)(null()) };
        if d.is_null() {
            return Ok(None);
        }
        BLAD_X11.with(|b| b.set(false));
        // SAFETY: `d` jest ważnym połączeniem z XOpenDisplay.
        let root = unsafe { (x.domyslne_okno)(d) };
        let wynik = zapytanie(&x, d, root);
        let blad = BLAD_X11.with(|b| b.get());
        // SAFETY: zamykamy połączenie otwarte przez XOpenDisplay, dokładnie raz.
        unsafe {
            (x.zamknij_display)(d);
        }
        if blad {
            return Ok(None);
        }
        Ok(wynik)
    }

    /// (x, y, szerokość, wysokość) okna na ekranie: początek okna tak, jak liczy go sterownik.
    pub fn geometria(
        &self,
        okno: Okno,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i32, i32, i32, i32)>, Blad> {
        self.zapytaj(przerwanie, |x, d, root| {
            let mut atrybuty = Atrybuty::nowe();
            // SAFETY: `d` to otwarte połączenie X; `atrybuty` wskazuje lokalną strukturę.
            if unsafe { (x.atrybuty_okna)(d, okno, &mut atrybuty) } == 0 {
                return None;
            }
            let mut gx: c_int = 0;
            let mut gy: c_int = 0;
            let mut _dziecko: Okno = 0;
            // SAFETY: `d` to otwarte połączenie X; wskaźniki wyjściowe wskazują lokalne zmienne.
            if unsafe { (x.przetlumacz_wspolrzedne)(d, okno, root, 0, 0, &mut gx, &mut gy, &mut _dziecko) } == 0 {
                return None;
            }
            Some((gx, gy, atrybuty.width, atrybuty.height))
        })
    }

    /// Rozmiar ekranu (okno główne).
    pub fn ekran(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<(i32, i32)>, Blad> {
        self.zapytaj(przerwanie, |x, d, root| {
            let mut atrybuty = Atrybuty::nowe();
            // SAFETY: `d` to otwarte połączenie X; `atrybuty` wskazuje lokalną strukturę.
            if unsafe { (x.atrybuty_okna)(d, root, &mut atrybuty) } == 0 {
                return None;
            }
            Some((atrybuty.width, atrybuty.height))
        })
    }

    /// Czy kliknięcie w punkcie ekranu dostanie okno najwyższego poziomu zawierające `okno` (ramka menedżera
    /// okien z klientem). Okno w punkcie wskazuje serwer X (XTranslateCoordinates z okna głównego): najwyższe
    /// widoczne, które przyjmuje wskaźnik, więc nakładka sterownika z kursorem agenta, przezroczysta dla
    /// kliknięć, nie przesłania celu. False, gdy kliknięcie dostałoby inne okno albo okienko podręczne (lista,
    /// menu, podpowiedź przeglądarki: override-redirect); None, gdy nie da się tego sprawdzić.
    pub fn na_wierzchu(
        &self,
        px: f64,
        py: f64,
        okno: Okno,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<bool>, Blad> {
        self.zapytaj(przerwanie, |x, d, root| {
            let mut szczyt = okno;
            let mut nast = okno;
            let mut znaleziono = false;
            for _ in 0..64 {
                let rodzic_okna = rodzic(x, d, nast)?;
                if rodzic_okna == root {
                    szczyt = nast;
                    znaleziono = true;
                    break;
                }
                nast = rodzic_okna;
            }
            if !znaleziono {
                return None;
            }
            let mut gx: c_int = 0;
            let mut gy: c_int = 0;
            let mut w_punkcie: Okno = 0;
            // SAFETY: `d` to otwarte połączenie X; wskaźniki wyjściowe wskazują lokalne zmienne.
            if unsafe {
                (x.przetlumacz_wspolrzedne)(
                    d,
                    root,
                    root,
                    px as c_int,
                    py as c_int,
                    &mut gx,
                    &mut gy,
                    &mut w_punkcie,
                )
            } == 0
            {
                return None;
            }
            if w_punkcie != szczyt {
                return Some(false);
            }
            let mut atrybuty = Atrybuty::nowe();
            // SAFETY: `d` to otwarte połączenie X; `atrybuty` wskazuje lokalną strukturę.
            if unsafe { (x.atrybuty_okna)(d, szczyt, &mut atrybuty) } == 0 {
                return None;
            }
            Some(atrybuty.map_state == MAPA_WIDOCZNE && atrybuty.override_redirect == 0)
        })
    }
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Stan {
        root: Okno,
        rodzice: HashMap<Okno, Okno>,
        dzieci: HashMap<Okno, Vec<Okno>>,
        w_punkcie: Option<Box<dyn Fn(i32, i32) -> Okno>>,
        podreczne: HashSet<Okno>,
        niewidoczne: HashSet<Okno>,
        blad_drzewa: HashSet<Okno>,
        blad_atrybutow: HashSet<Okno>,
        blad_przetlumaczenia: bool,
        blad_w_atrybutach: bool,
        blad_w_przetlumaczeniu: bool,
        blad_otwarcia: bool,
        punkty: Vec<(Okno, Okno, i32, i32)>,
        alokacje: Vec<Box<[Okno]>>,
        zwolnione: usize,
        otwarte: usize,
        zamkniete: usize,
        szerokosc: i32,
        wysokosc: i32,
    }

    thread_local! {
        static STAN: RefCell<Stan> = RefCell::new(Stan::default());
    }

    fn ustaw(stan: Stan) {
        STAN.with(|s| *s.borrow_mut() = stan);
    }

    unsafe extern "C" fn otworz_display(_nazwa: *const c_char) -> *mut c_void {
        STAN.with(|s| {
            let mut stan = s.borrow_mut();
            if stan.blad_otwarcia {
                return null_mut();
            }
            stan.otwarte += 1;
            std::ptr::dangling_mut::<c_void>()
        })
    }

    unsafe extern "C" fn zamknij_display(_d: *mut c_void) -> c_int {
        STAN.with(|s| {
            s.borrow_mut().zamkniete += 1;
        });
        0
    }

    unsafe extern "C" fn domyslne_okno(_d: *mut c_void) -> Okno {
        STAN.with(|s| s.borrow().root)
    }

    unsafe extern "C" fn drzewo_okien(
        _d: *mut c_void,
        okno: Okno,
        korzen: *mut Okno,
        rodzic: *mut Okno,
        dzieci: *mut *mut Okno,
        n: *mut c_uint,
    ) -> c_int {
        STAN.with(|s| {
            let mut stan = s.borrow_mut();
            if stan.blad_drzewa.contains(&okno) {
                return 0;
            }
            let Some(&rodzic_okna) = stan.rodzice.get(&okno) else {
                return 0;
            };
            let root = stan.root;
            let lista = stan.dzieci.get(&okno).cloned().unwrap_or_default();
            // SAFETY: wywołujący XQueryTree przekazał wskaźniki na poprawne zmienne wyjściowe.
            unsafe {
                *korzen = root;
                *rodzic = rodzic_okna;
                *n = lista.len() as c_uint;
            }
            if lista.is_empty() {
                // SAFETY: wywołujący przekazał wskaźnik na wskaźnik dzieci.
                unsafe {
                    *dzieci = null_mut();
                }
            } else {
                let tablica: Box<[Okno]> = lista.into_boxed_slice();
                let wskaznik = tablica.as_ptr().cast_mut();
                stan.alokacje.push(tablica);
                // SAFETY: wskaźnik wskazuje tablicę `n` okien trzymaną w `stan.alokacje` do końca testu.
                unsafe {
                    *dzieci = wskaznik;
                }
            }
            1
        })
    }

    unsafe extern "C" fn atrybuty_okna(_d: *mut c_void, okno: Okno, atrybuty: *mut Atrybuty) -> c_int {
        STAN.with(|s| {
            let stan = s.borrow_mut();
            if stan.blad_atrybutow.contains(&okno) {
                return 0;
            }
            if stan.blad_w_atrybutach {
                obsluga_bledu(null_mut(), null_mut());
            }
            let map_state = if stan.niewidoczne.contains(&okno) {
                0
            } else {
                MAPA_WIDOCZNE
            };
            let override_redirect = i32::from(stan.podreczne.contains(&okno));
            // SAFETY: wywołujący XGetWindowAttributes przekazał wskaźnik na poprawną strukturę.
            unsafe {
                (*atrybuty).width = stan.szerokosc;
                (*atrybuty).height = stan.wysokosc;
                (*atrybuty).map_state = map_state;
                (*atrybuty).override_redirect = override_redirect;
            }
            1
        })
    }

    #[allow(clippy::too_many_arguments)] // sygnatura C XTranslateCoordinates ma 8 argumentów
    unsafe extern "C" fn przetlumacz_wspolrzedne(
        _d: *mut c_void,
        z: Okno,
        do_okna: Okno,
        x: c_int,
        y: c_int,
        gx: *mut c_int,
        gy: *mut c_int,
        dziecko: *mut Okno,
    ) -> c_int {
        STAN.with(|s| {
            let mut stan = s.borrow_mut();
            stan.punkty.push((z, do_okna, x, y));
            if stan.blad_przetlumaczenia {
                return 0;
            }
            if stan.blad_w_przetlumaczeniu {
                obsluga_bledu(null_mut(), null_mut());
            }
            let okno = stan.w_punkcie.as_ref().map_or(0, |f| f(x, y));
            // SAFETY: wywołujący XTranslateCoordinates przekazał wskaźniki na poprawne zmienne wyjściowe.
            unsafe {
                *gx = 0;
                *gy = 0;
                *dziecko = okno;
            }
            1
        })
    }

    unsafe extern "C" fn zwolnij(wskaznik: *mut c_void) -> c_int {
        assert!(!wskaznik.is_null());
        STAN.with(|s| s.borrow_mut().zwolnione += 1);
        0
    }

    unsafe extern "C" fn ustaw_obsluge_bledu(_obsluga: Option<FnObslugaBledu>) -> Option<FnObslugaBledu> {
        None
    }

    fn atrapa() -> Xlib {
        Xlib {
            otworz_display,
            zamknij_display,
            domyslne_okno,
            drzewo_okien,
            atrybuty_okna,
            przetlumacz_wspolrzedne,
            zwolnij,
            ustaw_obsluge_bledu,
        }
    }

    fn x11() -> X11 {
        X11 {
            zamek: Mutex::new(()),
            xlib: Some(atrapa()),
        }
    }

    #[test]
    fn bez_biblioteki_wszystkie_zapytania_daja_none() {
        ustaw(Stan::default());
        let x = X11 {
            zamek: Mutex::new(()),
            xlib: None,
        };
        let mut przerwanie = || Ok(());
        assert!(x.geometria(7, &mut przerwanie).unwrap().is_none());
        assert!(x.ekran(&mut przerwanie).unwrap().is_none());
        assert!(x.na_wierzchu(10.0, 20.0, 7, &mut przerwanie).unwrap().is_none());
    }

    #[test]
    fn geometria_i_ekran_z_atrapy() {
        let mut stan = Stan {
            root: 1,
            szerokosc: 800,
            wysokosc: 600,
            ..Stan::default()
        };
        stan.rodzice.insert(30, 1);
        ustaw(stan);
        let x = x11();
        let mut przerwanie = || Ok(());
        assert_eq!(x.geometria(30, &mut przerwanie).unwrap(), Some((0, 0, 800, 600)));
        assert_eq!(x.ekran(&mut przerwanie).unwrap(), Some((800, 600)));
        STAN.with(|s| {
            let stan = s.borrow();
            assert_eq!(stan.otwarte, 2);
            assert_eq!(stan.zamkniete, 2);
            assert_eq!(stan.punkty, vec![(30, 1, 0, 0)]);
            assert_eq!(stan.zwolnione, 0);
        });
    }

    #[test]
    fn na_wierzchu_ramka_i_okienko_podreczne() {
        let mut stan = Stan {
            root: 1,
            szerokosc: 800,
            wysokosc: 600,
            w_punkcie: Some(Box::new(|x, _y| if x > 600 { 40 } else { 20 })),
            ..Stan::default()
        };
        stan.rodzice.extend([(30, 20), (20, 1), (40, 1), (50, 1)]);
        stan.dzieci.insert(30, vec![31, 32]);
        stan.podreczne.insert(40);
        ustaw(stan);
        let x = x11();
        let mut przerwanie = || Ok(());
        assert_eq!(x.na_wierzchu(100.7, 100.2, 30, &mut przerwanie).unwrap(), Some(true));
        assert_eq!(x.na_wierzchu(700.0, 500.0, 30, &mut przerwanie).unwrap(), Some(false));
        assert_eq!(x.na_wierzchu(100.0, 100.0, 50, &mut przerwanie).unwrap(), Some(false));
        assert_eq!(x.na_wierzchu(100.0, 100.0, 99, &mut przerwanie).unwrap(), None);
        assert_eq!(x.na_wierzchu(700.0, 500.0, 40, &mut przerwanie).unwrap(), Some(false));
        STAN.with(|s| s.borrow_mut().niewidoczne.insert(20));
        assert_eq!(x.na_wierzchu(100.0, 100.0, 30, &mut przerwanie).unwrap(), Some(false));
        STAN.with(|s| {
            let stan = s.borrow();
            assert_eq!(stan.punkty.first(), Some(&(1, 1, 100, 100)));
            assert!(stan.zwolnione >= 2);
        });
    }

    #[test]
    fn granica_64_przodkow() {
        let mut stan = Stan {
            root: 1,
            w_punkcie: Some(Box::new(|_, _| 163)),
            ..Stan::default()
        };
        for okno in 100..163 {
            stan.rodzice.insert(okno, okno + 1);
        }
        stan.rodzice.insert(163, 1);
        ustaw(stan);
        let x = x11();
        let mut przerwanie = || Ok(());
        assert_eq!(x.na_wierzchu(10.0, 10.0, 100, &mut przerwanie).unwrap(), Some(true));
        STAN.with(|s| {
            let mut stan = s.borrow_mut();
            stan.rodzice.insert(163, 164);
            stan.rodzice.insert(164, 1);
        });
        assert_eq!(x.na_wierzchu(10.0, 10.0, 100, &mut przerwanie).unwrap(), None);
    }

    #[test]
    fn bledy_xlib_daja_none_i_nie_zostawiaja_stanu() {
        let mut stan = Stan {
            root: 1,
            szerokosc: 800,
            wysokosc: 600,
            w_punkcie: Some(Box::new(|_, _| 20)),
            ..Stan::default()
        };
        stan.rodzice.extend([(30, 20), (20, 1)]);
        ustaw(stan);
        let x = x11();
        let mut przerwanie = || Ok(());

        STAN.with(|s| s.borrow_mut().blad_otwarcia = true);
        assert!(x.ekran(&mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_otwarcia = false);

        STAN.with(|s| s.borrow_mut().blad_drzewa.insert(30));
        assert!(x.na_wierzchu(10.0, 10.0, 30, &mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_drzewa.clear());

        STAN.with(|s| s.borrow_mut().blad_atrybutow.insert(1));
        assert!(x.ekran(&mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_atrybutow.clear());

        STAN.with(|s| s.borrow_mut().blad_przetlumaczenia = true);
        assert!(x.geometria(30, &mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_przetlumaczenia = false);

        STAN.with(|s| s.borrow_mut().blad_w_atrybutach = true);
        assert!(x.ekran(&mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_w_atrybutach = false);
        assert_eq!(x.ekran(&mut przerwanie).unwrap(), Some((800, 600)));

        STAN.with(|s| s.borrow_mut().blad_w_przetlumaczeniu = true);
        assert!(x.geometria(30, &mut przerwanie).unwrap().is_none());
        STAN.with(|s| s.borrow_mut().blad_w_przetlumaczeniu = false);
        assert_eq!(x.geometria(30, &mut przerwanie).unwrap(), Some((0, 0, 800, 600)));

        STAN.with(|s| {
            let stan = s.borrow();
            assert_eq!(stan.otwarte, stan.zamkniete);
        });
    }

    #[test]
    fn przerwanie_czekania_na_zamku() {
        let mut stan = Stan {
            root: 1,
            szerokosc: 800,
            wysokosc: 600,
            ..Stan::default()
        };
        stan.rodzice.insert(30, 1);
        ustaw(stan);
        let x = x11();
        let blokada = x.zamek.lock().unwrap();
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        let blad = x.ekran(&mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        STAN.with(|s| {
            let stan = s.borrow();
            assert_eq!(stan.otwarte, 0);
            assert_eq!(stan.zamkniete, 0);
        });
        drop(blokada);
        let mut nic = || Ok(());
        assert_eq!(x.ekran(&mut nic).unwrap(), Some((800, 600)));
    }
}
