//! Test kolejności `fsync` archiwum przed zapisem `MEMORY.md` przeniesiony z
//! `tests/test_wiedza_mozg.py::test_ponowienie_po_awarii_zamiany_memory_kolejnosc_fsync`
//! (wyrocznia c69cbc2b, bez zmian do 15860eb5).

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

use jarvo_rdzen::blad::Blad;

use super::{synchronizuj_pamiec_z, zapisz_jak_hermes};
use crate::skarbiec::{ARCHIWUM_PAMIECI, SEPARATOR_PAMIECI, Skarbiec};

static NUMER: AtomicU32 = AtomicU32::new(0);

struct Katalog(PathBuf);

impl Katalog {
    fn nowy() -> Self {
        let numer = NUMER.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!("jarvo-skarbiec-pamiec-{}-{numer}", std::process::id()));
        let _ = fs::remove_dir_all(&sciezka);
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

struct ZmiennaDzis {
    stara: Option<std::ffi::OsString>,
}

impl ZmiennaDzis {
    fn ustaw(wartosc: &str) -> Self {
        let stara = std::env::var_os("WIEDZA_DZIS");
        // SAFETY: test ustawia `WIEDZA_DZIS` pod strażnikiem, który przywraca poprzednią wartość w `Drop`.
        unsafe { std::env::set_var("WIEDZA_DZIS", wartosc) };
        Self { stara }
    }
}

impl Drop for ZmiennaDzis {
    fn drop(&mut self) {
        // SAFETY: przywracamy wartość zmiennej ustawionej przez `ZmiennaDzis::ustaw` w tym samym teście.
        unsafe {
            match &self.stara {
                Some(w) => std::env::set_var("WIEDZA_DZIS", w),
                None => std::env::remove_var("WIEDZA_DZIS"),
            }
        }
    }
}

#[test]
fn test_ponowienie_po_awarii_zamiany_memory_kolejnosc_fsync() {
    let katalog = Katalog::nowy();
    let dane = katalog.sciezka().join("dane");
    let profil = dane.join("profiles").join("jarvo");
    let memories = profil.join("memories");
    fs::create_dir_all(&memories).expect("katalog pamięci");
    fs::write(
        profil.join("config.yaml"),
        "model:\n  default: x\nmemory:\n  memory_char_limit: 300\n  user_char_limit: 200\n  provider: jarvo-wiedza\n",
    )
    .expect("config.yaml");
    let plik = memories.join("MEMORY.md");
    let archiwum = profil.join(ARCHIWUM_PAMIECI);
    let mut wpisy_pelne = vec![
        format!("Archiwalny 0:\nlinia A\n{}", "z".repeat(40)),
        format!("Archiwalny 1: {}", "y".repeat(45)),
    ];
    for i in 2..5 {
        wpisy_pelne.push(format!("Archiwalny {i}: {}", "x".repeat(45)));
    }
    fs::write(&plik, wpisy_pelne.join(SEPARATOR_PAMIECI)).expect("MEMORY.md");
    fs::write(memories.join("USER.md"), "JARO pisze krótko").expect("USER.md");
    let root = dane.join("jarvo").join("knowledge");
    let stan = dane.join("jarvo").join("state");
    fs::create_dir_all(&root).expect("katalog skarbca");
    fs::create_dir_all(&stan).expect("katalog stanu");
    let sk = Skarbiec::nowy(&root, &stan).expect("skarbiec");
    let _dzis = ZmiennaDzis::ustaw("2026-12-13");

    let kolejnosc = RefCell::new(Vec::<&'static str>::new());
    let mut blad_pamieci = true;
    let mut fsync_sledzony = |f: &fs::File| -> std::io::Result<()> {
        kolejnosc.borrow_mut().push("fsync");
        f.sync_all()
    };
    let mut zapisz_z_awaria = |p_cel: &Path, tresc: &str| -> Result<(), Blad> {
        kolejnosc.borrow_mut().push("zapisz_pamiec");
        if blad_pamieci && p_cel == plik.as_path() {
            blad_pamieci = false;
            return Err(Blad::systemu(
                std::io::Error::other("tymczasowa blokada MEMORY.md"),
                &plik,
            ));
        }
        zapisz_jak_hermes(p_cel, tresc)
    };

    let r1 = synchronizuj_pamiec_z(
        &sk,
        &profil,
        "jarvo",
        "",
        &mut fsync_sledzony,
        &mut zapisz_z_awaria,
    )
    .expect("synchronizuj_pamiec");
    assert_eq!(r1.get("ponow").and_then(Value::as_bool), Some(true));
    let tresc_archiwum = fs::read_to_string(&archiwum).expect("archiwum");
    assert_eq!(tresc_archiwum.matches("Archiwalny 0:").count(), 1);
    assert_eq!(
        kolejnosc.borrow().iter().take(2).copied().collect::<Vec<_>>(),
        vec!["fsync", "zapisz_pamiec"]
    );

    // ponowienie kolejnego dnia kończy odchudzanie bez duplikowania wpisów w archiwum
    // SAFETY: ten sam test zmienia `WIEDZA_DZIS`; strażnik `_dzis` przywraca wartość w `Drop`.
    unsafe { std::env::set_var("WIEDZA_DZIS", "2026-12-14") };
    let r2 = synchronizuj_pamiec_z(
        &sk,
        &profil,
        "jarvo",
        "",
        &mut fsync_sledzony,
        &mut zapisz_z_awaria,
    )
    .expect("synchronizuj_pamiec");
    assert!(r2.get("archiwum").and_then(Value::as_i64).unwrap_or(0) >= 2);
    let tresc_archiwum = fs::read_to_string(&archiwum).expect("archiwum");
    assert_eq!(tresc_archiwum.matches("Archiwalny 0:").count(), 1);
    assert_eq!(tresc_archiwum.matches("Archiwalny 1:").count(), 1);
    let pamiec = fs::read_to_string(&plik).expect("MEMORY.md");
    assert!(!pamiec.contains("Archiwalny 0:"));
}
