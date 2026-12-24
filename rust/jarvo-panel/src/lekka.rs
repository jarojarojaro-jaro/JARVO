//! Lżejsza wersja filmu oddanego właścicielowi: ta sama jakość na oko, wyraźnie mniejszy plik. Powstaje w tle zaraz po
//! oddaniu (`MEDIA:` albo ścieżka filmu w odpowiedzi, załącznik skończonego zadania) i przy otwarciu starszego filmu,
//! jedna naraz i z niskim priorytetem. Gra ją podgląd i daje „Pobierz” (`pliki.rs` „bilety”). Oryginał zostaje nietknięty
//! i pod swoją ścieżką, więc agent wgrywa na zewnątrz dokładnie to, co zrobił.
//!
//! Ustawienie zmierzone na filmie 720x720, 7,3 Mbit/s (24.12): libx264 medium CRF 20 = 2,2 MB z 7,3 MB przy VMAF 96.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use jarvo_fundament::system;
use jarvo_logika_panelu::hq_hq_core;
use regex::Regex;
use serde_json::Value;

use crate::eksport::edytor::proxy_key;
use crate::media;

/// Mniejszy film i tak przychodzi od razu.
const MIN_BAJTOW: u64 = 1024 * 1024;
/// Poniżej tylu bitów na piksel CRF 20 nie zejdzie o ćwierć, a kodowanie długiego filmu trwa.
const MIN_BITOW_NA_PIKSEL: f64 = 0.05;
const KODOWANIE_S: f64 = 3.0 * 3600.0;
const TRZYMAJ: Duration = Duration::from_secs(30 * 86400);

static FILM_MEDIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)MEDIA:[ \t]*["'`]?([^\n"'`]+?\.(?:mp4|webm|mov|mkv|m4v))\b"#).unwrap());
static FILM_SCIEZKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:/|\b[a-z]:[\\/])[^\s"'`<>|()\[\]]+\.(?:mp4|webm|mov|mkv|m4v)\b"#).unwrap());

type Zlecenie = (PathBuf, String);
static W_KOLEJCE: LazyLock<Mutex<HashSet<Zlecenie>>> = LazyLock::new(Mutex::default);
static KOLEJKA: LazyLock<Mutex<Sender<Zlecenie>>> = LazyLock::new(|| {
    let (nadaj, odbierz) = channel::<Zlecenie>();
    let _ = std::thread::Builder::new()
        .name("lekkie-filmy".to_owned())
        .spawn(move || {
            for z in odbierz {
                if let Some(film) = media::media_path(&z.0, &z.1)
                    && let Err(e) = zrob(&z.0, &film)
                {
                    eprintln!("jarvo-hq: lżejsza wersja filmu nie powstała: {e}");
                }
                W_KOLEJCE.lock().unwrap_or_else(|e| e.into_inner()).remove(&z);
            }
        });
    Mutex::new(nadaj)
});

fn filmy_w_tekscie(tekst: &str) -> Vec<&str> {
    let po_media = FILM_MEDIA.captures_iter(tekst).filter_map(|c| c.get(1));
    let mut filmy: Vec<&str> = po_media
        .chain(FILM_SCIEZKA.find_iter(tekst))
        .map(|m| m.as_str())
        .collect();
    filmy.sort_unstable();
    filmy.dedup();
    filmy
}

/// Filmy z odpowiedzi oddanej właścicielowi do kolejki; dysk sprawdza dopiero wątek w tle.
pub(crate) fn z_odpowiedzi(home: &Path, tekst: &str) {
    for film in filmy_w_tekscie(tekst) {
        zlec(home, film);
    }
}

#[cfg(test)]
pub(crate) static ZLECONE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

pub(crate) fn zlec(home: &Path, film: &str) {
    #[cfg(test)]
    ZLECONE.lock().unwrap().insert(film.to_owned());
    let z = (home.to_owned(), film.to_owned());
    if W_KOLEJCE.lock().unwrap_or_else(|e| e.into_inner()).insert(z.clone()) {
        let _ = KOLEJKA.lock().unwrap_or_else(|e| e.into_inner()).send(z);
    }
}

/// Miejsce lżejszej wersji: nazwa zależy od ścieżki, rozmiaru i czasu filmu, więc po zmianie oryginału jest nowa.
fn miejsce(home: &Path, film: &Path) -> Option<PathBuf> {
    let jarvo = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let klucz = proxy_key(film, "").ok()?;
    Some(jarvo.join("state").join("filmy").join(format!("{klucz}.mp4")))
}

pub(crate) fn gotowa(home: &Path, film: &Path) -> Option<PathBuf> {
    miejsce(home, film).filter(|p| p.is_file())
}

fn polecenie(ffmpeg: &str, film: &Path, cel: &Path, kodek_dzwieku: &str) -> Vec<String> {
    let nice = system::ktory(OsStr::new("nice"), None).filter(|_| !cfg!(windows));
    let mut cmd: Vec<String> = match nice {
        Some(n) => vec![n.to_string_lossy().into_owned(), "-n".to_owned(), "15".to_owned()],
        None => Vec::new(),
    };
    // AAC zostaje co do bajtu; innego dźwięku Safari z pliku MP4 nie zagra
    let dzwiek: &[&str] = if kodek_dzwieku == "aac" {
        &["-c:a", "copy"]
    } else {
        &["-c:a", "aac", "-b:a", "192k"]
    };
    let film = film.to_string_lossy();
    let cel = cel.to_string_lossy();
    let zrodlo = [
        ffmpeg,
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        &film,
    ];
    let obraz = "-map 0:v:0 -map 0:a? -map_metadata 0 -vf crop=trunc(iw/2)*2:trunc(ih/2)*2 \
                 -c:v libx264 -preset medium -crf 20 -pix_fmt yuv420p -threads 3";
    let plik = ["-movflags", "+faststart", "-f", "mp4", &cel];
    cmd.extend(zrodlo.iter().map(|s| (*s).to_owned()));
    cmd.extend(obraz.split_whitespace().map(str::to_owned));
    cmd.extend(dzwiek.iter().chain(&plik).map(|s| (*s).to_owned()));
    cmd
}

fn warto(info: &Value, bajty: u64) -> bool {
    let liczba = |k: &str| info[k].as_f64().unwrap_or(0.0);
    let piksele = liczba("w") * liczba("h") * liczba("fps") * liczba("duration");
    // HDR zakodowany jako zwykłe yuv420p wyszedłby wyprany z kolorów
    info["video"] == true
        && info["hdr"].is_null()
        && piksele > 0.0
        && bajty as f64 * 8.0 / piksele > MIN_BITOW_NA_PIKSEL
}

fn zrob(home: &Path, film: &Path) -> Result<(), String> {
    if media::media_kind(film) != Some("video") {
        return Ok(());
    }
    let bajty = fs::metadata(film).map_err(|e| e.to_string())?.len();
    let Some(cel) = miejsce(home, film) else {
        return Ok(());
    };
    // pusty znacznik: ten film nie ma lżejszej wersji, nie licz go drugi raz
    let bez_zysku = cel.with_extension("nie");
    if bajty < MIN_BAJTOW || cel.is_file() || bez_zysku.is_file() {
        return Ok(());
    }
    let narzedzia = media::tools();
    let Some(ffmpeg) = narzedzia.ffmpeg.filter(|_| narzedzia.ffprobe.is_some()) else {
        return Ok(());
    };
    let katalog = cel.parent().unwrap_or(&cel);
    fs::create_dir_all(katalog).map_err(|e| e.to_string())?;
    sprzatnij(katalog);
    let info = media::probe(film);
    let czesc = cel.with_extension(format!("{}.part", std::process::id()));
    let wynik = if warto(&info, bajty) {
        let cmd = polecenie(&ffmpeg, film, &czesc, info["acodec"].as_str().unwrap_or("aac"));
        koduj(&cmd, &czesc, &info, bajty)
    } else {
        Ok(false)
    };
    let zapis = match wynik {
        // w trakcie kodowania agent mógł podmienić film
        Ok(true) if miejsce(home, film).as_ref() == Some(&cel) => fs::rename(&czesc, &cel).map_err(|e| e.to_string()),
        Ok(true) => Ok(()),
        Ok(false) => fs::write(&bez_zysku, b"").map_err(|e| e.to_string()),
        Err(e) => fs::write(&bez_zysku, b"").map_err(|z| z.to_string()).and(Err(e)),
    };
    let _ = fs::remove_file(&czesc);
    zapis
}

/// `true`, gdy powstał cały film mniejszy o co najmniej ćwierć.
fn koduj(cmd: &[String], cel: &Path, info: &Value, bajty: u64) -> Result<bool, String> {
    let (kod, _, blad) = crate::eksport::proces::uruchom_capture(cmd, Some(KODOWANIE_S))?;
    if kod != 0 {
        let blad = String::from_utf8_lossy(&blad);
        let ostatnia = blad.trim().lines().last().unwrap_or("bez opisu");
        return Err(format!(
            "ffmpeg: kod {kod}, {}",
            ostatnia.chars().take(300).collect::<String>()
        ));
    }
    // uszkodzone źródło kończy się kodem 0 i uciętym filmem
    let czas = |i: &Value| i["duration"].as_f64().unwrap_or(0.0);
    if (czas(&media::probe(cel)) - czas(info)).abs() > 0.5 {
        return Err("wynik ma inną długość niż film".to_owned());
    }
    let nowe = fs::metadata(cel).map_err(|e| e.to_string())?.len();
    Ok(nowe * 4 <= bajty * 3)
}

/// Wersje starsze niż 30 dni odchodzą; otwarcie filmu zrobi je od nowa.
fn sprzatnij(katalog: &Path) {
    for plik in fs::read_dir(katalog).into_iter().flatten().flatten() {
        let stary = plik
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|w| w > TRZYMAJ));
        if stary {
            let _ = fs::remove_file(plik.path());
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn filmy_z_odpowiedzi_bez_adresow_i_innych_plikow() {
        let tekst = "Gotowe.\nMEDIA:/dane/moje filmy/a b.mp4\nTeż `/dane/x/c.MOV`, (/dane/d.webm). MEDIA: \"/dane/e.mkv\"\n\
                     D:\\dane\\f.mp4 oraz /dane/g.mp4.txt.gz, /dane/h.png, https://przyklad.pl/i.mp4";
        let filmy = filmy_w_tekscie(tekst);
        for f in [
            "/dane/moje filmy/a b.mp4",
            "/dane/x/c.MOV",
            "/dane/d.webm",
            "/dane/e.mkv",
            "D:\\dane\\f.mp4",
        ] {
            assert!(filmy.contains(&f), "{f}: {filmy:?}");
        }
        assert!(!filmy.iter().any(|f| f.contains(".png")), "{filmy:?}");
    }

    #[test]
    fn warto_tylko_gdy_film_jest_ciezki_i_nie_hdr() {
        let info = |hdr: Value| json!({"video": true, "w": 720, "h": 720, "fps": 24.0, "duration": 8.0, "hdr": hdr});
        assert!(warto(&info(Value::Null), 7_335_512));
        assert!(!warto(&info(Value::Null), 400_000));
        assert!(!warto(&info(json!("hlg")), 7_335_512));
        assert!(!warto(&json!({"ok": false}), 7_335_512));
    }

    /// Prawdziwy ffmpeg: ciężki film dostaje wersję mniejszą o ćwierć, ten sam dźwięk co do bajtu i nietknięty oryginał.
    #[test]
    fn ciezki_film_dostaje_lzejsza_wersje_a_lekki_zostaje() {
        let narzedzia = media::tools();
        let (Some(ffmpeg), Some(_)) = (narzedzia.ffmpeg, narzedzia.ffprobe) else {
            eprintln!("pominięte: brak ffmpeg");
            return;
        };
        let katalog = tempfile::tempdir().unwrap();
        let home = katalog.path();
        let film = |nazwa: &str, crf: &str| {
            let cel = home.join(nazwa);
            let zrodlo = "-f lavfi -i testsrc2=s=640x360:r=24:d=4,noise=alls=12:allf=t -f lavfi -i sine=d=4 \
                          -pix_fmt yuv420p -c:v libx264 -preset veryfast -c:a aac -crf";
            let ok = std::process::Command::new(&ffmpeg)
                .args(["-loglevel", "error"])
                .args(zrodlo.split_whitespace())
                .arg(crf)
                .arg(&cel)
                .status();
            assert!(ok.unwrap().success());
            cel
        };
        let ciezki = film("ciezki.mp4", "4");
        let przed = fs::read(&ciezki).unwrap();
        zrob(home, &ciezki).unwrap();
        let lekka = gotowa(home, &ciezki).expect("lżejsza wersja");
        assert!(fs::metadata(&lekka).unwrap().len() * 4 <= przed.len() as u64 * 3);
        assert_eq!(fs::read(&ciezki).unwrap(), przed);
        let info = media::probe(&lekka);
        assert_eq!(
            (&info["w"], &info["h"], &info["acodec"]),
            (&json!(640), &json!(360), &json!("aac"))
        );

        let skromny = film("skromny.mp4", "20");
        zrob(home, &skromny).unwrap();
        assert_eq!(gotowa(home, &skromny), None);
        // zmiana oryginału unieważnia starą wersję
        fs::write(&ciezki, b"inny film").unwrap();
        assert_eq!(gotowa(home, &ciezki), None);
    }
}
