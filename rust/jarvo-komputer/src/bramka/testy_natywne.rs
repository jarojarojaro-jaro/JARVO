//! Budzenie Komputera: kiedy bramka uruchamia usługę, a kiedy szanuje decyzję właściciela.

use super::*;
use jarvo_fundament::testowe::Katalog;
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Komputer {
    katalog: Katalog,
    ustawienia: PathBuf,
    dostepny: AtomicBool,
    uruchomienia: AtomicUsize,
}

impl Komputer {
    fn nowy() -> Self {
        let katalog = Katalog::nowy();
        let stan = kanal::katalog_stanu(katalog.sciezka());
        std::fs::create_dir_all(&stan).unwrap();
        Self {
            katalog,
            ustawienia: stan.join("ustawienia.json"),
            dostepny: AtomicBool::new(false),
            uruchomienia: AtomicUsize::new(0),
        }
    }

    fn obudz(&self, uruchom: impl FnOnce() -> bool) -> bool {
        obudz_z(
            self.katalog.sciezka().to_str().unwrap(),
            || self.dostepny.load(Ordering::SeqCst),
            |_, _| uruchom(),
        )
    }

    /// Start usługi trwa chwilę, a po nim kanał odpowiada.
    fn uruchom(&self) -> bool {
        self.uruchomienia.fetch_add(1, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(150));
        std::fs::write(&self.ustawienia, r#"{"wlaczony": true, "okno": true}"#).unwrap();
        self.dostepny.store(true, Ordering::SeqCst);
        true
    }

    /// Wynik budzenia i liczba uruchomień przy niedostępnej usłudze z ustawieniami `ustawienia`.
    fn z_ustawieniami(&self, ustawienia: &str) -> (bool, usize) {
        self.dostepny.store(false, Ordering::SeqCst);
        self.uruchomienia.store(0, Ordering::SeqCst);
        std::fs::write(&self.ustawienia, ustawienia).unwrap();
        (self.obudz(|| self.uruchom()), self.uruchomienia.load(Ordering::SeqCst))
    }
}

/// Świeża instalacja: dwa zadania naraz uruchamiają usługę dokładnie raz, a drugie po zwolnieniu blokady widzi działający
/// Komputer.
#[test]
fn dwa_budzenia_naraz_uruchamiaja_komputer_raz() {
    let k = Komputer::nowy();
    let bariera = Barrier::new(2);
    let budz = || {
        bariera.wait();
        k.obudz(|| k.uruchom())
    };
    let wyniki = thread::scope(|s| [s.spawn(budz), s.spawn(budz)].map(|w| w.join().unwrap()));
    assert_eq!(wyniki, [true, true]);
    assert_eq!(k.uruchomienia.load(Ordering::SeqCst), 1);
}

#[test]
fn budzi_tylko_uspiony_albo_niewlaczany_komputer() {
    let k = Komputer::nowy();
    for (ustawienia, wynik) in [
        (r#"{"wlaczony": false, "uspiony": true}"#, (true, 1)),
        // wyłączony przez właściciela
        (r#"{"wlaczony": false}"#, (false, 0)),
        ("{nie-json", (false, 0)),
    ] {
        assert_eq!(k.z_ustawieniami(ustawienia), wynik, "{ustawienia}");
    }
    // brak Chrome: uruchomienie się nie udaje
    std::fs::remove_file(&k.ustawienia).unwrap();
    let mut proby = 0;
    assert!(!k.obudz(|| {
        proby += 1;
        false
    }));
    assert_eq!(proby, 1);
}
