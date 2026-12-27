//! Flagi startu, preferencje profilu, pobrane pliki (bez programów), marki i wybór programu przeglądarki
//! (docs/NATYWNIE.md J01, J06, J07, J11). Bez przeglądarki: czyste funkcje i pliki w katalogu testu.

use super::*;
use crate::sterownik::marki_chromium;
use jarvo_fundament::testowe::Katalog;

fn opcje(profil: &Path, port_proxy: u16, okno: bool) -> OpcjeFlag<'_> {
    OpcjeFlag {
        profil,
        port_proxy: Some(port_proxy),
        okno,
        ekran: EKRAN,
        bez_piaskownicy: false,
        jezyk: "pl",
        emulacja: false,
        program: None,
    }
}

fn ma(flagi: &[String], flaga: &str) -> bool {
    flagi.iter().any(|f| f == flaga)
}

fn ma_poczatek(flagi: &[String], poczatek: &str) -> bool {
    flagi.iter().any(|f| f.starts_with(poczatek))
}

#[test]
fn flagi_proxy_quic_webrtc_i_tryb() {
    let katalog = Katalog::nowy();
    let profil = katalog.sciezka().join("profil");
    let f = flagi(&opcje(&profil, 19201, false));
    // własny profil: Chrome 136+ nie wpuszcza CDP na domyślny
    assert_eq!(f[0], format!("--user-data-dir={}", profil.display()));
    for flaga in [
        "--proxy-server=http://127.0.0.1:19201",
        "--proxy-bypass-list=<-loopback>",
        "--disable-quic",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--headless=new",
        "--deny-permission-prompts",
        "--site-per-process",
        "--disable-extensions",
        "--disable-sync",
        "--disable-search-engine-choice-screen",
        "--hide-crash-restore-bubble",
        "--no-first-run",
        "--no-default-browser-check",
    ] {
        assert!(ma(&f, flaga), "{flaga}: {f:?}");
    }
    assert_eq!(f.last().unwrap(), "about:blank");
    // Cast szuka w sieci po UDP; bez bfcache (pomiar 29.11: −46% RAM po sesji)
    let cechy: Vec<&str> = f
        .iter()
        .find_map(|x| x.strip_prefix("--disable-features="))
        .unwrap()
        .split(',')
        .collect();
    for cecha in ["MediaRouter", "BackForwardCache", "SpareRendererForSitePerProcess"] {
        assert!(cechy.contains(&cecha), "{cecha}: {cechy:?}");
    }
    assert!(!ma(&flagi(&opcje(katalog.sciezka(), 19201, true)), "--headless=new"));

    // GPU tylko bez emulacji: x64 na Windows arm64 bez GPU i bez SwiftShadera (renderer nowej karty nie czeka na JIT)
    let emulacja = flagi(&OpcjeFlag {
        emulacja: true,
        ..opcje(katalog.sciezka(), 19201, false)
    });
    for flaga in [
        "--disable-gpu",
        "--disable-software-rasterizer",
        "--renderer-process-limit=100",
    ] {
        assert!(ma(&emulacja, flaga), "{flaga}: {emulacja:?}");
    }
    assert_eq!(emulacja.last().unwrap(), "about:blank");
    assert!(!ma(&f, "--disable-gpu") && !ma_poczatek(&f, "--renderer-process-limit"));
}

/// Bez wyłączania blokady wyskakujących okien i ochrony przed phishingiem, bez portu DevTools (CDP tylko po potoku)
/// i bez piaskownicy wyłączonej domyślnie.
#[test]
fn flagi_bez_oslabien_playwrighta_i_portu_cdp() {
    let katalog = Katalog::nowy();
    let f = flagi(&opcje(katalog.sciezka(), 1, true)).join(" ");
    for zakazana in [
        "--disable-popup-blocking",
        "--disable-client-side-phishing-detection",
        "--remote-debugging-port",
        "--no-sandbox",
        "--disable-web-security",
        "--enable-automation",
        "--disable-background-networking",
    ] {
        assert!(!f.contains(zakazana), "{zakazana}: {f}");
    }
    let bez_piaskownicy = flagi(&OpcjeFlag {
        bez_piaskownicy: true,
        ..opcje(katalog.sciezka(), 1, true)
    });
    assert!(ma(&bez_piaskownicy, "--no-sandbox"));
}

/// Antybot: przeglądarka w tle ma ekran większy od okna z paskiem zadań (nie 800×600 przy oknie 1440×900), mysz,
/// user-agenta bez HeadlessChrome z wersji w katalogu (także dla service workerów), a na Linuksie z kartą graficzną
/// WebGL z karty zamiast SwiftShadera; okno i emulacja bez tych flag.
#[test]
fn flagi_w_tle_bez_cech_trybu_bez_okna() {
    let katalog = Katalog::nowy();
    let profil = katalog.sciezka();
    let f = flagi_systemu(&opcje(profil, 1, false), true, || true);
    assert!(ma(&f, "--screen-info={0,0 1920x1080 workAreaBottom=48}"), "{f:?}");
    assert!(ma(&f, &format!("--blink-settings={MYSZ_W_TLE}")), "{f:?}");
    assert!(ma(&f, "--use-gl=angle") && ma(&f, "--use-angle=gl-egl"), "{f:?}");
    assert_eq!(f.last().unwrap(), "about:blank");

    let duzy = OpcjeFlag {
        ekran: (2560.0, 1440.0),
        ..opcje(profil, 1, false)
    };
    let duzy = flagi_systemu(&duzy, true, || true);
    assert!(ma(&duzy, "--screen-info={0,0 2560x1488 workAreaBottom=48}"), "{duzy:?}");

    let okno = flagi_systemu(&opcje(profil, 1, true), true, || true).join(" ");
    for flaga in ["--screen-info", "--use-angle", "--blink-settings"] {
        assert!(!okno.contains(flaga), "{flaga}: {okno}");
    }
    let emulacja = OpcjeFlag {
        emulacja: true,
        ..opcje(profil, 1, false)
    };
    assert!(!ma(&flagi_systemu(&emulacja, true, || true), "--use-angle=gl-egl"));
    // VPS, CI: zostaje SwiftShader
    let bez_karty = flagi_systemu(&opcje(profil, 1, false), true, || false);
    assert!(!ma(&bez_karty, "--use-angle=gl-egl"));

    let program = profil.join("chrome-komputer/158.0.8127.36/chrome-linux64/chrome");
    let ua = user_agent(Some(&program)).unwrap();
    assert!(
        ua.ends_with("AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36"),
        "{ua}"
    );
    assert!(!ua.contains("Headless"), "{ua}");
    let z_programem = |okno: bool| {
        let opcje = OpcjeFlag {
            program: Some(&program),
            ..opcje(profil, 1, okno)
        };
        flagi_systemu(&opcje, true, || false)
    };
    assert!(ma(&z_programem(false), &format!("--user-agent={ua}")));
    assert!(!ma_poczatek(&z_programem(true), "--user-agent"));
    // bez wersji: tylko nadpisanie CDP
    assert_eq!(user_agent(Some(Path::new("/opt/chrome/chrome"))), None);
}

/// `navigator.userAgentData` odczytane z Chrome for Testing 157 i 158 w tle bez nadpisania: nadpisanie user-agenta
/// daje te same.
#[test]
fn marki_jak_chrome_for_testing_tej_wersji() {
    for (pelna, marki) in [
        (
            "157.0.8103.78",
            [("Chromium", "157", "157.0.8103.78"), ("Not-A.Brand", "99", "99.0.0.0")],
        ),
        (
            "158.0.8127.36",
            [("Not.A/Brand", "24", "24.0.0.0"), ("Chromium", "158", "158.0.8127.36")],
        ),
    ] {
        let (krotkie, pelne) = marki_chromium(pelna, None);
        assert_eq!(krotkie, marki.map(|(m, w, _)| json!({"brand": m, "version": w})));
        assert_eq!(pelne, marki.map(|(m, _, p)| json!({"brand": m, "version": p})));
    }
}

#[test]
fn preferencje_profilu_scalone_z_przegladarka() {
    let katalog = Katalog::nowy();
    let (profil, pobrane) = (katalog.sciezka().join("profil"), katalog.sciezka().join("pobrane"));
    let plik = profil.join("Default/Preferences");
    fs::create_dir_all(profil.join("Default")).unwrap();
    let zapisane = json!({
        "profile": {"exit_type": "Crashed", "exited_cleanly": false, "name": "Jarvo"},
        "credentials_enable_service": false,
        "extensions": {"x": 1}
    });
    fs::write(&plik, zapisane.to_string()).unwrap();
    fs::write(profil.join("SingletonLock"), "x").unwrap();

    przygotuj_profil(&profil, &pobrane).unwrap();

    let p: Value = serde_json::from_str(&fs::read_to_string(&plik).unwrap()).unwrap();
    assert_eq!(p["credentials_enable_service"], true);
    assert_eq!(p["profile"]["password_manager_enabled"], true);
    assert_eq!(p["profile"]["exit_type"], "Normal");
    assert_eq!(p["profile"]["exited_cleanly"], true);
    // reszta przeglądarki zostaje
    assert_eq!(p["profile"]["name"], "Jarvo");
    assert_eq!(p["extensions"], json!({"x": 1}));
    assert_eq!(p["autofill"]["credit_card_enabled"], false);
    assert_eq!(p["signin"]["allowed"], false);
    assert_eq!(p["download"]["default_directory"], pobrane.to_str().unwrap());
    assert_eq!(p["download"]["prompt_for_download"], false);
    assert_eq!(p["safebrowsing"]["enabled"], true);
    // WebRTC drugi raz w preferencjach: pełny Chrome je czyta (chrome-headless-shell tylko flagę)
    assert_eq!(
        p["webrtc"],
        json!({
            "ip_handling_policy": "disable_non_proxied_udp",
            "multiple_routes_enabled": false,
            "nonproxied_udp_enabled": false
        })
    );
    assert_eq!(p["profile"]["default_content_setting_values"]["clipboard"], 2);
    assert!(!profil.join("SingletonLock").exists());
    assert!(pobrane.is_dir());
}

#[test]
fn pliki_wykonywalne_odrzucane() {
    for nazwa in [
        "instalator.exe",
        "SETUP.MSI",
        "faktura.pdf.exe",
        "skrypt.ps1",
        "a.bat",
        "x.cmd",
        "obraz.iso",
        "app.dmg",
        "paczka.pkg",
        "run.sh",
        "x.AppImage",
        "skrot.lnk",
        "makro.vbs",
        "lib.dll",
        "plik.jar",
        "a.scr",
        "instaluj.exe.",
        "x.command",
    ] {
        assert!(wykonywalny(nazwa), "{nazwa}");
    }
}

#[test]
fn dokumenty_przechodza() {
    for nazwa in [
        "faktura.pdf",
        "zdjecie.JPG",
        "dane.csv",
        "umowa.docx",
        "archiwum.zip",
        "README",
    ] {
        assert!(!wykonywalny(nazwa), "{nazwa}");
    }
}

#[test]
fn bezpieczna_nazwa_pobranego_pliku() {
    let katalog = Katalog::nowy();
    let k = katalog.sciezka();
    fs::write(k.join("faktura.pdf"), "x").unwrap();
    for (nazwa, wynik) in [
        ("../../etc/passwd", "passwd"),
        ("C:\\Windows\\win.ini", "win.ini"),
        ("fa\"k:t*u?r|a.pdf", "fa_k_t_u_r_a.pdf"),
        ("CON.txt", "pobrany-plik.txt"),
        ("faktura.pdf", "faktura (2).pdf"),
    ] {
        assert_eq!(bezpieczna_nazwa(nazwa, k), wynik, "{nazwa}");
    }
    // ucięcie długiej nazwy nie zostawia rozszerzenia programu ze środka („….exe.pdf” → „….exe”)
    for nazwa in [
        format!("{}.pdf", "a".repeat(400)),
        format!("{}.exe.pdf", "a".repeat(146)),
        format!("{}.exe{}.pdf", "b".repeat(147), "c".repeat(20)),
    ] {
        let wynik = bezpieczna_nazwa(&nazwa, k);
        assert!(wynik.chars().count() <= 150, "{wynik}");
        assert!(wynik.ends_with(".pdf") && !wykonywalny(&wynik), "{wynik}");
    }
}

/// Zmienna próby Komputera, próba z ustawień, potem Google Chrome z systemu.
#[test]
fn program_przegladarki() {
    let katalog = Katalog::nowy();
    let chrome = katalog.sciezka().join("google-chrome");
    fs::write(&chrome, b"").unwrap();
    let chrome = chrome.to_str().unwrap();
    let nie_ma = katalog.sciezka().join("nie-ma");
    let brak = ("JARVO_CHROME_PROBA", nie_ma.to_str().unwrap());
    let wybrany = |zmienne: &[(&str, &str)], ustawienia: Value| {
        let env: HashMap<String, String> = zmienne
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        program(Some(&Slownik(&env)), Some(&ustawienia))
    };
    assert_eq!(wybrany(&[brak], json!({})), None);
    assert_eq!(
        wybrany(&[brak, ("JARVO_KOMPUTER_CHROME_PROBA", "x")], json!({})).as_deref(),
        Some("x")
    );
    assert_eq!(
        wybrany(&[brak], json!({"proba": "y", "chrome": "/stary/pin/cft"})).as_deref(),
        Some("y")
    );
    assert_eq!(
        wybrany(&[("JARVO_CHROME_PROBA", chrome)], json!({"chrome": "/stary/pin/cft"})).as_deref(),
        Some(chrome)
    );
}

/// Windows ARM64: wyłączone GPU tylko dla przeglądarki x64 (emulacja); natywny Chromium ARM64 i inne systemy nie.
#[test]
fn x64_w_emulacji_po_naglowku_pe() {
    let katalog = Katalog::nowy();
    let pe = |maszyna: u16| {
        let mut dane = [0u8; 4096];
        dane[..2].copy_from_slice(b"MZ");
        dane[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        dane[0x80..0x84].copy_from_slice(b"PE\0\0");
        dane[0x84..0x86].copy_from_slice(&maszyna.to_le_bytes());
        let plik = katalog.sciezka().join(format!("chrome-{maszyna:x}.exe"));
        fs::write(&plik, dane).unwrap();
        plik
    };
    let (x64, arm) = (pe(0x8664), pe(0xAA64));
    assert!(x64_w_emulacji(&x64, "ARM64"));
    assert!(!x64_w_emulacji(&arm, "ARM64"));
    assert!(!x64_w_emulacji(&x64, "AMD64"));
    assert!(!x64_w_emulacji(&katalog.sciezka().join("brak"), "ARM64"));
}
