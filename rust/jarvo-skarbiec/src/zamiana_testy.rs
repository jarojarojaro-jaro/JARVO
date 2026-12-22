//! Testy ponawiania zamiany plików przeniesione z `tests/test_wiedza.py` i `tests/test_kompilacja.py`
//! (wyrocznia c69cbc2b, bez zmian do 15860eb5).
//!
//! W Pythonie testy podmieniały `os.replace` (monkeypatch) i czekały prawdziwym `time.sleep`.
//! Tutaj pętla ponowień dostaje wstrzykniętą podmianę, klasyfikację WinError i sen, więc testy są
//! deterministyczne i nie czekają. Plik dołączany przez `#[cfg(test)] #[path = "zamiana_testy.rs"] mod zamiana_testy;`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use jarvo_rdzen::przenosne;

use super::{PROBY_ZAMIANY, Skarbiec, ZAJETY_PLIK, zamien_plik_z, zapisz_atomowo_z, zajety_plik_z};

static NUMER: AtomicU32 = AtomicU32::new(0);

struct Katalog(PathBuf);

impl Katalog {
    fn nowy() -> Self {
        let numer = NUMER.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!(
            "jarvo-skarbiec-zamiana-{}-{numer}",
            std::process::id()
        ));
        fs::create_dir_all(&sciezka).expect("katalog testu");
        let sciezka = jarvo_rdzen::system::realpath(sciezka.as_os_str()).expect("realpath katalogu testu");
        Self(sciezka)
    }

    fn sciezka(&self) -> &Path {
        &self.0
    }
}

impl Drop for Katalog {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn skarbiec(t: &Katalog) -> Skarbiec {
    let root = t.sciezka().join("knowledge");
    let stan = t.sciezka().join("state");
    fs::create_dir_all(&root).expect("katalog skarbca");
    fs::create_dir_all(&stan).expect("katalog stanu");
    Skarbiec::nowy(&root, &stan).expect("skarbiec")
}

#[test]
fn zamiana_pliku_ponawiana_gdy_zajety() {
    let t = Katalog::nowy();
    let sk = skarbiec(&t);

    let mut proby: Vec<PathBuf> = Vec::new();
    let mut snu: Vec<Duration> = Vec::new();
    {
        let prawdziwy = |z: &Path, na: &Path| przenosne::zamien(z, na);
        let mut zajety = |z: &Path, na: &Path| {
            proby.push(z.to_path_buf());
            if proby.len() < 3 {
                Err(io::Error::from_raw_os_error(32))
            } else {
                prawdziwy(z, na)
            }
        };
        let mut spij = |czas: Duration| snu.push(czas);
        sk.zapisz_plik_z("pojecia/zajety", "# Zajęty\n", true, &mut zajety, &mut spij)
            .expect("zapis po chwilowej blokadzie");
    }
    assert_eq!(proby.len(), 3);
    assert_eq!(
        fs::read_to_string(sk.root.join("pojecia/zajety.md")).expect("odczyt notatki"),
        "# Zajęty\n"
    );
    assert_eq!(
        snu,
        vec![Duration::from_millis(50), Duration::from_millis(100)]
    );

    let mut proby_odmowy: Vec<PathBuf> = Vec::new();
    let mut snu_odmowy: Vec<Duration> = Vec::new();
    let blad = {
        let mut odmowa = |z: &Path, _na: &Path| {
            proby_odmowy.push(z.to_path_buf());
            Err::<(), io::Error>(io::Error::new(io::ErrorKind::PermissionDenied, "brak uprawnień"))
        };
        let mut spij = |czas: Duration| snu_odmowy.push(czas);
        sk.zapisz_plik_z("pojecia/zajety", "# Inny\n", true, &mut odmowa, &mut spij)
            .expect_err("odmowa bez kodu zajętego pliku ma zwrócić błąd")
    };
    assert_eq!(proby_odmowy.len(), 1);
    assert!(snu_odmowy.is_empty());
    assert_eq!(
        blad.zrodlo_systemu().map(|e| e.kind()),
        Some(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(
        fs::read_to_string(sk.root.join("pojecia/zajety.md")).expect("odczyt notatki"),
        "# Zajęty\n"
    );

    sk.zapisz_plik("pojecia/zwykly", "# Zwykły\n")
        .expect("zwykły zapis bez blokady");
    assert_eq!(
        fs::read_to_string(sk.root.join("pojecia/zwykly.md")).expect("odczyt notatki"),
        "# Zwykły\n"
    );
}

#[test]
fn zrobione_po_zajetym_pliku() {
    // Asercja kompilacji `r["odrzucone"] == 1` należy do `jarvo-wiedza`; tutaj sprawdzamy
    // przeniesienie szkicu, którym kompilacja odrzuca szkic do `skrzynka/zrobione/`.
    let t = Katalog::nowy();
    let sk = skarbiec(&t);
    let skrzynka = sk.root.join("skrzynka");
    let zrobione = skrzynka.join("zrobione");
    fs::create_dir_all(&zrobione).expect("katalog zrobione");
    let zrodlo = skrzynka.join("szkic.md");
    let cel = zrobione.join("szkic.md");
    let tresc = "---\ntyp: fakt\ntytul: Coś\n---\nTreść.\n";
    fs::write(&zrodlo, tresc).expect("szkic");

    let mut proby: Vec<PathBuf> = Vec::new();
    let mut snu: Vec<Duration> = Vec::new();
    {
        let prawdziwy = |z: &Path, na: &Path| przenosne::zamien(z, na);
        let mut zajety = |z: &Path, na: &Path| {
            proby.push(z.to_path_buf());
            if proby.len() < 3 {
                Err(io::Error::from_raw_os_error(32))
            } else {
                prawdziwy(z, na)
            }
        };
        let mut spij = |czas: Duration| snu.push(czas);
        zamien_plik_z(&zrodlo, &cel, true, &mut zajety, &mut spij).expect("przeniesienie szkicu");
    }
    assert!(proby.len() >= 3);
    assert_eq!(proby.len(), 3);
    assert_eq!(
        snu,
        vec![Duration::from_millis(50), Duration::from_millis(100)]
    );
    assert!(!zrodlo.exists());
    let pozostale: Vec<PathBuf> = fs::read_dir(&skrzynka)
        .expect("skrzynka")
        .filter_map(Result::ok)
        .map(|w| w.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    assert!(pozostale.is_empty(), "zostały szkice: {pozostale:?}");
    assert_eq!(fs::read_to_string(&cel).expect("przeniesiony szkic"), tresc);

    // Znacznik blokady (bez wątku w nazwie) też jest podmieniany z ponowieniami.
    let znacznik = sk.stan.join("wiedza.lock");
    let mut proby_znacznika: Vec<PathBuf> = Vec::new();
    let mut snu_znacznika: Vec<Duration> = Vec::new();
    {
        let prawdziwy = |z: &Path, na: &Path| przenosne::zamien(z, na);
        let mut zajety = |z: &Path, na: &Path| {
            proby_znacznika.push(z.to_path_buf());
            if proby_znacznika.len() < 3 {
                Err(io::Error::from_raw_os_error(32))
            } else {
                prawdziwy(z, na)
            }
        };
        let mut spij = |czas: Duration| snu_znacznika.push(czas);
        zapisz_atomowo_z(&znacznik, "123 0\n", false, true, &mut zajety, &mut spij)
            .expect("zapis znacznika");
    }
    assert_eq!(proby_znacznika.len(), 3);
    assert_eq!(
        snu_znacznika,
        vec![Duration::from_millis(50), Duration::from_millis(100)]
    );
    assert_eq!(fs::read_to_string(&znacznik).expect("znacznik"), "123 0\n");
    let tmp = super::sciezka_tymczasowa(&znacznik, false);
    assert!(!tmp.exists());
    let oczekiwana = format!("wiedza.lock.{}.tmp", std::process::id());
    assert_eq!(tmp.file_name().and_then(|n| n.to_str()), Some(oczekiwana.as_str()));
}

#[test]
fn warunki_ponawiania_zamiany_pliku() {
    for kod in ZAJETY_PLIK {
        let blad = io::Error::from_raw_os_error(kod);
        assert!(zajety_plik_z(&blad, true), "WinError {kod} ma być ponawiany");
        assert!(!zajety_plik_z(&blad, false), "poza Windows nie ma winerror: {kod}");
    }
    for kod in [13, 16, 19, 34, 65] {
        let blad = io::Error::from_raw_os_error(kod);
        assert!(!zajety_plik_z(&blad, true), "WinError {kod} nie może być ponawiany");
    }
    let bez_kodu = io::Error::new(io::ErrorKind::PermissionDenied, "brak uprawnień");
    assert!(!zajety_plik_z(&bez_kodu, true));

    let mut proby = 0;
    let mut snu = Vec::new();
    {
        let mut zawsze = |_z: &Path, _na: &Path| {
            proby += 1;
            Err::<(), io::Error>(io::Error::from_raw_os_error(32))
        };
        let mut spij = |czas: Duration| snu.push(czas);
        let blad = zamien_plik_z(Path::new("zrodlo"), Path::new("cel"), true, &mut zawsze, &mut spij)
            .expect_err("trwała blokada ma zwrócić błąd");
        assert_eq!(
            blad.zrodlo_systemu().and_then(|e| e.raw_os_error()),
            Some(32)
        );
    }
    assert_eq!(proby, PROBY_ZAMIANY);
    assert_eq!(snu.len(), (PROBY_ZAMIANY - 1) as usize);
    assert_eq!(snu.first(), Some(&Duration::from_millis(50)));
    assert_eq!(snu.last(), Some(&Duration::from_millis(450)));

    let mut proby = 0;
    let mut snu = Vec::new();
    {
        let mut inny = |_z: &Path, _na: &Path| {
            proby += 1;
            Err::<(), io::Error>(io::Error::from_raw_os_error(2))
        };
        let mut spij = |czas: Duration| snu.push(czas);
        let blad = zamien_plik_z(Path::new("zrodlo"), Path::new("cel"), true, &mut inny, &mut spij)
            .expect_err("inny błąd ma zwrócić od razu");
        assert_eq!(blad.zrodlo_systemu().and_then(|e| e.raw_os_error()), Some(2));
    }
    assert_eq!(proby, 1);
    assert!(snu.is_empty());
}
