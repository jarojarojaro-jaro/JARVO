//! Testy wnętrza strażnika kluczy `jarvo-zgody` (`klucze.rs`): miejsca poufne, wzorce sekretów, wartości z plików,
//! błąd sejfu i czas maskowania. Zachowują przypadki z `tests/test_zgody_klucze.py` (wyrocznia c69cbc2b), które w
//! cienkiej wtyczce nie mają już pythonowego wejścia (`Miejsca`, `Sejf`, `wartosci_z_tekstu`, `WZORY_SEKRETOW`).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::klucze::testy::WSPOLNY_SEJF;
use crate::klucze::{Miejsca, Sejf, WZORY_SEKRETOW, maskuj_tekst, maskuj_wynik, wartosci_z_tekstu};
use crate::ustaw_zwrotny;

const PRZYKLADY_POUFNE: &[&str] = &[
    "/home/x/.ssh/id_ed25519",
    "/home/x/.ssh/klucz-serwera",
    "/home/x/.config/gh/hosts.yml",
    "/home/x/.secrets/x",
    "/home/x/deploy3/a.txt",
    "/home/x/.phoneuse/body_token",
    "/home/x/.phoneuse/cialo.env",
    "/home/x/.android/adbkey",
    "/home/x/.vnc/passwd",
    "/home/x/.agy-konta/konto.json",
    "/home/x/.local/share/keyrings/login.keyring",
    "/home/x/.grok/auth.json",
    "/home/x/.gnupg/private-keys-v1.d/a.key",
    "/p/.env",
    "/p/.env.local",
    "/p/prod.env",
    "/p/auth.json",
    "/p/x.token",
    "/p/cert.pem",
    "/p/server.key",
    "/p/app.jks",
    "/p/release.keystore",
    "/p/c.p12",
    "/p/.netrc",
    "/p/.git-credentials",
    "/p/credentials.json",
    "/p/.aws/credentials",
    "/d/jarvo/konfig/github-token",
    "/d/jarvo/konfig/jarvo.env",
    "/d/jarvo/konfig/numes-konta/third.env",
    "/d/jarvo/konfig/panel-siec.sekret",
    "/d/profiles/jarvo/.env",
    "/d/profiles/jarvo/auth.json",
    "/d/profiles/jarvo/state.db",
    "/d/jarvo/komputer/profil/Default/Cookies",
    "/d/jarvo/komputer/profil/Default/Login Data",
    "/proc/123/environ",
];

const PRZYKLADY_JAWNE: &[&str] = &[
    "/home/x/.ssh/config",
    "/home/x/.ssh/id_ed25519.pub",
    "/home/x/.ssh/known_hosts",
    "/home/x/.phoneuse/README.md",
    "/p/.env.example",
    "/p/docs/environment.md",
    "/p/README.md",
    "/p/.venv/bin/python",
    "/d/jarvo/konfig/sesje.json",
    "/d/jarvo/konfig/mozg.json",
    "/p/src/token.py",
    "/p/klucze.md",
];

fn katalog_tmp(nazwa: &str) -> PathBuf {
    let unikalny = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut p = std::env::temp_dir();
    p.push(format!("jarvo-zgody-k-{}-{}-{}", std::process::id(), nazwa, unikalny));
    std::fs::create_dir_all(&p).expect("katalog tymczasowy");
    p
}

fn base64_koduj(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for porcja in dane.chunks(3) {
        let b0 = porcja[0];
        let b1 = porcja.get(1).copied();
        let b2 = porcja.get(2).copied();
        wynik.push(ALFABET[(b0 >> 2) as usize] as char);
        wynik.push(ALFABET[(((b0 & 0x03) << 4) | (b1.unwrap_or(0) >> 4)) as usize] as char);
        if let Some(b1) = b1 {
            wynik.push(ALFABET[(((b1 & 0x0f) << 2) | (b2.unwrap_or(0) >> 6)) as usize] as char);
            if let Some(b2) = b2 {
                wynik.push(ALFABET[(b2 & 0x3f) as usize] as char);
            } else {
                wynik.push('=');
            }
        } else {
            wynik.push('=');
            wynik.push('=');
        }
    }
    wynik
}

#[test]
fn lista_miejsc_poufnych_zgodna_z_panelem() {
    let m = Miejsca::new(vec!["/home/x".to_owned()], vec!["/d/jarvo/konfig".to_owned()]);
    for p in PRZYKLADY_POUFNE {
        if cfg!(windows) && p.starts_with("/proc/") {
            // os.path.normcase zamienia /proc/… na \proc\…, więc wyrocznia też tego nie rozpoznaje na Windows.
            assert!(m.poufna(p).is_none(), "{p}");
            continue;
        }
        assert!(m.poufna(p).is_some(), "{p}");
    }
    for p in PRZYKLADY_JAWNE {
        assert!(m.poufna(p).is_none(), "{p}");
    }
}

#[test]
fn sekrety_to_kopia_wzorcow_komputera() {
    assert_eq!(
        WZORY_SEKRETOW.join("|"),
        jarvo_logika_komputera::infra_zasady::wzor_sekretow()
    );
}

#[test]
fn wartosci_z_tekstu_jawne_dane_konta_zostaja_widoczne() {
    let klucz = format!("nm-{}", "q7".repeat(14));
    let losowy = format!("Zx9{}", "kLm2".repeat(6));
    let fraza = ["lampa", "rzeka", "okno", "zegar"].repeat(3).join(" ");
    let env = [
        "GOOGLE_EMAIL=flota.trzecia@example.com".to_owned(),
        "ADB=100.64.10.20:5555".to_owned(),
        "PANEL=panel.example.com:8443".to_owned(),
        "ZALOZONE=2026-11-23T10:15:00".to_owned(),
        "OPIS=konto floty na trzecim telefonie".to_owned(),
        format!("NUMES_API_KEY={klucz}"),
        format!("IDENTYFIKATOR={losowy}"),
        format!("SEED_PHRASE=\"{fraza}\""),
        "kodZapasowy=4821-9930-1177".to_owned(),
    ]
    .join("\n");
    let pary: HashMap<String, String> = wartosci_z_tekstu("third.env", &env).into_iter().collect();
    let oczekiwane: HashMap<String, String> = [
        ("NUMES_API_KEY".to_owned(), klucz.clone()),
        ("IDENTYFIKATOR".to_owned(), losowy.clone()),
        ("SEED_PHRASE".to_owned(), fraza),
        ("kodZapasowy".to_owned(), "4821-9930-1177".to_owned()),
    ]
    .into_iter()
    .collect();
    assert_eq!(pary, oczekiwane);

    let dane = json!({
        "email": "flota.trzecia@example.com",
        "host": "100.64.10.20:5555",
        "refreshToken": klucz,
        "konto": {"nazwa": "trzecie konto floty", "id": losowy},
    })
    .to_string();
    let mut wartosci: Vec<String> = wartosci_z_tekstu("auth.json", &dane)
        .into_iter()
        .map(|(_, v)| v)
        .collect();
    wartosci.sort();
    let mut oczekiwane_wartosci = vec![klucz, losowy];
    oczekiwane_wartosci.sort();
    assert_eq!(wartosci, oczekiwane_wartosci);
}

#[test]
fn wzorce_bez_sejfu() {
    let _zwrotny = ustaw_zwrotny(Box::new(|nazwa, argumenty| match nazwa {
        "redaguj" => Ok(argumenty.get(0).cloned().unwrap_or(Value::Null)),
        _ => Ok(Value::Null),
    }));
    let sejf = Sejf::z_zrodlami(|| (Vec::new(), Vec::new()));
    let klucz = format!("sk-ant-{}", "Q".repeat(30));
    let pem = format!(
        "-----BEGIN {} PRIVATE KEY-----\nabc\n-----END {} PRIVATE KEY-----",
        "OPENSSH", "OPENSSH"
    );
    let nowy = maskuj_tekst(
        &format!("{klucz}\n{pem}\nAuthorization: Bearer abc123def456\n"),
        Some(&sejf),
    );
    assert!(!nowy.contains(&klucz) && !nowy.contains("abc\n") && !nowy.contains("abc123def456"));
    let krotki: String = pem.chars().take(60).collect();
    let wejscie = json!({"t": format!("{krotki}\n")}).to_string();
    let nowy_json = maskuj_tekst(&wejscie, Some(&sejf));
    let _: Value = serde_json::from_str(&nowy_json).expect("JSON po maskowaniu");
}

/// Klucz schowany głęboko w wyniku jest tak samo ukryty jak na wierzchu, a zwykła treść obok zostaje.
#[test]
fn klucz_w_glebokim_zagniezdzeniu_jest_ukryty() {
    let _sejf = WSPOLNY_SEJF.lock().unwrap_or_else(|e| e.into_inner());
    let klucz = format!("sk-ant-{}", "G".repeat(30));
    for poziomy in [10, 65, 100] {
        let mut wynik = json!({"tresc": format!("adres kowalska {klucz}"), "n": 7});
        for i in 0..poziomy {
            wynik = if i % 2 == 0 {
                json!([wynik])
            } else {
                json!({"dalej": wynik})
            };
        }
        let po = maskuj_wynik(&wynik).to_string();
        assert!(!po.contains(&klucz), "{poziomy} poziomów: {po}");
        assert!(po.contains("adres kowalska") && po.contains("\"n\":7"), "{po}");
    }
    // tekst JSON z obrazem idzie po strukturze, a parser przyjmuje do 1000 poziomów
    let sejf = Sejf::z_zrodlami(|| (Vec::new(), Vec::new()));
    let tekst = format!(
        r#"{{"o":"data:image/png;base64,AAAA","g":{}"adres kowalska {klucz}"{}}}"#,
        "[".repeat(990),
        "]".repeat(990)
    );
    let po = maskuj_tekst(&tekst, Some(&sejf));
    assert!(!po.contains(&klucz) && po.contains("adres kowalska") && po.contains("base64,AAAA"));
}

#[test]
fn blad_maskowania_nie_wywraca_narzedzia() {
    let ostrzezenia: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let zebrane = Arc::clone(&ostrzezenia);
    let _zwrotny = ustaw_zwrotny(Box::new(move |nazwa, argumenty| match nazwa {
        "redaguj" => Ok(argumenty.get(0).cloned().unwrap_or(Value::Null)),
        "warning" => {
            if let Some(tekst) = argumenty.get(0).and_then(Value::as_str) {
                zebrane.lock().unwrap().push(tekst.to_owned());
            }
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }));
    let sejf = Sejf::z_zrodlami(|| -> (Vec<String>, Vec<String>) { panic!("awaria") });
    let klucz = format!("sk-ant-{}", "W".repeat(30));
    let wynik = catch_unwind(AssertUnwindSafe(|| maskuj_tekst(&format!("a {klucz} b"), Some(&sejf))));
    let nowy = match wynik {
        Ok(wynik) => wynik,
        Err(_) => panic!("maskowanie nie może panikować przy błędzie sejfu"),
    };
    assert!(!nowy.contains(&klucz), "zostały wzorce: {nowy}");
    let zebrane = ostrzezenia.lock().unwrap();
    assert!(
        zebrane.iter().any(|w| w.contains("maskowanie") || w.contains("sejf")),
        "{zebrane:?}"
    );
}

#[test]
fn czas_maskowania_200_kb_150_wartosci() {
    let _zwrotny = ustaw_zwrotny(Box::new(|nazwa, argumenty| match nazwa {
        "redaguj" => Ok(argumenty.get(0).cloned().unwrap_or(Value::Null)),
        _ => Ok(Value::Null),
    }));
    let katalog = katalog_tmp("czas");
    let znaki: Vec<char> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
        .chars()
        .collect();
    let mut stan: u64 = 7;
    let mut los = |granica: usize| -> usize {
        stan = stan.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((stan >> 33) as usize) % granica
    };
    let mut wartosci: Vec<(String, String)> = Vec::new();
    for i in 0..150 {
        let dlugosc = 20 + los(41);
        let mut v = String::with_capacity(dlugosc);
        for _ in 0..dlugosc {
            v.push(znaki[los(znaki.len())]);
        }
        wartosci.push((format!("KLUCZ_{i}"), v));
    }
    let plik = katalog.join("sejf.env");
    let tresc_pliku = wartosci
        .iter()
        .map(|(n, v)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&plik, tresc_pliku).expect("zapis sejfu");
    let plik_s = plik.to_string_lossy().into_owned();
    let sejf = Sejf::z_zrodlami(move || (Vec::new(), vec![plik_s.clone()]));
    let slowa = [
        "def",
        "return",
        "self.value",
        "/home/x/dev/plik.py",
        "INFO",
        "2026-12-04",
        "error:",
        "ok",
        "{",
        "}",
    ];
    let mut tekst = String::new();
    for _ in 0..4000 {
        for j in 0..12 {
            if j > 0 {
                tekst.push(' ');
            }
            tekst.push_str(slowa[los(slowa.len())]);
        }
        tekst.push('\n');
    }
    if tekst.len() > 199_000 {
        tekst.truncate(199_000);
    }
    tekst.push(' ');
    tekst.push_str(&wartosci[7].1);
    tekst.push(' ');
    tekst.push_str(&base64_koduj(format!("KLUCZ_9={}", wartosci[9].1).as_bytes()));
    let json_tekst = json!({"output": tekst.clone(), "exit_code": 0}).to_string();
    for t in [tekst, json_tekst] {
        let _ = maskuj_tekst(&t, Some(&sejf)); // rozgrzanie: pierwsze wczytanie sejfu
        let mut czasy: Vec<Duration> = Vec::new();
        let mut wynik = String::new();
        for _ in 0..9 {
            let start = Instant::now();
            wynik = maskuj_tekst(&t, Some(&sejf));
            czasy.push(start.elapsed());
        }
        assert!(!wynik.contains(&wartosci[7].1) && !wynik.contains(&wartosci[9].1));
        // najlepszy z przebiegów: koszt samego algorytmu; mediana łapała obciążenie maszyny (21.12: 82 ms na InstaBoxie
        // z kilkunastoma biegami naraz), a regresja algorytmu podnosi każdy przebieg; budowa bez optymalizacji na
        // wolnym runnerze ARM miała 44 ms (22.12), więc tam próg łapie tylko koszt rosnący z kwadratem długości
        let prog = if cfg!(debug_assertions) { 0.250 } else { 0.040 };
        let najszybszy = czasy.iter().min().copied().unwrap_or(Duration::MAX);
        assert!(
            najszybszy < Duration::from_secs_f64(prog),
            "maskowanie {:.1} ms",
            najszybszy.as_secs_f64() * 1000.0
        );
    }
    let _ = std::fs::remove_dir_all(&katalog);
}

/// Hermes bez własnej redakcji: w wyniku widać tylko to, co ukrył sejf.
fn bez_redakcji() -> crate::KontekstZwrotny {
    ustaw_zwrotny(Box::new(|nazwa, argumenty| match nazwa {
        "redaguj" => Ok(argumenty.get(0).cloned().unwrap_or(Value::Null)),
        _ => Ok(Value::Null),
    }))
}

/// Neon, cały kod (zgody 8): komentarz za wartością w cudzysłowie zostawiał cudzysłowy w szukanej wartości.
#[test]
fn wartosc_w_cudzyslowie_z_komentarzem() {
    for (linia, oczekiwana) in [
        (r#"DB_PASSWORD="tajne-haslo-123" # prod"#, "tajne-haslo-123"),
        ("DB_PASSWORD='tajne-haslo-123'   # prod", "tajne-haslo-123"),
        (r#"DB_PASSWORD="tajne-haslo-123" # stare: "abc""#, "tajne-haslo-123"),
        (r#"DB_PASSWORD="tajne # haslo-123""#, "tajne # haslo-123"),
        (r#"DB_PASSWORD="tajne\" # haslo-123" # prod"#, r#"tajne\" # haslo-123"#),
        (r#"DB_PASSWORD="tajne-haslo-123""#, "tajne-haslo-123"),
        (r#"DB_PASSWORD="tajne"haslo-123""#, r#"tajne"haslo-123"#),
        ("DB_PASSWORD=tajne-haslo-123 # prod", "tajne-haslo-123"),
        ("DB_PASSWORD=tajne#haslo-123", "tajne#haslo-123"),
    ] {
        let oczekiwane = vec![("DB_PASSWORD".to_owned(), oczekiwana.to_owned())];
        assert_eq!(wartosci_z_tekstu("jarvo.env", linia), oczekiwane, "{linia}");
    }
}

/// Neon, cały kod (zgody 8): tekst raz zamaskowany sprawdzamy od nowa, gdy w sejfie przybył klucz.
#[test]
fn nowy_klucz_ukryty_takze_w_tekscie_juz_raz_zamaskowanym() {
    let _zwrotny = bez_redakcji();
    let katalog = katalog_tmp("nowy-klucz");
    let plik = katalog.join("sejf.env");
    let plik_s = plik.to_string_lossy().into_owned();
    let sejf = Sejf::z_zrodlami(move || (Vec::new(), vec![plik_s.clone()]));
    std::fs::write(&plik, "PIERWSZE_HASLO_PASSWORD=pierwsze-haslo-123\n").unwrap();
    let raz = maskuj_tekst("a pierwsze-haslo-123 b drugie-haslo-456 c", Some(&sejf));
    assert!(
        !raz.contains("pierwsze-haslo-123") && raz.contains("drugie-haslo-456"),
        "{raz}"
    );
    std::fs::write(
        &plik,
        "PIERWSZE_HASLO_PASSWORD=pierwsze-haslo-123\nDRUGIE_PASSWORD=drugie-haslo-456\n",
    )
    .unwrap();
    let dwa = maskuj_tekst(&raz, Some(&sejf));
    assert!(!dwa.contains("drugie-haslo-456"), "{dwa}");
    assert!(dwa.starts_with("a ") && dwa.ends_with(" c"), "{dwa}");
    let _ = std::fs::remove_dir_all(&katalog);
}

/// Przegląd 323 (Neon 6): błąd samego sprawdzenia pliku i katalogu też nie odsłania znanych kluczy, a usunięcie tak.
#[cfg(unix)]
#[test]
fn blad_sprawdzenia_pliku_nie_czysci_sejfu() {
    let _zwrotny = bez_redakcji();
    let katalog = katalog_tmp("blad-sprawdzenia");
    let sejfowy = katalog.join("sejf");
    std::fs::create_dir(&sejfowy).unwrap();
    std::fs::write(sejfowy.join("haslo.env"), "DB_PASSWORD=haslo-w-katalogu-2\n").unwrap();
    let plik = katalog.join("sejf.env");
    std::fs::write(&plik, "DB_PASSWORD=haslo-w-pliku-2\n").unwrap();
    let (sejfowy_s, plik_s) = (
        sejfowy.to_string_lossy().into_owned(),
        plik.to_string_lossy().into_owned(),
    );
    let sejf = Sejf::z_zrodlami(move || (vec![sejfowy_s.clone()], vec![plik_s.clone()]));
    let widoczne = |n: usize| {
        let po = maskuj_tekst(&format!("{n} haslo-w-katalogu-2 haslo-w-pliku-2"), Some(&sejf));
        (po.contains("haslo-w-katalogu-2"), po.contains("haslo-w-pliku-2"))
    };
    assert_eq!(widoczne(1), (false, false));
    // dowiązanie do samego siebie: `metadata` zwraca błąd inny niż brak pliku, także u roota
    let schowany = |p: &PathBuf| p.with_extension(if p == &plik { "schowany" } else { "schowany-kat" });
    for p in [&plik, &sejfowy] {
        std::fs::rename(p, schowany(p)).unwrap();
        std::os::unix::fs::symlink(p, p).unwrap();
    }
    assert_eq!(widoczne(2), (false, false));
    for p in [&plik, &sejfowy] {
        std::fs::remove_file(p).unwrap();
    }
    assert_eq!(widoczne(3), (true, true), "plików naprawdę nie ma");
    for p in [&plik, &sejfowy] {
        std::fs::rename(schowany(p), p).unwrap();
    }
    assert_eq!(widoczne(4), (false, false));
    let _ = std::fs::remove_dir_all(&katalog);
}

/// Neon, cały kod (zgody 7): chwilowy błąd odczytu nie wyłącza maskowania do następnej zmiany pliku.
#[cfg(unix)]
#[test]
fn blad_odczytu_sejfu_nie_zostaje_w_pamieci() {
    use std::os::unix::fs::PermissionsExt;
    let _zwrotny = bez_redakcji();
    let katalog = katalog_tmp("blad-odczytu");
    let sejfowy = katalog.join("sejf");
    std::fs::create_dir(&sejfowy).unwrap();
    std::fs::write(sejfowy.join("haslo.env"), "DB_PASSWORD=haslo-w-katalogu-1\n").unwrap();
    let plik = katalog.join("sejf.env");
    std::fs::write(&plik, "DB_PASSWORD=haslo-w-pliku-1\n").unwrap();
    let prawa = |p: &PathBuf, tryb: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(tryb)).unwrap();
    let (sejfowy_s, plik_s) = (
        sejfowy.to_string_lossy().into_owned(),
        plik.to_string_lossy().into_owned(),
    );
    let sejf = Sejf::z_zrodlami(move || (vec![sejfowy_s.clone()], vec![plik_s.clone()]));
    let widoczne = |n: usize| {
        let po = maskuj_tekst(&format!("{n} haslo-w-katalogu-1 haslo-w-pliku-1"), Some(&sejf));
        (po.contains("haslo-w-katalogu-1"), po.contains("haslo-w-pliku-1"))
    };
    prawa(&plik, 0);
    prawa(&sejfowy, 0);
    widoczne(1);
    prawa(&plik, 0o600);
    prawa(&sejfowy, 0o700);
    // prawa nie zmieniają ani czasu, ani rozmiaru pliku
    assert_eq!(widoczne(2), (false, false));
    // znane wartości zostają ukryte, gdy zmienionego pliku przez chwilę nie da się przeczytać
    std::fs::write(&plik, "DB_PASSWORD=haslo-w-pliku-1\nINNE=1\n").unwrap();
    prawa(&plik, 0);
    assert_eq!(widoczne(3), (false, false));
    prawa(&plik, 0o600);
    let _ = std::fs::remove_dir_all(&katalog);
}

/// Neon, cały kod (zgody 9): ta sama ścieżka zapisana literami złożonymi i rozłożonymi (Finder, APFS).
#[cfg(target_os = "macos")]
#[test]
fn miejsce_poufne_niezaleznie_od_zapisu_polskich_liter() {
    let (nfc, nfd) = ("/Users/J\u{f3}zek", "/Users/Jo\u{301}zek");
    for (dom, czytany) in [(nfc, nfd), (nfd, nfc)] {
        let m = Miejsca::new(vec![dom.to_owned()], vec![format!("{dom}/dane/jarvo/konfig")]);
        assert!(m.poufna(&format!("{czytany}/.secrets/konto")).is_some());
        assert!(m.poufna(&format!("{czytany}/dane/jarvo/konfig/klucz")).is_some());
        assert!(m.poufna(&format!("{czytany}/dokumenty/konto")).is_none());
    }
}

/// Neon, cały kod (zgody 9): długa ścieżka Windows ma przedrostek `\\?\`.
#[cfg(windows)]
#[test]
fn miejsce_poufne_niezaleznie_od_przedrostka_dlugiej_sciezki() {
    let m = Miejsca::new(
        vec![r"C:\Users\x".to_owned()],
        vec![r"\\serwer\dane\jarvo\konfig".to_owned()],
    );
    assert!(m.poufna(r"\\?\C:\Users\X\.secrets\konto").is_some());
    assert!(m.poufna(r"\\?\UNC\serwer\dane\jarvo\konfig\klucz").is_some());
    assert!(m.poufna(r"\\?\C:\Users\x\dokumenty\konto").is_none());
}
