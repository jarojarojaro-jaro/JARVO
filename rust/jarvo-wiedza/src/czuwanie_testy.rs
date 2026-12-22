//! Testy czuwania i snu przeniesione z `tests/test_styl_plugin.py` (wyrocznia c69cbc2b, bez zmian do 15860eb5).
//!
//! W Pythonie podmieniano wnętrze (`_mac`, `subprocess.Popen`, `ctypes.WinDLL`), czego nie da się sprawdzić
//! przez cienki styk. Tutaj działają prawdziwe klasy `Czuwanie` i `StanSnu` ze wstrzykniętym zegarem i systemem.
//! Plik jest dołączany na końcu `czuwanie.rs` przez `#[cfg(test)] #[path="czuwanie_testy.rs"] mod testy;`.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::{
    Czuwanie, ES_CONTINUOUS, ES_SYSTEM_REQUIRED, NAJDLUZEJ_S, STAN_SNU_S, StanSnu, ciemne, rutyny_czekaja,
};

struct Zegar {
    czas: Arc<Mutex<f64>>,
}

impl Zegar {
    fn nowy(poczatek: f64) -> Self {
        Self {
            czas: Arc::new(Mutex::new(poczatek)),
        }
    }

    fn f(&self) -> Box<dyn Fn() -> f64 + Send + Sync> {
        let czas = Arc::clone(&self.czas);
        Box::new(move || *czas.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn ustaw(&self, wartosc: f64) {
        *self.czas.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    fn dodaj(&self, delta: f64) {
        *self.czas.lock().unwrap_or_else(|e| e.into_inner()) += delta;
    }
}

struct Sprzatanie(Czuwanie);

impl Drop for Sprzatanie {
    fn drop(&mut self) {
        let mut stan = self.0.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = stan.zwolnienie.take() {
            t.anuluj();
        }
        if let Some(t) = stan.straznik.take() {
            t.anuluj();
        }
        if let Some(mut proc) = stan.proc.take() {
            let _ = proc.kill();
            let _ = proc.wait();
        }
    }
}

#[cfg(unix)]
fn dziecko_zywe() -> Child {
    Command::new("sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep")
}

#[cfg(windows)]
fn dziecko_zywe() -> Child {
    Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("ping")
}

fn wstaw_zywe_dziecko(c: &Czuwanie) {
    let mut stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    assert!(stan.proc.is_none(), "poprzedni proces nie został posprzątany");
    stan.proc = Some(dziecko_zywe());
}

fn pid_procesu(c: &Czuwanie) -> Option<u32> {
    let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    stan.proc.as_ref().map(Child::id)
}

#[cfg(unix)]
fn proces_zywy(pid: u32) -> bool {
    // SAFETY: kill z sygnałem 0 tylko sprawdza istnienie procesu, nie wysyła sygnału.
    unsafe { super::kill(pid as i32, 0) == 0 }
}

#[test]
fn czuwanie_trzyma_blokade_do_konca_ostatniego_zapytania() {
    let zegar = Zegar::nowy(0.0);
    let c = Czuwanie::z_zegarem("darwin", zegar.f());
    let _sprzatanie = Sprzatanie(c.clone());
    wstaw_zywe_dziecko(&c);
    let pid = pid_procesu(&c).expect("proces zastępczy");

    let mut stany = Vec::new();
    c.start("a");
    stany.push(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    c.start("b");
    assert_eq!(pid_procesu(&c), Some(pid)); // żywy proces nie jest wymieniany
    c.stop("a");
    c.zwolnij(); // termin zwolnienia minął, ale "b" jeszcze trwa
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    assert_eq!(stany, vec![true]);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
    }

    c.stop("b");
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_some());
    }
    assert_eq!(pid_procesu(&c), Some(pid));
    c.start("c"); // następne zapytanie tury przed upływem PO_ZAPYTANIU_S
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
    }
    assert_eq!(pid_procesu(&c), Some(pid));
    assert_eq!(stany, vec![true]);
    c.stop("c");
    c.zwolnij();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    stany.push(c.trzyma());
    assert_eq!(stany, vec![true, false]);

    wstaw_zywe_dziecko(&c);
    let pid2 = pid_procesu(&c).expect("proces zastępczy");
    c.start("zgubione"); // koniec nigdy nie przyszedł
    assert_eq!(pid_procesu(&c), Some(pid2));
    stany.push(c.trzyma());
    zegar.ustaw(NAJDLUZEJ_S + 1.0);
    c.start("d");
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid2)); // wygasłe zapytanie nie wymienia żywego procesu
    c.stop("d");
    c.zwolnij();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    stany.push(c.trzyma());
    assert_eq!(stany, vec![true, false, true, false]);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.is_empty());
        assert!(stan.anon.is_empty());
        assert!(stan.proc.is_none());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
    }
}

#[test]
fn czuwanie_na_linuksie_nic_nie_robi() {
    let c = Czuwanie::nowy("linux");
    c.start("a");
    c.start("");
    c.stop("a");
    assert!(!c.trzyma());
    let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
    assert!(stan.proc.is_none());
    assert!(stan.watek.is_none());
    assert!(stan.zapytania.is_empty());
    assert!(stan.anon.is_empty());
    assert!(stan.zwolnienie.is_none());
    assert!(stan.straznik.is_none());
}

#[test]
fn czuwanie_ident_zapytania_jak_python() {
    assert_eq!(super::ident_zapytania(&json!({})), "");
    assert_eq!(super::ident_zapytania(&json!({"api_request_id": null})), "");
    assert_eq!(super::ident_zapytania(&json!({"api_request_id": ""})), "");
    assert_eq!(super::ident_zapytania(&json!({"api_request_id": "a"})), "a");
    assert_eq!(super::ident_zapytania(&json!({"api_request_id": 7})), "7");
}

#[test]
fn czuwanie_kilka_zapytan_blad_anonimowe_i_straznik() {
    let zegar = Zegar::nowy(0.0);
    let c = Czuwanie::z_zegarem("darwin", zegar.f());
    let _sprzatanie = Sprzatanie(c.clone());

    // Dwa zapytania z id: błąd jednego (api_request_error -> stop) nie zwalnia blokady.
    wstaw_zywe_dziecko(&c);
    let pid = pid_procesu(&c).expect("proces zastępczy");
    c.start("r1");
    c.start("r2");
    c.stop("r1");
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_some());
    }
    c.stop("r2");
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_some());
        assert!(stan.straznik.is_none());
    }
    assert_eq!(pid_procesu(&c), Some(pid));
    c.zwolnij();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.is_empty());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
    }

    // Dwa równoległe zapytania bez api_request_id nie znoszą się wzajemnie.
    wstaw_zywe_dziecko(&c);
    let pid = pid_procesu(&c).expect("proces zastępczy");
    c.start("");
    c.start("");
    c.stop("");
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
        assert_eq!(stan.anon.len(), 1);
    }
    c.stop("");
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_some());
        assert!(stan.anon.is_empty());
    }
    assert_eq!(pid_procesu(&c), Some(pid));
    c.zwolnij();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.anon.is_empty());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
    }

    // Zgubione zapytanie przy stop() innego (po upływie NAJDLUZEJ_S): stop() przycina wygasłe i planuje zwolnienie.
    wstaw_zywe_dziecko(&c);
    let pid = pid_procesu(&c).expect("proces zastępczy");
    c.start("zgubione");
    zegar.ustaw(100.0);
    c.start("ok");
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.contains_key("zgubione"));
        assert!(stan.zapytania.contains_key("ok"));
    }
    zegar.ustaw(NAJDLUZEJ_S + 10.0);
    c.stop("ok");
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.is_empty());
        assert!(stan.zwolnienie.is_some());
    }
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    c.zwolnij();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.is_empty());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
    }

    // Jedno zgubione zapytanie bez żadnego kolejnego wywołania: strażnik pilnuj_limit zwalnia blokadę.
    wstaw_zywe_dziecko(&c);
    let pid = pid_procesu(&c).expect("proces zastępczy");
    c.start("samotne");
    assert!(c.trzyma());
    assert_eq!(pid_procesu(&c), Some(pid));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.straznik.is_some());
        assert!(stan.zwolnienie.is_none());
    }
    zegar.dodaj(NAJDLUZEJ_S + 1.0);
    c.pilnuj_limit();
    assert!(!c.trzyma());
    assert_eq!(pid_procesu(&c), None);
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zapytania.is_empty());
        assert!(stan.anon.is_empty());
        assert!(stan.straznik.is_none());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.proc.is_none());
    }
}

#[test]
fn czuwanie_padniety_caffeinate_i_brak_binarki() {
    let ma_caffeinate = Path::new("/usr/bin/caffeinate").exists();
    if ma_caffeinate {
        // Prawdziwy proces caffeinate: start, śmierć z zewnątrz, ponowny start i zamknięcie.
        let c = Czuwanie::nowy("darwin");
        let _sprzatanie = Sprzatanie(c.clone());
        c.start("a");
        assert!(c.trzyma());
        let pid_a = {
            let mut stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            let proc = stan.proc.as_mut().expect("caffeinate powinien wystartować");
            assert!(matches!(proc.try_wait(), Ok(None)));
            proc.id()
        };
        {
            let mut stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            let proc = stan.proc.as_mut().expect("proces caffeinate");
            proc.kill().expect("kill caffeinate");
            proc.wait().expect("wait caffeinate");
        }
        c.start("b");
        assert!(c.trzyma());
        let pid_b = {
            let mut stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            let proc = stan.proc.as_mut().expect("nowy caffeinate");
            assert!(matches!(proc.try_wait(), Ok(None)));
            proc.id()
        };
        assert_ne!(pid_a, pid_b);
        c.stop("a");
        assert!(c.trzyma());
        assert_eq!(pid_procesu(&c), Some(pid_b));
        {
            let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.zwolnienie.is_none());
        }
        c.stop("b");
        assert!(c.trzyma());
        assert_eq!(pid_procesu(&c), Some(pid_b));
        {
            let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.zwolnienie.is_some());
        }
        c.zwolnij();
        assert!(!c.trzyma());
        #[cfg(unix)]
        assert!(!proces_zywy(pid_b));
        {
            let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.proc.is_none());
            assert!(stan.zapytania.is_empty());
            assert!(stan.zwolnienie.is_none());
            assert!(stan.straznik.is_none());
        }
    } else {
        // Brak /usr/bin/caffeinate: bez wyjątku, trzyma=false, brak timera.
        let c = Czuwanie::nowy("darwin");
        let _sprzatanie = Sprzatanie(c.clone());
        c.start("x");
        assert!(!c.trzyma());
        {
            let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.proc.is_none());
            assert!(stan.straznik.is_none());
            assert!(stan.zwolnienie.is_none());
        }
        c.stop("x");
        {
            let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.zapytania.is_empty());
            assert!(stan.zwolnienie.is_none());
        }
    }

    // Żywy proces zastępczy: start nie uruchamia nowego, a zakończenie obu zapytań zamyka prawdziwy proces.
    let zegar = Zegar::nowy(0.0);
    let c2 = Czuwanie::z_zegarem("darwin", zegar.f());
    let _sprzatanie2 = Sprzatanie(c2.clone());
    wstaw_zywe_dziecko(&c2);
    let pid = {
        let mut stan = c2.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let proc = stan.proc.as_mut().expect("proces zastępczy");
        assert!(matches!(proc.try_wait(), Ok(None)));
        proc.id()
    };
    c2.start("a");
    c2.start("b");
    assert!(c2.trzyma());
    assert_eq!(pid_procesu(&c2), Some(pid));
    {
        let mut stan = c2.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let proc = stan.proc.as_mut().expect("proces zastępczy");
        assert_eq!(proc.id(), pid);
        assert!(matches!(proc.try_wait(), Ok(None)));
    }
    c2.stop("a");
    assert!(c2.trzyma());
    assert_eq!(pid_procesu(&c2), Some(pid));
    {
        let stan = c2.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
    }
    c2.stop("b");
    assert!(c2.trzyma());
    assert_eq!(pid_procesu(&c2), Some(pid));
    {
        let stan = c2.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_some());
    }
    c2.zwolnij();
    assert!(!c2.trzyma());
    #[cfg(unix)]
    assert!(!proces_zywy(pid));
    assert_eq!(pid_procesu(&c2), None);
    {
        let stan = c2.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.proc.is_none());
        assert!(stan.zapytania.is_empty());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
    }

    // Padnięty proces zastępczy bez binarki: kolejny start próbuje uruchomić caffeinate i kończy się czysto.
    if !ma_caffeinate {
        let zegar2 = Zegar::nowy(0.0);
        let c3 = Czuwanie::z_zegarem("darwin", zegar2.f());
        let _sprzatanie3 = Sprzatanie(c3.clone());
        wstaw_zywe_dziecko(&c3);
        c3.start("a");
        assert!(c3.trzyma());
        {
            let mut stan = c3.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            let proc = stan.proc.as_mut().expect("proces zastępczy");
            proc.kill().expect("kill");
            proc.wait().expect("wait");
        }
        c3.start("b");
        assert!(!c3.trzyma());
        {
            let stan = c3.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
            assert!(stan.straznik.is_none());
            assert!(stan.zwolnienie.is_none());
        }
        assert!(!c3.rdzen.watcher.chce.load(Ordering::SeqCst));
    }
}

#[test]
fn czuwanie_windows_watek_i_uszkodzony_junction() {
    // Część o złamanym junctionie na Windows sprawdza test Rusta
    // jarvo_rdzen::przenosne::testy::zlamany_junction_na_windows_usuwany_jak_katalog.
    let zegar = Zegar::nowy(0.0);
    let c = Czuwanie::z_zegarem("win32", zegar.f());
    let _sprzatanie = Sprzatanie(c.clone());
    c.start("w1");
    assert!(c.trzyma());
    assert_eq!(ES_CONTINUOUS, 0x8000_0000);
    assert_eq!(ES_SYSTEM_REQUIRED, 0x0000_0001);
    assert_eq!(ES_CONTINUOUS | ES_SYSTEM_REQUIRED, 0x8000_0001);
    assert!(c.rdzen.watcher.chce.load(Ordering::SeqCst));
    let id = {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let watek = stan.watek.as_ref().expect("wątek czuwania");
        assert!(!watek.is_finished());
        assert_eq!(watek.thread().name(), Some("jarvo-czuwanie"));
        watek.thread().id()
    };
    std::thread::sleep(Duration::from_millis(20));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let watek = stan.watek.as_ref().expect("wątek czuwania");
        assert!(!watek.is_finished());
        assert_eq!(watek.thread().name(), Some("jarvo-czuwanie"));
        assert_eq!(watek.thread().id(), id);
    }
    c.stop("w1");
    assert!(c.trzyma());
    assert!(c.rdzen.watcher.chce.load(Ordering::SeqCst));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_some());
        let watek = stan.watek.as_ref().expect("wątek czuwania");
        assert!(!watek.is_finished());
        assert_eq!(watek.thread().id(), id);
    }
    c.zwolnij();
    assert!(!c.trzyma());
    assert!(!c.rdzen.watcher.chce.load(Ordering::SeqCst));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        assert!(stan.zwolnienie.is_none());
        assert!(stan.straznik.is_none());
        assert!(stan.zapytania.is_empty());
    }
    std::thread::sleep(Duration::from_millis(20));
    {
        let stan = c.rdzen.stan.lock().unwrap_or_else(|e| e.into_inner());
        let watek = stan.watek.as_ref().expect("wątek czuwania");
        assert!(!watek.is_finished());
        assert_eq!(watek.thread().id(), id);
    }
}

#[test]
fn rutyny_na_macu_czekaja_na_pelne_wybudzenie() {
    // Owinięcie cron.scheduler.get_due_jobs zostaje w cienkim Pythonie; tutaj StanSnu, ciemne i rutyny_czekaja.
    let wyjscie = Arc::new(Mutex::new(
        "Current System Capabilities are: CPU Network \nCurrent Power State: 4\n".to_owned(),
    ));
    let wolania = Arc::new(Mutex::new(0usize));
    let odczyt = Arc::clone(&wyjscie);
    let licznik = Arc::clone(&wolania);
    let wykonaj = Box::new(move || {
        *licznik.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        odczyt.lock().unwrap_or_else(|e| e.into_inner()).clone()
    });
    let zegar = Zegar::nowy(100.0);
    let stan = StanSnu::z_funkcjami("darwin", zegar.f(), wykonaj);
    assert!(rutyny_czekaja(Some(&stan)));
    assert!(ciemne(Some(&stan)));
    assert_eq!(*wolania.lock().unwrap_or_else(|e| e.into_inner()), 1);
    // Drugie wywołanie w tym samym czasie korzysta z pamięci stanu 10 s.
    assert!(rutyny_czekaja(Some(&stan)));
    assert_eq!(*wolania.lock().unwrap_or_else(|e| e.into_inner()), 1);
    *wyjscie.lock().unwrap_or_else(|e| e.into_inner()) =
        "Current System Capabilities are: CPU Graphics Audio Network \n".to_owned();
    assert!(rutyny_czekaja(Some(&stan)));
    assert_eq!(*wolania.lock().unwrap_or_else(|e| e.into_inner()), 1);
    zegar.dodaj(STAN_SNU_S);
    assert!(!rutyny_czekaja(Some(&stan)));
    assert!(!ciemne(Some(&stan)));
    assert_eq!(*wolania.lock().unwrap_or_else(|e| e.into_inner()), 2);
    *wyjscie.lock().unwrap_or_else(|e| e.into_inner()) =
        "Current System Capabilities are: CPU Audio Network \n".to_owned();
    zegar.dodaj(STAN_SNU_S);
    assert!(!rutyny_czekaja(Some(&stan)));
    assert!(!ciemne(Some(&stan)));
    assert_eq!(*wolania.lock().unwrap_or_else(|e| e.into_inner()), 3);
    let wykonaj_zle: Box<dyn Fn() -> String + Send + Sync> = Box::new(|| panic!("brak pmset"));
    let zle = StanSnu::z_funkcjami("darwin", Zegar::nowy(0.0).f(), wykonaj_zle);
    assert!(!zle.ciemne());
    assert!(!rutyny_czekaja(Some(&zle)));
    let linux = StanSnu::nowy("linux");
    assert!(!rutyny_czekaja(Some(&linux)));
    assert!(!ciemne(Some(&linux)));
}
