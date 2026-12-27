use super::*;
use jarvo_fundament::skrot::sha256_hex;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const AKT: &str = "mcp__phone__act";
const EKRAN: &str = "mcp__phone__screen";
const NUMER: &str = "600100200";
const ADRESY: [(&str, &str); 3] = [
    ("first", "100.99.0.1"),
    ("second", "100.99.0.2"),
    ("third", "100.99.0.3"),
];

fn plik(p: &Path, dane: Value) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, dane.to_string()).unwrap();
}

fn mapa(root: &Path) {
    let adresy: Value = ADRESY
        .iter()
        .map(|(n, ip)| (n.to_string(), json!(format!("{ip}:5555"))))
        .collect();
    plik(&root.join("stan/telefon.json"), json!({"adresy": adresy}));
}

fn flota(wariant: &str, test: impl FnOnce(&Sr)) {
    scenariusz(wariant, |s| {
        s.start(json!({}));
        s.ustaw("here", json!(s.tmp.join("wtyczka")));
        s.ustaw("plik_konfigu", Value::Null);
        mapa(&s.tmp);
        test(s);
    });
}

fn sesja(id: &str, narzedzie: &str, args: Value) -> Value {
    dyspozytor("straznik_zgod", &[json!(narzedzie), args, json!("t"), json!(id)]).unwrap()
}

fn stuknij(id: &str, telefon: &str) -> Value {
    sesja(id, AKT, json!({"phone":telefon, "cmd":"tap"}))
}

#[track_caller]
fn blok(w: Value) -> String {
    assert_eq!(akcja(&w), "block", "{w}");
    komunikat(&w).to_owned()
}

fn postarz(s: &Sr, sekundy: f64) {
    let p = s.tmp.join("stan/telefon-zadania.json");
    let mut dane: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    for wpis in dane.as_object_mut().unwrap().values_mut() {
        wpis["t"] = json!(wpis["t"].as_f64().unwrap() - sekundy);
    }
    plik(&p, dane);
}

#[test]
fn jedno_zadanie_na_kilku_telefonach() {
    flota("", |_| {
        assert!(hak(AKT, json!({"cmd":"tap"})).is_null());
        assert!(stuknij("s1", "third").is_null());
        assert!(hak("mcp__phone__run_recipe", json!({"phone":"second", "name":"lista"})).is_null());
        assert!(terminal("adb -s 100.99.0.3:5555 shell am start -a android.intent.action.VIEW").is_null());
        let cmd = "for N in first:100.99.0.1 third:100.99.0.3; do adb -s ${N#*:}:5555 shell input keyevent 3; done";
        assert!(terminal(cmd).is_null());
        assert!(hak("mcp__phone__read_list", json!({"phone":"third"})).is_null());
    });
}

#[test]
fn petla_adb_zajmuje_tylko_wskazane_telefony() {
    flota("", |_| {
        assert!(terminal("for S in 100.99.0.1 100.99.0.2; do adb -s $S:5555 shell input tap 1 2; done").is_null());
        blok(stuknij("s2", "second"));
        assert!(stuknij("s2", "third").is_null());
    });
}

#[test]
fn odczyt_nie_wiaze_i_nie_blokuje() {
    flota("", |_| {
        assert!(stuknij("s1", "third").is_null());
        assert!(hak("mcp__phone__list_phones", json!({})).is_null());
        assert!(hak("mcp__phone__ping", json!({"phone":"second"})).is_null());
        assert!(hak(EKRAN, json!({"phone":"first"})).is_null());
        assert!(
            terminal("for S in 100.99.0.1 100.99.0.3; do adb -s $S:5555 shell pm list packages | grep olx; done")
                .is_null()
        );
        assert!(terminal("ls 100.99.0.1").is_null());
        assert!(stuknij("s2", "first").is_null());
        assert!(stuknij("s2", "second").is_null());
    });
}

#[test]
fn telefon_zajety_do_dziesieciu_minut_bezczynnosci() {
    flota("", |s| {
        assert!(stuknij("s1", "first").is_null());
        assert!(blok(stuknij("s2", "first")).contains("Telefon first prowadzi teraz inne zadanie"));
        assert!(sesja("s2", EKRAN, json!({"phone":"first"})).is_null());
        assert!(stuknij("s1", "first").is_null());
        postarz(s, 601.0);
        assert!(stuknij("s2", "first").is_null());
        blok(stuknij("s1", "first"));
    });
}

#[test]
fn koniec_tury_zwalnia_tylko_wlasny_telefon_po_minucie() {
    flota("", |s| {
        assert!(stuknij("s1", "second").is_null());
        assert!(stuknij("s9", "third").is_null());
        dyspozytor("zwolnij_po_turze", &[json!("s1"), json!("t")]).unwrap();
        blok(stuknij("s2", "second"));
        postarz(s, 61.0);
        assert!(stuknij("s2", "second").is_null());
        blok(stuknij("s2", "third"));
    });
}

#[test]
fn pulpit_zajety_przez_inne_zadanie() {
    flota("", |_| {
        assert!(hak("pulpit", json!({"akcja":"klik", "x":1, "y":2})).is_null());
        assert!(sesja("s2", "pulpit", json!({"akcja":"zobacz"})).is_null());
        let kroki = json!({"kroki":[{"akcja":"okna"}, {"akcja":"pisz", "tekst":"x"}]});
        assert!(blok(sesja("s2", "pulpit", kroki)).contains("Pulpit prowadzi teraz inne zadanie"));
        assert!(hak("pulpit", json!({"akcja":"pisz", "tekst":"y"})).is_null());
    });
}

fn prywatny(s: &Sr) {
    plik(
        &s.dane.join("jarvo/konfig/prywatne-numery.json"),
        json!({"sha256_9":[sha256_hex(NUMER.as_bytes())]}),
    );
}

fn profil(s: &Sr, nazwa: &str) {
    let dom = s.dane.join("profiles").join(nazwa);
    fs::create_dir_all(&dom).unwrap();
    s.ustaw("hermes_home", json!(dom));
}

#[test]
fn prywatny_numer_blokowany_po_dodaniu_do_listy() {
    flota("", |s| {
        profil(s, "jarvo-web");
        let wpisz = || hak(AKT, json!({"cmd":"type", "text":"+48 600 100 200"}));
        assert!(wpisz().is_null());
        prywatny(s);
        assert!(blok(wpisz()).contains("prywatny numer JARO"));
        blok(hak(
            "browser_exec",
            json!({"code":"fill_input(\"#tel\", \"0048-600.100(200)\")"}),
        ));
        assert!(
            sesja(
                "s9",
                AKT,
                json!({"phone":"second", "cmd":"type", "text":"+48 600 100 201"})
            )
            .is_null()
        );
    });
}

/// Przegląd 323 (Neon 6): gdy przez chwilę nie da się sprawdzić pliku z listą, blokada numeru zostaje.
#[cfg(unix)]
#[test]
fn prywatny_numer_po_bledzie_sprawdzenia_listy() {
    flota("", |s| {
        profil(s, "jarvo-web");
        prywatny(s);
        let lista = s.dane.join("jarvo/konfig/prywatne-numery.json");
        let wpisz = || hak(AKT, json!({"cmd":"type", "text":"+48 600 100 200"}));
        blok(wpisz());
        // dowiązanie do samego siebie: błąd inny niż brak pliku
        fs::remove_file(&lista).unwrap();
        std::os::unix::fs::symlink(&lista, &lista).unwrap();
        blok(wpisz());
        fs::remove_file(&lista).unwrap();
        assert!(wpisz().is_null(), "lista usunięta przez właściciela");
    });
}

/// Neon, cały kod (zgody 7): lista numerów nieczytelna przez chwilę nie wyłącza blokady do następnej zmiany pliku.
#[cfg(unix)]
#[test]
fn prywatny_numer_po_bledzie_odczytu_listy() {
    use std::os::unix::fs::PermissionsExt;
    flota("", |s| {
        profil(s, "jarvo-web");
        prywatny(s);
        let lista = s.dane.join("jarvo/konfig/prywatne-numery.json");
        let prawa = |tryb: u32| fs::set_permissions(&lista, fs::Permissions::from_mode(tryb)).unwrap();
        let wpisz = || hak(AKT, json!({"cmd":"type", "text":"+48 600 100 200"}));
        prawa(0);
        wpisz();
        prawa(0o600);
        blok(wpisz());
    });
}

/// Neon, cały kod (zgody 10): cyfry obok numeru (godzina, data, drugi numer) nie wyłączają blokady.
#[test]
fn prywatny_numer_blokowany_takze_obok_innych_cyfr() {
    flota("", |s| {
        profil(s, "jarvo-web");
        prywatny(s);
        let wyslij = |tekst: &str| hak("send_message", json!({"to":"klient", "text":tekst}));
        for tekst in [
            "Zadzwoń: 600 100 200 12.00",
            "Tel. 600 100 200 (2)",
            "Numery: 600 100 200 - 502 345 678",
            "Numery: 502 345 678 - 600 100 200",
            "27.12.2026 600100200 8",
        ] {
            assert!(blok(wyslij(tekst)).contains("prywatny numer JARO"), "{tekst}");
        }
        for tekst in [
            "Zadzwoń: 600 100 201 12.00",
            "Numery: 502 345 678 - 503 345 678",
            "Faktura 2026-12-27 nr 1002003004005006",
        ] {
            assert!(wyslij(tekst).is_null(), "{tekst}");
        }
    });
}

#[test]
fn prywatny_numer_tylko_agenci_z_pozwoleniem() {
    flota("", |s| {
        plik(
            &s.tmp.join("wtyczka/prywatny-numer.json"),
            json!({"profile":["jarvo-konkursy"]}),
        );
        prywatny(s);
        let wpisz = || {
            hak(
                "browser_exec",
                json!({"code":"fill_input(\"#tel\", \"+48 600 100 200\")"}),
            )
        };
        profil(s, "jarvo-konkursy");
        assert!(wpisz().is_null());
        profil(s, "jarvo-inny");
        assert!(blok(wpisz()).contains("fleet/telefony.md"));
    });
}

#[test]
fn numer_od_wlasciciela_tylko_w_rozmowie() {
    let wpisz = |nazwa: &str, tekst: &str, dalej: bool| {
        let mut kroki = vec![json!({"type_text":{"name":nazwa,"text":tekst}})];
        if dalej {
            kroki.push(json!({"click":{"text":"Dalej"}}));
        }
        hak("komputer", json!({"akcja":"kroki", "kroki":kroki}))
    };
    flota("", |s| {
        prywatny(s);
        assert!(wpisz("Numer telefonu", NUMER, false).is_null());
        assert!(wpisz("Telefon odbiorcy", "+48 600 100 200", false).is_null());
        assert!(wpisz("Numer telefonu", NUMER, true).is_null());
        assert!(hak(AKT, json!({"cmd":"type", "text":"+48 600 100 200"})).is_null());
    });
    flota("kanban", |s| {
        prywatny(s);
        blok(wpisz("Numer telefonu", NUMER, false));
    });
}

#[test]
fn mapa_z_telefon_json_wzgledem_profilu() {
    flota("", |s| {
        let root = s.tmp.join("root");
        let home = root.join("dane/profiles/jarvo");
        fs::create_dir_all(&home).unwrap();
        s.ustaw("hermes_home", json!(home));
        mapa(&root);
        let p = root.join("stan/telefon-zadania.json");
        for (nazwa, ip) in ADRESY {
            assert!(terminal(format!("adb -s {ip}:5555 shell input tap 1 2")).is_null());
            let wpisy: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            assert_eq!(wpisy.as_object().unwrap().keys().collect::<Vec<_>>(), [nazwa]);
            fs::remove_file(&p).unwrap();
        }
        assert!(terminal("adb -s 100.99.0.9:5555 shell input tap 1 2").is_null());
        assert!(!p.exists());
    });
}

#[test]
fn adb_niszczace_blokowane() {
    flota("", |_| {
        for cmd in [
            "$A -s $S shell \"pm clear com.android.chrome\"",
            "adb -s 100.99.0.1:5555 shell cmd package uninstall com.x",
            "adb uninstall com.x",
            "for S in a b; do adb -s $S shell sh -c 'rm -rf /sdcard/Download'; done",
            "adb shell settings delete global x",
            "adb reboot recovery",
            "adb -s $S shell cmd connectivity airplane-mode enable",
            "adb shell settings put global airplane_mode_on 1",
            "adb shell svc wifi disable",
            "adb shell 'cmd wifi set-wifi-enabled disabled'",
        ] {
            assert!(blok(terminal(cmd)).contains("tylko na wyraźne polecenie JARO"), "{cmd}");
        }
    });
}

#[test]
fn adb_odczyt_i_start_przechodza() {
    flota("", |_| {
        for cmd in [
            "$A -s $S shell \"pm list packages\"",
            "adb -s 100.99.0.1:5555 shell am start -n com.android.chrome/.Main",
            "adb -s $S shell cmd connectivity airplane-mode disable",
        ] {
            assert!(terminal(cmd).is_null(), "{cmd}");
        }
    });
}

fn lokalne(s: &Sr, wlaczony: bool, sklep: &str) {
    plik(
        &s.tmp.join("stan/telefon.json"),
        json!({
            "adresy":{"third":"127.0.0.1:5555", "first":"127.0.0.2:5555"},
            "wlaczony":wlaczony, "profile":{"jarvo-sklep":sklep}
        }),
    );
}

#[test]
fn cialo_phoneuse_z_terminala_blokowane() {
    flota("", |s| {
        lokalne(s, true, "first");
        for (cmd, telefon) in [
            (
                "cd /home/jaro/dev/PHONEUSE; HOME=/home/jaro PHONEUSE_PHONE=third /x/mcp-venv/bin/python tools/body.py tap 24",
                "third",
            ),
            (
                "PHONEUSE_PHONE=third python tools/body.py screen | grep -E \"CheckBox|Continue\"",
                "third",
            ),
            (
                "for p in first second third; do PHONEUSE_PHONE=$p python3 /home/jaro/dev/PHONEUSE/tools/body.py ping; done",
                "first",
            ),
            ("python3 body.py open https://nexus.fireworks.ai", "first"),
        ] {
            let msg = blok(terminal(cmd));
            assert!(
                msg.contains(&format!("phone=\"{telefon}\"")) && msg.contains("mcp__phone__task"),
                "{msg}"
            );
        }
    });
}

#[test]
fn czytanie_pliku_ciala_przechodzi() {
    flota("", |s| {
        lokalne(s, true, "first");
        for cmd in [
            "sed -n 1,110p /home/jaro/dev/PHONEUSE/tools/body.py",
            "grep -n 'def tap' tools/body.py",
            "ls -la tools/body.py && git log --oneline -3 -- tools/body.py",
        ] {
            assert!(terminal(cmd).is_null(), "{cmd}");
        }
    });
}

const CIALO: &str = "127.0.0.1:18888";
const TAP: &str = "adb -s 127.0.0.1:5555 shell input tap 1 2";

// Jeden serwer na wszystkie próby stałego portu PhoneUse, tylko w procesie nadrzędnym.
struct Cialo {
    pingi: Arc<AtomicUsize>,
    watek: Option<std::thread::JoinHandle<()>>,
}

impl Cialo {
    fn uruchom() -> Self {
        let serwer = TcpListener::bind(CIALO).unwrap();
        let pingi = Arc::new(AtomicUsize::new(0));
        let n = pingi.clone();
        let watek = std::thread::spawn(move || {
            let odp = json!({"success":true, "service":"PhoneUseBody", "version_name":"1.8.1", "auth_required":true, "token_set":true, "authenticated":false}).to_string();
            for polaczenie in serwer.incoming() {
                let mut strumien = polaczenie.unwrap();
                strumien
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut linie = BufReader::new(&strumien).lines();
                let Some(get) = linie.next() else { break };
                assert!(get.unwrap().starts_with("GET /ping HTTP/"));
                for linia in linie {
                    if linia.unwrap().is_empty() {
                        break;
                    }
                }
                n.fetch_add(1, Ordering::SeqCst);
                write!(
                    strumien,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{odp}",
                    odp.len()
                )
                .unwrap();
            }
        });
        Self {
            pingi,
            watek: Some(watek),
        }
    }
}

impl Drop for Cialo {
    fn drop(&mut self) {
        drop(TcpStream::connect(CIALO));
        let wynik = self.watek.take().unwrap().join();
        if !std::thread::panicking() {
            wynik.unwrap();
        }
    }
}

#[test]
fn adb_ekranu_zalezy_od_sondy_pamieci_i_profilu() {
    let cialo = env::var_os("TEST_ZGODY_WARIANT").is_none().then(Cialo::uruchom);
    flota("pamiec", |s| {
        lokalne(s, true, "first");
        blok(terminal(TAP));
        blok(terminal(TAP));
    });
    if let Some(c) = &cialo {
        assert_eq!(c.pingi.load(Ordering::SeqCst), 1);
    }
    flota("ekran", |s| {
        lokalne(s, true, "first");
        for cmd in [
            "adb -s 127.0.0.1:5555 shell input tap 360 1440",
            "ADB=/x/platform-tools/37.0.1/adb S=127.0.0.1:5555 $ADB -s $S shell \"uiautomator dump /sdcard/u.xml\" && grep text",
            "adb -s 127.0.0.1:5555 exec-out screencap -p > ekran.png",
            "adb -s 127.0.0.1:5555 shell am start -a android.intent.action.VIEW -d https://olx.pl",
            "adb -s 127.0.0.1:5555 shell monkey -p pl.tablica 1",
            "adb -s 127.0.0.1:5555 shell input touchscreen swipe 360 1200 360 400",
            "adb shell input keyevent 4",
            "adb -s $S shell input text kot",
        ] {
            let msg = blok(terminal(cmd));
            assert!(
                msg.contains("phone=\"third\"") && msg.contains("mcp__phone__screen"),
                "{cmd}: {msg}"
            );
        }
        for cmd in [
            "adb -s 127.0.0.1:5555 shell pm list packages | grep olx",
            "adb -s 127.0.0.1:5555 shell dumpsys window | grep mCurrentFocus",
            "adb -s 127.0.0.1:5555 shell getprop ro.product.model",
            "adb -s 127.0.0.1:5555 logcat -d -t 50",
            "adb -s 127.0.0.1:5555 install -r capcut.apk",
            "adb -s emulator-5554 shell input tap 1 2",
            "adb -s 127.0.0.2:5555 shell input tap 1 2",
        ] {
            assert!(terminal(cmd).is_null(), "{cmd}");
        }
        let kod = "import subprocess\nsubprocess.run([\"adb\", \"-s\", \"127.0.0.1:5555\", \"shell\", \"input\", \"tap\", \"1\", \"2\"])";
        blok(hak("execute_code", json!({"code":kod})));
        profil(s, "jarvo-sklep");
        assert!(terminal(TAP).is_null());
    });
    flota("przydzial", |s| {
        lokalne(s, true, "third");
        profil(s, "jarvo-sklep");
        blok(terminal(TAP));
    });
    flota("wylaczony", |s| {
        lokalne(s, false, "third");
        assert!(terminal(TAP).is_null());
    });
    drop(cialo);
    flota("bez_serwera", |s| {
        lokalne(s, true, "first");
        assert!(terminal(TAP).is_null());
    });
    flota("tylko_third", |s| {
        plik(
            &s.tmp.join("stan/telefon.json"),
            json!({"adresy":{"third":"127.0.0.1:5555"}, "wlaczony":true}),
        );
        assert!(terminal(TAP).is_null());
    });
}

#[test]
fn pulpit_pod_yolo_zablokowany() {
    flota("", |s| {
        s.ustaw("yolo", json!(true));
        assert!(blok(hak("pulpit", json!({"akcja":"klik", "x":10, "y":10}))).contains("YOLO"));
    });
}

// Sprawdzenie, czy rozmowa ma terminal, odbywa się w adapterze przed dyspozytorem.
// Odczyty przekazane do Rusta nie mogą przejąć pulpitu ani wymagać jego rezerwacji.
#[test]
fn ogladanie_pulpitu_nie_przeszkadza_w_uruchomieniu_programu() {
    scenariusz("", |_| {
        for akcja in ["zobacz", "okna"] {
            assert!(hak("pulpit", json!({"akcja":akcja})).is_null());
        }
        let program = json!({"akcja":"uruchom", "program":"writer"});
        assert!(sesja("s2", "pulpit", program.clone()).is_null());
        for akcja in ["zobacz", "okna"] {
            assert!(hak("pulpit", json!({"akcja":akcja})).is_null());
        }
        for args in [
            program,
            json!({"akcja":"klawisz", "klawisz":"alt+F11"}),
            json!({"akcja":"kroki", "kroki":[{"akcja":"klawisz", "klawisz":"F5"}]}),
        ] {
            assert!(blok(hak("pulpit", args)).contains("Pulpit prowadzi teraz inne zadanie"));
        }
    });
}

#[test]
fn pulpit_prywatny_numer_zablokowany() {
    flota("", |s| {
        profil(s, "jarvo-web");
        prywatny(s);
        blok(hak("pulpit", json!({"akcja":"pisz", "tekst":"+48 600 100 200"})));
        let kroki = json!([{"akcja":"klik", "x":1, "y":2}, {"akcja":"pisz", "tekst":"600-100-200"}]);
        blok(hak("pulpit", json!({"akcja":"kroki", "kroki":kroki})));
        assert!(hak("pulpit", json!({"akcja":"pisz", "tekst":"+48 600 100 201"})).is_null());
    });
}
