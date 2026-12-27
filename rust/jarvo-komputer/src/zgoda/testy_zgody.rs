//! Zgoda właściciela z karty kanbana i z kliknięcia w panelu (docs/KOMPUTER.md §6) oraz karta pracownika z bramki.

use super::*;
use jarvo_fundament::testowe::Katalog;
use serde_json::json;
use std::thread;

type Wpis = Map<String, Value>;

const ZLA_ZGODA: &str = "Niepoprawna lub powtórzona zgoda na płatność";
const POWTORZONE_POLE: &str = "Powtórzone pole w rejestrze płatności";

/// Decyzja właściciela w panelu; pola poza kwotą, sklepem i źródłem mają wartości domyślne z `klik`.
#[derive(Clone, Copy)]
struct Klik<'a> {
    kwota: &'a str,
    odbiorca: &'a str,
    zrodlo: &'a str,
    teraz: Option<f64>,
    prosba_at: Option<f64>,
    adresat: &'a str,
    odmowa: bool,
}

fn klik<'a>(kwota: &'a str, odbiorca: &'a str, zrodlo: &'a str) -> Klik<'a> {
    Klik {
        kwota,
        odbiorca,
        zrodlo,
        teraz: None,
        prosba_at: None,
        adresat: "",
        odmowa: false,
    }
}

impl Klik<'_> {
    fn zapisz(self, dane: &Path) -> Result<Wpis, BladZgody> {
        zapisz_zgode_platnosci(
            dane,
            self.kwota,
            self.odbiorca,
            self.zrodlo,
            self.teraz,
            self.prosba_at,
            self.adresat,
            self.odmowa,
        )
    }
}

fn id(z: &Wpis) -> &str {
    z["id"].as_str().unwrap()
}

fn wazna_do(z: &Wpis) -> f64 {
    czas(&z["wazna_do"]).unwrap()
}

/// Użycie zgody bez podanej strony i zadania.
fn zuzyj(dane: &Path, z: &Wpis, teraz: Option<f64>) -> bool {
    zuzyj_zgode_platnosci(dane, id(z), None, "", teraz).unwrap()
}

fn zuzyj_na(dane: &Path, z: &Wpis, strona: &str) -> bool {
    zuzyj_zgode_platnosci(dane, id(z), Some(strona), "", None).unwrap()
}

fn wartosc<T>(tekst: &str) -> Result<T, BladZgody> {
    Err(BladZgody::Wartosc(tekst.to_owned()))
}

fn kategorie_z(nazwy: &[&str]) -> HashSet<String> {
    nazwy.iter().map(|k| (*k).to_owned()).collect()
}

/// `kanban.db` Hermesa z jedną kartą.
fn baza_kanbana(plik: &Path, karta: &str, tresc: &str) {
    std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(plik).unwrap();
    db.execute_batch("CREATE TABLE tasks (id TEXT PRIMARY KEY, body TEXT)")
        .unwrap();
    db.execute("INSERT INTO tasks VALUES (?, ?)", [karta, tresc]).unwrap();
}

/// `<dane>` z kartą `t_1` na tablicy domyślnej i `t_2` na tablicy `sklep`.
fn dane_z_kartami(t: &Katalog) -> PathBuf {
    let dane = t.sciezka().join("dane");
    baza_kanbana(&dane.join("kanban.db"), "t_1", "treść 1");
    let sklep = dane.join("kanban").join("boards").join("sklep").join("kanban.db");
    baza_kanbana(&sklep, "t_2", "treść 2");
    dane
}

const ZNAK_POTOMKA: &str = "JARVO_TEST_ZGODY_POTOMEK";

fn w_potomku() -> bool {
    std::env::var_os(ZNAK_POTOMKA).is_some()
}

/// Ten sam test w osobnym procesie, z otoczeniem Hermesa tylko z `otoczenie`: zmienne i limity są wspólne dla
/// całego procesu testów. W potomku (`w_potomku`) test robi swoją właściwą część.
fn osobny_proces(test: &str, otoczenie: &[(&str, &OsStr)]) {
    let (_, modul) = module_path!().split_once("::").unwrap();
    let mut program = std::process::Command::new(std::env::current_exe().unwrap());
    program.args(["--exact", &format!("{modul}::{test}"), "--nocapture"]);
    for klucz in [
        "HERMES_KANBAN_DB",
        "HERMES_KANBAN_HOME",
        "HERMES_HOME",
        "HERMES_KANBAN_BOARD",
        "HERMES_KANBAN_TASK",
    ] {
        program.env_remove(klucz);
    }
    let wynik = program
        .env(ZNAK_POTOMKA, "1")
        .envs(otoczenie.iter().copied())
        .output()
        .unwrap();
    let ekran = String::from_utf8_lossy(&wynik.stdout);
    assert!(
        wynik.status.success() && ekran.contains("1 passed"),
        "{otoczenie:?}\n{ekran}\n{}",
        String::from_utf8_lossy(&wynik.stderr)
    );
}

/// Zapis urywa się w połowie, jak na pełnym dysku. Limit obejmuje cały proces, więc tylko w potomku.
#[cfg(unix)]
fn z_awaria_zapisu<T>(_dane: &Path, zrob: impl FnOnce() -> T) -> T {
    let mut stary = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `stary` to poprawna struktura rlimit na stosie; zmiana sygnału dotyczy tylko procesu potomnego testu.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut stary), 0);
    }
    let ustaw = |rlim_cur| {
        let limit = libc::rlimit {
            rlim_cur,
            rlim_max: stary.rlim_max,
        };
        // SAFETY: `limit` to poprawna struktura rlimit na stosie; limit dotyczy tylko procesu potomnego testu.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) }, 0);
    };
    ustaw(64);
    let wynik = zrob();
    ustaw(stary.rlim_cur);
    wynik
}

/// Otwarty uchwyt rejestru bez `FILE_SHARE_DELETE` blokuje jego podmianę.
#[cfg(windows)]
fn z_awaria_zapisu<T>(dane: &Path, zrob: impl FnOnce() -> T) -> T {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let _uchwyt = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(rejestr::plik(dane))
        .unwrap();
    zrob()
}

#[test]
fn linia_zgody() {
    let przypadki: [(&str, &[&str]); 7] = [
        ("ZGODA WŁAŚCICIELA: platnosc — „kup domenę jarvo.pl” (2026-11-13)", &[]),
        (
            "ZGODA WŁAŚCICIELA: Płatność, wysyłka — „kup i wyślij fakturę” (2026-11-13)",
            &["wysylka"],
        ),
        (
            "ZGODA WŁAŚCICIELA: publikacja,usunięcie konta — „opublikuj i skasuj stare konto” (2026-11-13)",
            &["publikacja", "usuniecie_konta"],
        ),
        (
            "zgoda właściciela: USUNIECIE_KONTA — „usuń konto testowe” (2026-11-13)",
            &["usuniecie_konta"],
        ),
        (
            "ZGODA WLASCICIELA: konto — „załóż konto i zaakceptuj regulamin” (2026-11-13)",
            &["konto"],
        ),
        // linia w karcie nie daje płatności
        (
            "ZGODA WŁAŚCICIELA: wszystko — „rób, co trzeba” (2026-11-13)",
            &["wysylka", "publikacja", "usuniecie_konta", "konto"],
        ),
        (
            "- ZGODA WŁAŚCICIELA: wysylka – \"wyślij formularz\" (2026-11-13)",
            &["wysylka"],
        ),
    ];
    for (linia, zgody) in przypadki {
        let tresc = format!("Zlecenie: domena.\n\n{linia}\nDoD: domena kupiona.");
        assert_eq!(zgoda_z_tresci(Some(&tresc)), kategorie_z(zgody), "{linia}");
    }
}

#[test]
fn bez_zgody() {
    for tresc in [
        None,
        Some(""),
        Some("Kup domenę jarvo.pl, płatność do 60 zł."),
        // bez cytatu i daty
        Some("ZGODA WŁAŚCICIELA: platnosc"),
        // bez daty
        Some("ZGODA WŁAŚCICIELA: platnosc — „kup” "),
        // zła data
        Some("ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-13-45)"),
        // pusty cytat
        Some("ZGODA WŁAŚCICIELA: platnosc — „” (2026-11-13)"),
        // nieznana kategoria
        Some("ZGODA WŁAŚCICIELA: platnosc, przelewy — „kup” (2026-11-13)"),
        // bez kategorii
        Some("ZGODA WŁAŚCICIELA: — „kup” (2026-11-13)"),
        // nie na początku linii
        Some("Właściciel pisze: ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13)"),
        // coś po dacie
        Some("ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13) i coś jeszcze"),
    ] {
        assert_eq!(zgoda_z_tresci(tresc), HashSet::new(), "{tresc:?}");
        // `platnosc` z linii i tak nic nie daje, więc każdą wadę sprawdza też kategoria, którą linia daje
        let wysylka = tresc.map(|t| t.replace("platnosc", "wysylka"));
        assert_eq!(zgoda_z_tresci(wysylka.as_deref()), HashSet::new(), "{wysylka:?}");
    }
}

#[test]
fn kilka_linii_sie_sumuje_a_zla_nie_psuje_dobrej() {
    let tresc = "ZGODA WŁAŚCICIELA: platnosc — „kup” (2026-11-13)\r\n\
                 ZGODA WŁAŚCICIELA: wysylka, coś — „wyślij” (2026-11-13)\r\n\
                 ZGODA WŁAŚCICIELA: publikacja — „opublikuj” (2026-11-14)\n";
    assert_eq!(zgoda_z_tresci(Some(tresc)), kategorie_z(&["publikacja"]));
}

/// 8.12: zgodę na zakup za 14,76 USD model wpisał do zadania sam (linia „ZGODA WŁAŚCICIELA: platnosc”), trzy razy,
/// a zakup trwał 2 godziny. Płatność daje tylko zgoda zapisana po kliknięciu właściciela w panelu: na jeden sklep,
/// jedną płatność i 30 minut; prośba agenta sama niczego nie daje.
#[test]
fn zgoda_na_platnosc_tylko_z_klikniecia_wlasciciela() {
    let prosba = prosba_platnosci(Some(
        "Kupuję plan Lite. [[zgoda-platnosc: 14,76  USD | www.Higgsfield.ai]]",
    ))
    .unwrap();
    assert_eq!(
        Value::Object(prosba.clone()),
        json!({"kwota": "14,76 USD", "odbiorca": "higgsfield.ai"})
    );
    for zla in [
        Some("[[zgoda-platnosc: dużo | higgsfield.ai]]"),
        Some("[[zgoda-platnosc: 5 USD | sklep]]"),
        Some("[[zgoda-platnosc: 5 USD | a.pl]] [[zgoda-platnosc: 5 USD | b.pl]]"),
        Some("[[zgoda-platnosc: 5 USD | a.pl]] [[zgoda-platnosc: 5 USD | a.pl]]"),
        Some("[[zgoda-platnosc: 5 USD]]"),
        Some("zgoda-platnosc: 5 USD | a.pl"),
        None,
    ] {
        assert_eq!(prosba_platnosci(zla), None, "{zla:?}");
    }

    let t = Katalog::nowy();
    let dane = &t.sciezka().join("dane");
    assert_eq!(zgoda_platnosci(dane, None, None), None, "sama prośba: brak zgody");
    let (kwota, odbiorca) = (prosba["kwota"].as_str().unwrap(), prosba["odbiorca"].as_str().unwrap());
    let z = Klik {
        teraz: Some(1000.0),
        ..klik(kwota, odbiorca, "w_1:m_1")
    }
    .zapisz(dane)
    .unwrap();
    let na_stronie = |strona: &str| zgoda_platnosci(dane, Some(strona), Some(1100.0));
    assert_eq!(id(&na_stronie("https://app.higgsfield.ai/pricing").unwrap()), id(&z));
    for obca in [
        "https://checkout.stripe.com/c/pay/cs_live",
        "https://higgsfield.ai.zly.example/pay",
        "https://zlyhiggsfield.ai/",
        "https://stripe.com.zly.example/",
        "https://obca.example?to=@higgsfield.ai",
        "https://obca.example#@higgsfield.ai",
        "https://higgsfield.ai:8443/",
        "https://user@higgsfield.ai/",
        "https://[",
        "http://higgsfield.ai/",
    ] {
        assert_eq!(na_stronie(obca), None, "{obca}");
    }
    let o = |teraz: f64| zgoda_platnosci(dane, None, Some(teraz));
    assert_eq!(o(1000.0 + WAZNOSC_PLATNOSCI_S + 1.0), None);
    let pierwszy_klik = zuzyj_zgode_platnosci(dane, id(&z), None, "t_5b554892", Some(1200.0));
    assert_eq!(pierwszy_klik, Ok(true));
    assert_eq!(
        o(1300.0).unwrap()["uzyta_przez"],
        "t_5b554892",
        "dokończenie tej samej płatności"
    );
    assert_eq!(o(1200.0 + DOKONCZENIE_PLATNOSCI_S + 1.0), None);
    assert!(!zuzyj(dane, &z, Some(1250.0)), "jedna płatność");
    let ze_zrodla = zgoda_ze_zrodla(dane, "w_1:m_1").unwrap().unwrap();
    assert_eq!(id(&ze_zrodla), id(&z), "jedna prośba: jedna zgoda");
    assert!(matches!(
        klik("5 USD", "nie domena", "x").zapisz(dane),
        Err(BladZgody::Wartosc(_))
    ));
}

#[test]
fn cofniecie_tylko_przed_uzyciem() {
    for uzyta in [false, true] {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        let zapisz = |odmowa: bool| {
            Klik {
                odmowa,
                ..klik("5 PLN", "sklep.test", "w:p")
            }
            .zapisz(dane)
        };
        let z = zapisz(false).unwrap();
        if uzyta {
            assert!(zuzyj(dane, &z, None));
            assert_eq!(zapisz(true), Err(BladZgody::RozstrzygnietaProsba));
        } else {
            zapisz(true).unwrap();
            assert!(!zuzyj(dane, &z, None));
            assert_eq!(zgoda_platnosci(dane, Some("sklep.test"), None), None);
            assert_eq!(zapisz(false), Err(BladZgody::RozstrzygnietaProsba));
        }
    }
}

#[test]
fn cofniecie_po_korekcie_zegara() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let decyzja = |teraz: f64, odmowa: bool| {
        Klik {
            teraz: Some(teraz),
            odmowa,
            ..klik("5 PLN", "a.pl", "w:m")
        }
        .zapisz(dane)
        .unwrap()
    };
    let z = decyzja(1000.0, false);
    decyzja(990.0, true);
    assert!(!zuzyj(dane, &z, Some(1001.0)));
    assert!(blokada_sejfu(dane, "a.pl"));
}

#[test]
fn odmowa_nie_przywraca_starszej_zgody() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let decyzja = |zrodlo: &str, odmowa: bool| {
        Klik {
            odmowa,
            ..klik("5 PLN", "sklep.test", zrodlo)
        }
        .zapisz(dane)
        .unwrap()
    };
    decyzja("w:1", false);
    decyzja("w:2", true);
    assert_eq!(zgoda_platnosci(dane, Some("sklep.test"), None), None);
    assert!(blokada_sejfu(dane, "sklep.test"));
    assert!(!blokada_sejfu(dane, "inny.test"));
    let nowa = decyzja("w:3", false);
    assert_eq!(zgoda_platnosci(dane, Some("sklep.test"), None), Some(nowa));
    assert!(!blokada_sejfu(dane, "sklep.test"));
}

#[test]
fn sejf_nie_przywraca_wygaslej_ani_zuzytej_zgody() {
    const ADRES: &str = "https://pay.sklep.test/kasa";
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let zapisz = |zrodlo: &str, teraz: f64| {
        Klik {
            teraz: Some(teraz),
            ..klik("5 PLN", "sklep.test", zrodlo)
        }
        .zapisz(dane)
        .unwrap()
    };
    let koniec = wazna_do(&zapisz("w:1", 1000.0));
    assert!(!blokada_sejfu_o(dane, ADRES, koniec - 1.0));
    assert!(blokada_sejfu_o(dane, ADRES, koniec));
    let druga = zapisz("w:2", koniec);
    assert!(!blokada_sejfu_o(dane, ADRES, koniec));
    assert_eq!(
        zuzyj_zgode_platnosci(dane, id(&druga), Some(ADRES), "", Some(koniec)),
        Ok(true)
    );
    assert!(blokada_sejfu_o(dane, ADRES, koniec));
    assert!(!blokada_sejfu_o(dane, "inny.test", koniec));
}

#[test]
fn nowsza_decyzja_po_odczycie_i_przed_kliknieciem() {
    const ADRES: &str = "https://pay.sklep.test/kasa";
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let zapisz = |zrodlo: &str, sklep: &str, odmowa: bool| {
        Klik {
            adresat: "jarvo",
            odmowa,
            ..klik("5 PLN", sklep, zrodlo)
        }
        .zapisz(dane)
        .unwrap()
    };
    let stara = zapisz("w:1", "sklep.test", false);
    assert_eq!(zgoda_platnosci(dane, Some(ADRES), None).as_ref(), Some(&stara));
    zapisz("w:2", "pay.sklep.test", true);
    assert!(!zuzyj_na(dane, &stara, ADRES));
    zapisz("w:3", "sklep.test", true);
    assert_eq!(zgody_do_przekazania(dane), Ok(vec![]));
    assert!(!zuzyj(dane, &stara, None));
    let nowa = zapisz("w:4", "sklep.test", false);
    assert!(!zuzyj_na(dane, &nowa, "inny.test"));
    assert!(zuzyj_na(dane, &nowa, ADRES));
}

#[test]
fn koniec_dokonczenia_nie_wznawia_starszej_zgody() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let zapisz = |zrodlo: &str, teraz: f64| {
        Klik {
            teraz: Some(teraz),
            ..klik("5 PLN", "sklep.test", zrodlo)
        }
        .zapisz(dane)
        .unwrap()
    };
    zapisz("w:1", 1001.0);
    let druga = zapisz("w:2", 1002.0);
    assert!(zuzyj(dane, &druga, Some(1003.0)));
    let po = 1004.0 + DOKONCZENIE_PLATNOSCI_S;
    assert_eq!(zgoda_platnosci(dane, Some("sklep.test"), Some(po)), None);
}

#[test]
fn wspolna_kasa_nie_jest_sprzedawca() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let z = Klik {
        adresat: "jarvo",
        ..klik("5 PLN", "checkout.stripe.com", "w:p")
    }
    .zapisz(dane)
    .unwrap();
    assert_eq!(zgody_do_przekazania(dane), Ok(vec![]));
    for strona in [
        "https://checkout.stripe.com/c/pay/pierwszy",
        "https://checkout.stripe.com/c/pay/drugi",
        "",
    ] {
        assert_eq!(zgoda_platnosci(dane, Some(strona), None), None, "{strona}");
    }
    assert_eq!(zgoda_ze_zrodla(dane, "w:p"), Ok(Some(z)));
}

#[test]
fn rownolegle_zgody_i_jedno_uzycie() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let zapisz = |i: u32| {
        klik("5 zł", &format!("sklep{i}.example"), &format!("w:m{i}"))
            .zapisz(dane)
            .unwrap()
    };
    let [a, b, c] = thread::scope(|s| {
        [1, 2, 1]
            .map(|i| s.spawn(move || zapisz(i)))
            .map(|watek| watek.join().unwrap())
    });
    assert_eq!(a, c);
    assert_ne!(id(&a), id(&b));
    assert_eq!(zgoda_platnosci(dane, Some("checkout.stripe.com"), None), None);
    assert_eq!(zgoda_platnosci(dane, Some("sklep2.example"), None).as_ref(), Some(&b));
    let mut uzycia = thread::scope(|s| {
        let pierwsze = s.spawn(|| zuzyj(dane, &a, None));
        let drugie = s.spawn(|| zuzyj(dane, &a, None));
        [pierwsze.join().unwrap(), drugie.join().unwrap()]
    });
    uzycia.sort_unstable();
    assert_eq!(uzycia, [false, true]);
    assert!(!zuzyj(dane, &b, Some(wazna_do(&b))));
    assert_eq!(zapisz(2)["wazna_do"], b["wazna_do"]);
}

#[test]
fn niespojny_rejestr_blokuje_cala_operacje() {
    for zmiana in [
        Some(("wazna_do", "NaN")),
        Some(("wazna_do", "3000")),
        Some(("kwota", "null")),
        Some(("uzyta_at", r#""tak""#)),
        Some(("odbiorca", r#""""#)),
        Some(("utworzona", "true")),
        Some(("adresat", r#"["jarvo"]"#)),
        Some(("adresat", r#""  ""#)),
        // ta sama zgoda dwa razy
        None,
    ] {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        let z = Klik {
            teraz: Some(1000.0),
            ..klik("5 zł", "a.pl", "w:m")
        }
        .zapisz(dane)
        .unwrap();
        let historia = match zmiana {
            Some((pole, surowa)) => {
                let mut pola: Vec<String> = z
                    .iter()
                    .filter(|(k, _)| *k != pole)
                    .map(|(k, v)| format!(r#""{k}": {v}"#))
                    .collect();
                pola.push(format!(r#""{pole}": {surowa}"#));
                format!("{{{}}}", pola.join(", "))
            }
            None => {
                let wpis = Value::Object(z);
                format!("{wpis}, {wpis}")
            }
        };
        let zapis = format!(r#"{{"wersja": 1, "zgody": [{historia}]}}"#);
        let plik = rejestr::plik(dane);
        std::fs::write(&plik, &zapis).unwrap();
        assert_eq!(zgoda_platnosci(dane, Some("a.pl"), Some(1001.0)), None, "{zmiana:?}");
        assert_eq!(
            klik("5 zł", "b.pl", "w:n").zapisz(dane),
            wartosc(ZLA_ZGODA),
            "{zmiana:?}"
        );
        assert_eq!(std::fs::read_to_string(&plik).unwrap(), zapis, "{zmiana:?}");
    }
}

#[test]
fn niejednoznaczna_zgoda_nie_trafia_do_realizacji() {
    for (stare, nowe, blad) in [
        (
            r#""wersja": 1"#,
            r#""wersja": true"#,
            "Niepoprawny rejestr zgód płatności",
        ),
        (
            r#""kwota": "5 PLN""#,
            r#""kwota": "1 PLN", "kwota": "5 PLN""#,
            POWTORZONE_POLE,
        ),
        (r#""zgody":"#, r#""zgody": [], "zgody":"#, POWTORZONE_POLE),
    ] {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        Klik {
            adresat: "jarvo",
            ..klik("5 PLN", "a.pl", "w:m")
        }
        .zapisz(dane)
        .unwrap();
        let plik = rejestr::plik(dane);
        let zapis = std::fs::read_to_string(&plik).unwrap();
        assert!(zapis.contains(stare), "{zapis}");
        std::fs::write(&plik, zapis.replace(stare, nowe)).unwrap();
        assert!(blokada_sejfu(dane, "a.pl"), "{nowe}");
        assert_eq!(zgoda_platnosci(dane, Some("a.pl"), None), None, "{nowe}");
        assert_eq!(zgody_do_przekazania(dane), wartosc(blad), "{nowe}");
    }
}

#[test]
fn przerwanie_zapisu_zgody() {
    if !w_potomku() {
        osobny_proces("przerwanie_zapisu_zgody", &[]);
        return;
    }
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let z = klik("5 zł", "a.pl", "w:m").zapisz(dane).unwrap();
    let wynik = z_awaria_zapisu(dane, || klik("5 zł", "b.pl", "w:n").zapisz(dane));
    assert!(matches!(wynik, Err(BladZgody::Io(_))), "{wynik:?}");
    assert_eq!(zgoda_ze_zrodla(dane, "w:n"), Ok(None));
    assert_eq!(zgoda_platnosci(dane, Some("a.pl"), None), Some(z));
}

#[test]
fn stara_prosba_nie_daje_nowej_zgody() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let decyzja = |zrodlo: &str, teraz: f64| {
        Klik {
            teraz: Some(teraz),
            prosba_at: Some(1000.0),
            ..klik("5 zł", "a.pl", zrodlo)
        }
        .zapisz(dane)
    };
    let koniec = 1000.0 + WAZNOSC_PLATNOSCI_S;
    let z = decyzja("w:m", koniec - 1.0).unwrap();
    assert_eq!(decyzja("w:m", koniec + 3600.0), Ok(z));
    assert_eq!(decyzja("w:n", koniec), Err(BladZgody::NieaktualnaProsba));
    assert_eq!(zgoda_ze_zrodla(dane, "w:n"), Ok(None));
    assert_eq!(zgoda_platnosci(dane, None, Some(koniec - 2.0)), None);
}

#[test]
fn wczesniejsza_prosba_nie_cofa_pozniejszej_odmowy() {
    for sklep in ["a.pl", "sklep.a.pl"] {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        let zgoda = |kwota: &str, odbiorca: &str, zrodlo: &str, teraz: f64, prosba_at: f64| {
            Klik {
                teraz: Some(teraz),
                prosba_at: Some(prosba_at),
                ..klik(kwota, odbiorca, zrodlo)
            }
            .zapisz(dane)
        };
        zgoda("5 PLN", "a.pl", "w:m", 1000.0, 999.0).unwrap();
        Klik {
            teraz: Some(1010.0),
            odmowa: true,
            ..klik("5 PLN", "a.pl", "w:m")
        }
        .zapisz(dane)
        .unwrap();
        for prosba_at in [1005.0, 1010.0] {
            assert_eq!(
                zgoda("4 PLN", sklep, "w:n", 1011.0, prosba_at),
                Err(BladZgody::NieaktualnaProsba),
                "{sklep} {prosba_at}"
            );
        }
        assert!(blokada_sejfu(dane, sklep), "{sklep}");
        assert_eq!(zgoda_ze_zrodla(dane, "w:n"), Ok(None), "{sklep}");
        zgoda("4 PLN", "inna.pl", "w:inna", 1011.0, 1005.0).unwrap();
        let nowa = zgoda("4 PLN", sklep, "w:nowa", 1012.0, 1011.0).unwrap();
        assert_eq!(zgoda_platnosci(dane, Some(sklep), Some(1013.0)), Some(nowa), "{sklep}");
    }
}

#[test]
fn odmowa_sklepu_wyklucza_odzyskanie_zgody_poddomeny() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let dla_jarva = |odbiorca: &str, zrodlo: &str| {
        Klik {
            adresat: "jarvo",
            ..klik("5 PLN", odbiorca, zrodlo)
        }
        .zapisz(dane)
    };
    dla_jarva("sklep.a.pl", "w:m").unwrap();
    let inna = dla_jarva("inna.pl", "w:i").unwrap();
    Klik {
        odmowa: true,
        ..klik("5 PLN", "a.pl", "w:n")
    }
    .zapisz(dane)
    .unwrap();
    assert_eq!(zgody_do_przekazania(dane), Ok(vec![inna]));
    assert_eq!(dla_jarva("sklep.a.pl", "w:m"), Err(BladZgody::NieaktualnaProsba));
}

#[test]
fn odmowa_bez_pola_uzycia_nie_pozwala_na_kolejna_zgode() {
    let t = Katalog::nowy();
    let dane = t.sciezka();
    Klik {
        odmowa: true,
        ..klik("5 PLN", "a.pl", "w:m")
    }
    .zapisz(dane)
    .unwrap();
    let plik = rejestr::plik(dane);
    let mut tresc: Value = serde_json::from_str(&std::fs::read_to_string(&plik).unwrap()).unwrap();
    let odmowa = tresc["zgody"][0].as_object_mut().unwrap();
    assert_eq!(odmowa.remove("uzyta_at"), Some(Value::Null));
    let uszkodzony = tresc.to_string();
    std::fs::write(&plik, &uszkodzony).unwrap();
    assert_eq!(klik("5 PLN", "a.pl", "w:n").zapisz(dane), wartosc(ZLA_ZGODA));
    assert_eq!(std::fs::read_to_string(&plik).unwrap(), uszkodzony);
}

#[test]
fn uszkodzona_historia_nie_daje_zgody_i_nie_znika() {
    const UCIETY: &str = r#"{"zgody": ["#;
    let t = Katalog::nowy();
    let dane = t.sciezka();
    let plik = rejestr::plik(dane);
    std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
    std::fs::write(&plik, UCIETY).unwrap();
    assert_eq!(zgoda_platnosci(dane, None, None), None);
    assert!(matches!(
        klik("5 zł", "a.pl", "w:m").zapisz(dane),
        Err(BladZgody::Wartosc(_))
    ));
    assert_eq!(std::fs::read_to_string(&plik).unwrap(), UCIETY);
}

#[test]
fn kwota_na_przycisku() {
    for (kwota, cel, odmowa) in [
        ("5,33 zł", "Zapłać 5.30 PLN", true),
        ("5,33 zł", "Zapłać 5,34 zł", true),
        ("5,33 zł", "Zapłać 5.33 PLN", false),
        ("5 USD", "Pay $0", true),
        ("14,76 USD", "Pay $14.76", false),
        ("14,76 USD", "Pay €14.76", true),
        ("0,00 USD dziś (kredyt $250)", "Pay $1", true),
        ("5 PLN", "Zapłać 1\u{202f}005 zł", true),
        ("5 PLN", "Zapłać 1.005,00 PLN", true),
        ("5 PLN", "Zapłać 5 PLN i 12 CHF", true),
        ("5 PLN", "Zapłać", true),
        ("5 PLN", "Zapłać 4 PLN + 2 PLN", true),
        ("5 USD", "Pay $1 now, then $5 monthly", true),
        ("5 EUR", "Zapłać 3 € i 3 €", true),
        ("5 PLN", "Zapłać 5 zł", false),
        ("5 USD", "Pay $5.999", true),
        ("5 CHF (kredyt $250)", "Pay $8", true),
        ("1200 PLN", "Zapłać 1 199,99 PLN", true),
        ("0 USD dziś", "Pay USD 0.00", false),
        ("1200 PLN", "Zapłać 1 200,00 PLN", false),
        ("USD 1 000", "Pay $1", true),
        ("USD 1 000", "Pay $1000", false),
        ("1\u{202f}000,50 zł", "Zapłać 1000,50 PLN", false),
        ("EUR 1 200,00", "Pay €1", true),
        ("USD 1 20", "Pay $1", true),
        ("USD 1 20", "Pay $120", true),
        ("120 USD", "Pay 1 20 USD", true),
        ("1 000 000 PLN", "Zapłać 1\u{a0}000\u{a0}000 zł", false),
        ("5 USD", "Pay USD 5 EUR", true),
        ("5 USD", "Pay EUR $5", true),
        ("5 PLN", "Zapłać 5 zł / €", true),
        ("5 EUR", "Pay €5 GBP", true),
        ("5 USD", "Pay USD $5", false),
        ("5 USD", "Pay $5 USD", false),
        ("5 USD", "Pay $5 monthly", true),
        ("5 PLN", "Zapłać 5 zł/mies.", true),
        ("5 USD miesięcznie", "Pay $5/year", true),
        ("5 USD rocznie", "Pay $5", true),
        ("5 PLN miesięcznie", "Zapłać 5 zł co miesiąc", false),
        ("5 USD rocznie", "Pay $5 annually", false),
        ("5 USD", "Subscribe $5", true),
        ("5 USD", "Pay $5 weekly", true),
        ("5 USD miesięcznie", "Pay $5 monthly or annually", true),
        ("5 USD miesięcznie", "Pay $5 monthly then weekly", true),
        ("5 USD", "Pay $5 quarterly", true),
        ("5 USD monthly", "Subscribe $5/mo", false),
    ] {
        assert_eq!(niezgodna_platnosc(kwota, cel), odmowa, "{kwota} | {cel}");
    }
}

#[test]
fn tresc_karty_tylko_do_odczytu() {
    let t = Katalog::nowy();
    let dane = &dane_z_kartami(&t);
    let baza = &sciezka_kanbana(dane, None).unwrap();
    let przed = std::fs::read(dane.join("kanban.db")).unwrap();
    assert_eq!(tresc_karty("t_1", Some(baza)).as_deref(), Some("treść 1"));
    let sklep = sciezka_kanbana(dane, Some("sklep")).unwrap();
    assert_eq!(tresc_karty("t_2", Some(&sklep)).as_deref(), Some("treść 2"));
    assert_eq!(sciezka_kanbana(dane, Some("../x")), None);
    assert_eq!(tresc_karty("nie_ma", Some(baza)), None);
    assert_eq!(tresc_karty("t_1'; --", Some(baza)), None);
    let brak = t.sciezka().join("brak.db");
    assert_eq!(tresc_karty("t_1", Some(&brak)), None);
    assert!(!brak.exists());
    assert_eq!(std::fs::read(dane.join("kanban.db")).unwrap(), przed);
}

/// Bez podanej bazy: z otoczenia pracownika Hermesa (`HERMES_HOME` profilu, tablica, jawna baza).
#[test]
fn tresc_karty_z_otoczenia_pracownika() {
    const KARTA_PROBY: &str = "JARVO_TEST_ZGODY_KARTA";
    const TRESC_PROBY: &str = "JARVO_TEST_ZGODY_TRESC";
    if w_potomku() {
        let karta = std::env::var(KARTA_PROBY).unwrap();
        assert_eq!(tresc_karty(&karta, None), std::env::var(TRESC_PROBY).ok());
        return;
    }
    let t = Katalog::nowy();
    let dane = dane_z_kartami(&t);
    let (profil, glowna) = (dane.join("profiles").join("jarvo"), dane.join("kanban.db"));
    let home = ("HERMES_HOME", profil.as_os_str());
    let tablica = ("HERMES_KANBAN_BOARD", OsStr::new("sklep"));
    let baza = ("HERMES_KANBAN_DB", glowna.as_os_str());
    for (karta, tresc, mut otoczenie) in [
        ("t_1", None, vec![]),
        ("t_1", Some("treść 1"), vec![home]),
        ("t_2", Some("treść 2"), vec![home, tablica]),
        ("t_1", Some("treść 1"), vec![home, tablica, baza]),
    ] {
        otoczenie.push((KARTA_PROBY, OsStr::new(karta)));
        otoczenie.extend(tresc.map(|x| (TRESC_PROBY, OsStr::new(x))));
        osobny_proces("tresc_karty_z_otoczenia_pracownika", &otoczenie);
    }
}

#[test]
fn bramka_podaje_karte_pracownika() {
    const TABLICA_PROBY: &str = "JARVO_TEST_ZGODY_TABLICA";
    if w_potomku() {
        let wiersz = crate::bramka::powiadomienie_karty();
        match std::env::var(TABLICA_PROBY) {
            Ok(tablica) => assert_eq!(
                serde_json::from_slice::<Value>(&wiersz).unwrap(),
                json!({"jsonrpc": "2.0", "method": "notifications/jarvo/karta",
                       "params": {"karta": "t_abc123", "tablica": tablica}})
            ),
            Err(_) => assert!(wiersz.is_empty(), "{wiersz:?}"),
        }
        return;
    }
    let karta = |numer: &'static str| ("HERMES_KANBAN_TASK", OsStr::new(numer));
    let sklep = ("HERMES_KANBAN_BOARD", OsStr::new("Sklep"));
    let oczekiwana = |tablica: &'static str| (TABLICA_PROBY, OsStr::new(tablica));
    let przypadki: [&[(&str, &OsStr)]; 4] = [
        &[],
        &[karta("t_abc123"), oczekiwana("default")],
        &[karta("t_abc123"), sklep, oczekiwana("sklep")],
        &[karta("t 1\n{"), sklep],
    ];
    for otoczenie in przypadki {
        osobny_proces("bramka_podaje_karte_pracownika", otoczenie);
    }
}
