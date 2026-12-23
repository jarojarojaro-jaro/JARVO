//! Alokator i oddawanie pamięci systemowi.
//!
//! Linux z glibc: alokator systemu z dwiema arenami. `malloc_trim` zwraca każdą wolną stronę 4 KB, także ze środka
//! sterty, więc po dużym odczycie zostaje tyle, ile zajmują dane. mimalloc zwraca tylko całe puste strony 64 KB i 512 KB,
//! osobne dla każdego wątku i rozmiaru: przy tych samych danych proces zajmował o ponad 100 MB więcej.

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod alokator {
    #[global_allocator]
    static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

    pub(crate) fn uruchom() {}

    /// Pamięć roboczą po dużym odczycie oddaje systemowi od razu; alokator robi to sam dopiero przy kolejnej pracy.
    pub(crate) fn oddaj() {
        unsafe extern "C" {
            fn mi_collect(force: bool);
        }
        // SAFETY: funkcja mimalloca bez wskaźników, porządkuje stertę bieżącego wątku.
        unsafe { mi_collect(true) }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod alokator {
    use std::sync::OnceLock;
    use std::thread::Thread;
    use std::time::{Duration, Instant};

    /// Areny bez limitu (8 na rdzeń) trzymałyby osobne wolne strony dla każdego wątku.
    const ARENY: libc::c_int = 2;
    /// Większe bloki dostają własne mapowanie i wracają do systemu od razu po zwolnieniu.
    const WLASNE_MAPOWANIE: libc::c_int = 256 * 1024;
    const CO_ILE: Duration = Duration::from_secs(5);
    /// O tyle musi urosnąć proces od ostatniego sprzątania, żeby opłacało się od razu przejść całą stertę.
    const PRZYROST: usize = 16 << 20;
    /// Mniejszy przyrost wraca do systemu przy rzadszym sprzątaniu.
    const MALY_PRZYROST: usize = 4 << 20;
    const RZADZIEJ: Duration = Duration::from_secs(30);

    static SPRZATACZ: OnceLock<Thread> = OnceLock::new();

    pub(crate) fn uruchom() {
        // SAFETY: mallopt przyjmuje liczby; wołane przed startem innych wątków.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, ARENY);
            libc::mallopt(libc::M_MMAP_THRESHOLD, WLASNE_MAPOWANIE);
        }
        let watek = std::thread::Builder::new()
            .name("jarvo-pamiec".to_owned())
            .spawn(sprzataj);
        if let Ok(w) = watek {
            let _ = SPRZATACZ.set(w.thread().clone());
        }
    }

    /// Po dużym odczycie: sprzątanie od razu, w osobnym wątku, żeby odpowiedź na nie nie czekała.
    pub(crate) fn oddaj() {
        if let Some(w) = SPRZATACZ.get() {
            w.unpark();
        }
    }

    fn sprzataj() {
        let (mut po_sprzataniu, mut kiedy) = (0, Instant::now());
        loop {
            std::thread::park_timeout(CO_ILE);
            let Some(teraz) = anonimowa() else { return };
            let prog = if kiedy.elapsed() < RZADZIEJ {
                PRZYROST
            } else {
                MALY_PRZYROST
            };
            if teraz > po_sprzataniu + prog {
                // SAFETY: malloc_trim nie przyjmuje wskaźników i sam blokuje areny.
                unsafe { libc::malloc_trim(0) };
                (po_sprzataniu, kiedy) = (anonimowa().unwrap_or(teraz), Instant::now());
            } else {
                po_sprzataniu = po_sprzataniu.min(teraz);
            }
        }
    }

    /// Bajty prywatnej pamięci procesu w RAM.
    fn anonimowa() -> Option<usize> {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let mut pola = statm.split(' ').skip(1).map_while(|p| p.parse::<usize>().ok());
        let (w_ram, z_plikow) = (pola.next()?, pola.next()?);
        // SAFETY: sysconf przyjmuje samą liczbę.
        let strona = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
        Some(w_ram.saturating_sub(z_plikow) * strona)
    }
}

pub(crate) use alokator::{oddaj, uruchom};
