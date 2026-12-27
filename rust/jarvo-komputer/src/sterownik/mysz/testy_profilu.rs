//! Droga kursora do celu i klik w oknie, w którym przeglądarka nie potwierdza ruchów myszy. Przeglądarką jest ten sam
//! program testów uruchomiony jako osobny proces na prawdziwym potoku CDP.

use super::*;
use jarvo_fundament::testowe::Katalog;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};

const KLIK: &str = "sterownik::mysz::testy_profilu::klik_w_przykrytym_oknie_bez_czekania_na_kazdy_ruch";
const ZMIENNA_ATRAPY: &str = "JARVO_TEST_ATRAPA_MYSZY";

/// Klik dojeżdża kursorem: kilka do kilkunastu ruchów, różne punkty, koniec dokładnie w celu, razem 0,1 do 0,45 s.
#[test]
fn droga_myszy_lukiem_do_celu() {
    // SplitMix64 od 7: ten sam ciąg w każdym przebiegu
    let mut stan = 7u64;
    let mut los = |a: f64, b: f64| -> f64 {
        stan = stan.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = stan;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        a + (b - a) * ((z >> 11) as f64 / (1u64 << 53) as f64)
    };
    for (a, b) in [
        ((100.0, 100.0), (900.0, 500.0)),
        ((700.0, 450.0), (712.0, 449.0)),
        ((0.0, 0.0), (1439.0, 899.0)),
    ] {
        let droga = droga_myszy_z(a, b, &mut los);
        assert!((6..=18).contains(&droga.len()), "{droga:?}");
        let punkty: Vec<(f64, f64)> = droga.iter().map(|&(x, y, _)| (x, y)).collect();
        assert_eq!(punkty.last(), Some(&b));
        for (i, punkt) in punkty.iter().enumerate() {
            assert!(!punkty[..i].contains(punkt), "powtórzony {punkt:?}: {droga:?}");
        }
        let razem: f64 = droga.iter().map(|&(_, _, przerwa)| przerwa).sum();
        assert!((0.1..=0.45).contains(&razem), "{razem}");
        let odleglosc = |i: usize| (punkty[i].0 - b.0).abs() + (punkty[i].1 - b.1).abs();
        let srodek = odleglosc(punkty.len() / 2);
        assert!(odleglosc(0) > srodek && srodek > 0.0, "{droga:?}");
    }
    // już na miejscu
    assert_eq!(droga_myszy_z((5.0, 5.0), (5.5, 5.0), &mut los), [(5.5, 5.0, 0.0)]);
}

#[cfg(unix)]
fn potok_atrapy() -> (File, File) {
    use std::os::fd::FromRawFd;
    // SAFETY: `Przegladarka::start` ustawia w tym procesie deskryptory 3 (polecenia) i 4 (odpowiedzi); bierzemy je raz.
    unsafe { (File::from_raw_fd(3), File::from_raw_fd(4)) }
}

#[cfg(windows)]
fn potok_atrapy() -> (File, File) {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    let uchwyty = std::env::args()
        .find_map(|a| a.strip_prefix("--remote-debugging-io-pipes=").map(str::to_owned))
        .unwrap();
    let (polecenia, odpowiedzi) = uchwyty.split_once(',').unwrap();
    let uchwyt = |tekst: &str| tekst.parse::<usize>().unwrap() as RawHandle;
    // SAFETY: uchwyty odziedziczone po `Przegladarka::start` należą do tego procesu; bierzemy je raz.
    unsafe {
        (
            File::from_raw_handle(uchwyt(polecenia)),
            File::from_raw_handle(uchwyt(odpowiedzi)),
        )
    }
}

/// Okno przykryte innym oknem na pulpicie: `mouseMoved` bez potwierdzenia (Chrome potwierdza po ok. 5 s). Każda
/// odpowiedź niesie dotychczasowe zdarzenia myszy.
fn atrapa() {
    let (polecenia, mut odpowiedzi) = potok_atrapy();
    let mut zdarzenia = Vec::new();
    for polecenie in BufReader::new(polecenia).split(0) {
        let polecenie: Value = serde_json::from_slice(&polecenie.unwrap()).unwrap();
        let params = &polecenie["params"];
        if polecenie["method"] == "Input.dispatchMouseEvent" {
            zdarzenia.push(json!([params["type"], params["x"], params["y"]]));
            if params["type"] == "mouseMoved" {
                continue;
            }
        }
        let odpowiedz = json!({"id": polecenie["id"], "result": {"zdarzenia": zdarzenia}});
        odpowiedzi.write_all(format!("{odpowiedz}\0").as_bytes()).unwrap();
        if polecenie["method"] == "Browser.close" {
            return;
        }
    }
}

#[cfg(unix)]
fn polecenie_atrapy(_katalog: &Katalog) -> (String, Vec<String>) {
    let program = std::env::current_exe().unwrap();
    (
        program.to_str().unwrap().to_owned(),
        vec!["--exact".to_owned(), KLIK.to_owned()],
    )
}

/// `Przegladarka::start` wstawia argument z uchwytami zaraz po programie, a program testów nie zna tej opcji: plik cmd
/// przekazuje ją za `--`.
#[cfg(windows)]
fn polecenie_atrapy(katalog: &Katalog) -> (String, Vec<String>) {
    let program = std::env::current_exe().unwrap();
    let cmd = katalog.sciezka().join("atrapa.cmd");
    let tresc = format!("@\"{}\" --exact {KLIK} -- %*\r\n", program.display());
    std::fs::write(&cmd, tresc).unwrap();
    (cmd.to_str().unwrap().to_owned(), Vec::new())
}

fn uruchom_atrape(katalog: &Katalog) -> Arc<Przegladarka> {
    let (program, argumenty) = polecenie_atrapy(katalog);
    let env: Vec<(String, String)> = std::env::vars()
        .chain([(ZMIENNA_ATRAPY.to_owned(), "1".to_owned())])
        .collect();
    let b = Arc::new(Przegladarka::new());
    b.start(&program, &argumenty, &[], &env, None, &mut || Ok(())).unwrap();
    // start procesu poza pomiarem czasu kliknięcia
    b.wyslij("Browser.getVersion", json!({}), None, Some(60.0), &mut || Ok(()))
        .unwrap();
    b
}

/// Pomiar 27.11 na :0 z drugim oknem na wierzchu: każdy ruch drogi czekał ok. 5 s, klik 31 do 86 s (bez drogi 5,6 s).
/// Ruch bez potwierdzenia w `CZAS_RUCHU` kończy drogę: kursor wprost na cel i klik w nim.
#[test]
fn klik_w_przykrytym_oknie_bez_czekania_na_kazdy_ruch() {
    if std::env::var_os(ZMIENNA_ATRAPY).is_some() {
        return atrapa();
    }
    let cel = (300.0, 200.0);
    for dojechany in [false, true] {
        let katalog = Katalog::nowy();
        let b = uruchom_atrape(&katalog);
        let pobrane = katalog.sciezka().to_owned();
        let st = Sterownik::nowy(b.clone(), pobrane, true, None, None, None, None, None);
        let okno = Okno::nowy(1, "cel", "sesja");
        if dojechany {
            okno.stan().mysz = Some(cel); // już nad celem: jeden ruch
        }
        let poczatek = Instant::now();
        let klik = st.mysz(&okno, cel.0, cel.1, "left", 1, 0, None);
        let trwal = poczatek.elapsed().as_secs_f64();
        let odpowiedz = b.wyslij("Test.zdarzenia", json!({}), None, Some(10.0), &mut || Ok(()));
        b.zamknij(10.0, &mut || Ok(())).unwrap();

        klik.unwrap();
        // droga do celu ma kilkanaście ruchów: czekanie na każdy to co najmniej tyle × CZAS_RUCHU, a bez czekania
        // jedno CZAS_RUCHU i pauzy kliknięcia (do 0,5 s); próg zostawia zapas na wolną maszynę, a liczby ruchów
        // pilnują asercje niżej
        assert!(trwal < 10.0 * CZAS_RUCHU, "dojechany {dojechany}: {trwal} s");
        let odpowiedz = odpowiedz.unwrap();
        let zdarzenia: Vec<(&str, f64, f64)> = odpowiedz["zdarzenia"]
            .as_array()
            .unwrap()
            .iter()
            .map(|z| (z[0].as_str().unwrap(), z[1].as_f64().unwrap(), z[2].as_f64().unwrap()))
            .collect();
        assert_eq!(
            zdarzenia.last_chunk(),
            Some(&["mouseMoved", "mousePressed", "mouseReleased"].map(|typ| (typ, cel.0, cel.1))),
            "dojechany {dojechany}: {zdarzenia:?}"
        );
        assert!(zdarzenia.len() <= 4, "dojechany {dojechany}: {zdarzenia:?}");
        assert_eq!(okno.stan().mysz, Some(cel));
    }
}
