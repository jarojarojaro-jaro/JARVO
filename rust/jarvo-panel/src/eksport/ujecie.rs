//! Natywna logika `/edit/ujecie` z `jarvo skrypt projekt popraw-ujecie --bez-renderu --postep`: wczytanie projektu,
//! walidacja klipu, render `jarvo skrypt html_wideo` (program profilu Wideografa), podmiana źródła w `<film>-sciezki/`,
//! zapis projektu i wpis recenzji zmiany.

use std::fs;
use std::path::{Path, PathBuf};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, tekst_pythona, zaokraglij};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system::{self, py_strip};
use jarvo_fundament::wspolne::{f64_value, prawda};
use jarvo_logika_instalacji::instalator::shlex_quote;
use jarvo_wideo::edytor::{dane_z_json, project_path, zapisz_atomowo, zmiana_dodaj, zmiany_path};
use serde_json::{Map, Value};

use super::edytor::{BladEdycji, normalize};
use super::util::{czas_teraz, float_py, int_py, py_eq, py_g, stem_py, str_py, sufiks_py, with_name_py};

#[derive(Debug)]
pub(crate) struct Przygotowanie {
    pub cmd: Vec<String>,
    pub tmp: PathBuf,
    pub proj: Value,
    pub od: f64,
}

fn sciezki_dir(film: &Path) -> PathBuf {
    with_name_py(film, &format!("{}-sciezki", stem_py(film)))
}

fn float_req(v: Option<&Value>) -> Result<f64, String> {
    match v {
        Some(x) => float_py(x).ok_or_else(|| "float()".to_owned()),
        None => Err("float()".to_owned()),
    }
}

fn float_truthy(v: Option<&Value>) -> Result<Option<f64>, String> {
    match v {
        Some(x) if prawda(x) => float_py(x).map(Some).ok_or_else(|| "float()".to_owned()),
        _ => Ok(None),
    }
}

fn komunikat(e: Blad) -> String {
    BladEdycji::from(e).komunikat()
}

fn projekt_z_pliku(film: &Path) -> Option<Value> {
    let tekst = fs::read_to_string(project_path(film)).ok()?;
    let v: Value = serde_json::from_str(&tekst).ok()?;
    v.is_object().then_some(v)
}

fn zaladuj_projekt(film: &Path) -> Result<Value, String> {
    let pp = project_path(film);
    let tekst = fs::read_to_string(&pp).map_err(|e| e.to_string())?;
    let proj: Value = serde_json::from_str(&tekst).map_err(|e| e.to_string())?;
    if !proj.is_object() {
        return Err("projekt nie jest obiektem".to_owned());
    }
    Ok(proj)
}

fn klip_po_id(proj: &Value, id_: &str) -> Result<usize, String> {
    let Some(clips) = proj.get("clips").and_then(Value::as_array) else {
        return Err(format!("nie ma klipu o id {id_} (lista: jarvo skrypt projekt pokaz)"));
    };
    let Some(i) = clips.iter().position(|x| {
        x.as_object()
            .is_some_and(|obj| matches!(obj.get("id"), Some(Value::String(s)) if s == id_))
    }) else {
        return Err(format!("nie ma klipu o id {id_} (lista: jarvo skrypt projekt pokaz)"));
    };
    let c = clips.get(i).and_then(Value::as_object).unwrap();
    let kind_ok = matches!(c.get("kind"), Some(Value::String(s)) if s == "video");
    let speed = match c.get("speed") {
        Some(v) if prawda(v) => float_py(v).ok_or_else(|| "float()".to_owned())?,
        _ => 1.0,
    };
    if !kind_ok || speed != 1.0 {
        return Err(format!(
            "klip {id_}: podmienić da się ujęcie wideo w zwykłym tempie (speed 1)"
        ));
    }
    Ok(i)
}

fn shlex_split(s: &str) -> Result<Vec<String>, String> {
    let znaki: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut ma_arg = false;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            if ma_arg {
                out.push(std::mem::take(&mut cur));
                ma_arg = false;
            }
            i += 1;
            continue;
        }
        ma_arg = true;
        match c {
            '\'' => {
                i += 1;
                let mut zamkniete = false;
                while i < znaki.len() {
                    if znaki[i] == '\'' {
                        zamkniete = true;
                        i += 1;
                        break;
                    }
                    cur.push(znaki[i]);
                    i += 1;
                }
                if !zamkniete {
                    return Err("No closing quotation".to_owned());
                }
            }
            '"' => {
                i += 1;
                let mut zamkniete = false;
                while i < znaki.len() {
                    let d = znaki[i];
                    if d == '"' {
                        zamkniete = true;
                        i += 1;
                        break;
                    }
                    if d == '\\' {
                        i += 1;
                        if i >= znaki.len() {
                            return Err("No escaped character".to_owned());
                        }
                        let e = znaki[i];
                        if matches!(e, '"' | '\\' | '$' | '`') {
                            cur.push(e);
                        } else if e != '\n' {
                            cur.push('\\');
                            cur.push(e);
                        }
                        i += 1;
                    } else {
                        cur.push(d);
                        i += 1;
                    }
                }
                if !zamkniete {
                    return Err("No closing quotation".to_owned());
                }
            }
            '\\' => {
                i += 1;
                if i >= znaki.len() {
                    return Err("No escaped character".to_owned());
                }
                cur.push(znaki[i]);
                i += 1;
            }
            _ => {
                cur.push(c);
                i += 1;
            }
        }
    }
    if ma_arg {
        out.push(cur);
    }
    Ok(out)
}

fn wartosci_strony(strona: &Path) -> Option<Value> {
    let rodzic = strona.parent()?;
    let p = rodzic.join(crate::linki::PARAMETRY);
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1).ok()?;
    let v: Value = serde_json::from_str(&tekst).ok()?;
    let obj = v.as_object()?;
    let pola = match obj.get("pola") {
        Some(v) if prawda(v) => v,
        _ => return None,
    };
    let arr = pola.as_array()?;
    let mut out = Map::new();
    for p in arr {
        let Some(p) = p.as_object() else {
            continue;
        };
        let Some(k) = p.get("klucz") else {
            continue;
        };
        if !prawda(k) {
            continue;
        }
        let klucz = match k {
            Value::String(s) => s.clone(),
            other => tekst_pythona(other),
        };
        let wart = p.get("wartosc").cloned().unwrap_or(Value::Null);
        out.insert(klucz, wart);
    }
    if out.is_empty() { None } else { Some(Value::Object(out)) }
}

fn ustaw_parametry(proj: &mut Value, cel: &Path, wart: Value) -> Result<(), String> {
    let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
    let zk = obj
        .entry("zKodu".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let zk_map = zk.as_object_mut().ok_or_else(|| "zKodu".to_owned())?;
    let par = zk_map
        .entry("parametry".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let par_map = par.as_object_mut().ok_or_else(|| "parametry".to_owned())?;
    par_map.insert(tekst_sciezki(cel), wart);
    Ok(())
}

fn wstaw_ujecie(
    film: &Path,
    proj: &mut Value,
    clip_idx: usize,
    clip_id: &str,
    plik: &Path,
    od_strony: Option<f64>,
) -> Result<PathBuf, String> {
    let c = proj
        .get("clips")
        .and_then(Value::as_array)
        .and_then(|a| a.get(clip_idx))
        .cloned()
        .ok_or_else(|| "klip".to_owned())?;
    let dl = zaokraglij(float_req(c.get("out"))? - float_req(c.get("in"))?, 3);
    let clip_src = PathBuf::from(str_py(c.get("src")));
    let nowy = crate::media::probe(plik);
    let stary = crate::media::probe(&clip_src);
    if !nowy.get("ok").is_some_and(prawda) || !nowy.get("duration").is_some_and(prawda) {
        return Err(format!("nie mogę odczytać {}", tekst_sciezki(plik)));
    }
    let fps = match float_truthy(stary.get("fps"))? {
        Some(v) => v,
        None => float_truthy(nowy.get("fps"))?.unwrap_or(30.0),
    };
    if fps == 0.0 {
        return Err("float division by zero".to_owned());
    }
    let klatka = 1.0 / fps;
    let jest = float_req(nowy.get("duration"))?;
    if !(dl - klatka / 2.0 <= jest && jest <= dl + 2.0 * klatka + 0.02) {
        return Err(format!(
            "ujęcie {clip_id} trwa {dl:.3} s, a {} {jest:.3} s: zrób plik tej samej długości \
             (render tego zakresu strony: jarvo skrypt projekt popraw-ujecie); inną długość ujęcia ustawiasz \
             w edytorze albo `tnij`/`wytnij`, potem podmiana",
            jarvo_fundament::sciezka::nazwa_path(plik)
        ));
    }
    let rowne = |a: Option<&Value>, b: Option<&Value>| -> bool {
        match (a, b) {
            (Some(x), Some(y)) => py_eq(x, y),
            (None, None) => true,
            _ => false,
        }
    };
    if !rowne(nowy.get("w"), stary.get("w")) || !rowne(nowy.get("h"), stary.get("h")) {
        return Err(format!(
            "{} ma {}×{}, ujęcie {}×{}: ten sam rozmiar kadru (np. ten sam --preset i --rozmiar co pierwszy render)",
            jarvo_fundament::sciezka::nazwa_path(plik),
            str_py(nowy.get("w")),
            str_py(nowy.get("h")),
            str_py(stary.get("w")),
            str_py(stary.get("h"))
        ));
    }
    let kat = sciezki_dir(film);
    fs::create_dir_all(&kat).map_err(|e| e.to_string())?;
    let suffix = sufiks_py(plik).to_lowercase();
    let mut k = 1u64;
    let cel = loop {
        let cel = kat.join(format!("ujecie-{clip_id}-{k}{suffix}"));
        if !cel.exists() {
            break cel;
        }
        k += 1;
    };
    let ff = crate::media::tools().ffmpeg.unwrap_or_else(|| "ffmpeg".to_owned());
    let mut args: Vec<String> = vec![
        ff,
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(plik),
        "-map".to_owned(),
        "0:v:0".to_owned(),
        "-c:v".to_owned(),
        "copy".to_owned(),
        "-an".to_owned(),
    ];
    let cel_suf = sufiks_py(&cel).to_lowercase();
    if matches!(cel_suf.as_str(), ".mp4" | ".mov" | ".m4v") {
        args.push("-movflags".to_owned());
        args.push("+faststart".to_owned());
    }
    args.push(tekst_sciezki(&cel));
    let (code, _out, err) = super::proces::uruchom_capture(&args, None)?;
    if code != 0 {
        let err_tekst = String::from_utf8_lossy(&err);
        let s = py_strip(&err_tekst);
        let k = s.char_indices().rev().nth(299).map_or(s, |(od, _)| &s[od..]);
        return Err(format!("nie umiem skopiować ujęcia: {k}"));
    }
    {
        let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
        let zk = obj
            .entry("zKodu".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let zk_map = zk.as_object_mut().ok_or_else(|| "zKodu".to_owned())?;
        let uj = zk_map
            .entry("ujecia".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let uj_map = uj.as_object_mut().ok_or_else(|| "ujecia".to_owned())?;
        if let Some(od) = od_strony {
            uj_map.insert(tekst_sciezki(&cel), f64_value(zaokraglij(od, 3)));
        }
    }
    {
        let c_mut = proj
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .and_then(|a| a.get_mut(clip_idx))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "klip".to_owned())?;
        c_mut.insert("src".to_owned(), Value::String(tekst_sciezki(&cel)));
        c_mut.insert("in".to_owned(), f64_value(0.0));
        c_mut.insert("out".to_owned(), f64_value(zaokraglij(dl.min(jest), 3)));
    }
    Ok(cel)
}

pub(crate) fn przygotuj(
    film: &Path,
    clip_id: &str,
    strona: &Path,
    home: &Path,
    plugin_dir: &Path,
) -> Result<Przygotowanie, String> {
    let proj = zaladuj_projekt(film)?;
    let idx = klip_po_id(&proj, clip_id)?;
    let (cmd, tmp, od) = {
        let c = proj
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|a| a.get(idx))
            .ok_or_else(|| "klip".to_owned())?;
        let puste = Map::new();
        let zk = match proj.get("zKodu") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "zKodu".to_owned())?,
            _ => &puste,
        };
        let zs = match zk.get("strona") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "strona".to_owned())?,
            _ => &puste,
        };
        if !zs.get("plik").is_some_and(prawda) {
            return Err("podaj --strona anim.html (projekt nie zna strony: zbudowany bez z-kodu --strona)".to_owned());
        }
        let src_str = str_py(c.get("src"));
        let ujecia = match zk.get("ujecia") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "ujecia".to_owned())?,
            _ => &puste,
        };
        if !ujecia.contains_key(&src_str) {
            return Err(format!(
                "klip {clip_id}: jego obraz nie pochodzi ze strony animacji (np. klip dodany w edytorze)"
            ));
        }
        let strona = system::realpath(strona.as_os_str()).unwrap_or_else(|_| strona.to_path_buf());
        if !strona.is_file() {
            return Err(format!("nie ma strony: {}", tekst_sciezki(&strona)));
        }
        let preset = match zs.get("preset") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => "jarvo".to_owned(),
        };
        let opcje = match zs.get("opcje") {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let html = shlex_split(&opcje)?;
        let clip_src = PathBuf::from(&src_str);
        let info = crate::media::probe(&clip_src);
        let fps_val = info
            .get("fps")
            .filter(|v| prawda(v))
            .and_then(float_py)
            .or_else(|| {
                proj.get("canvas")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("fps"))
                    .filter(|v| prawda(v))
                    .and_then(float_py)
            })
            .unwrap_or(30.0);
        let od_strony = match ujecia.get(&src_str) {
            Some(v) => float_py(v).ok_or_else(|| "float()".to_owned())?,
            None => 0.0,
        };
        let c_in = float_req(c.get("in"))?;
        let od = zaokraglij(od_strony + c_in, 4);
        let c_out = float_req(c.get("out"))?;
        let dl = zaokraglij(c_out - c_in + 1.0 / fps_val, 4);
        let kat = sciezki_dir(film);
        fs::create_dir_all(&kat).map_err(|e| e.to_string())?;
        let tmp = kat.join(format!(".render-{clip_id}.mp4"));
        let _ = (home, plugin_dir);
        let mut reszta = vec![
            std::ffi::OsString::from("wideo"),
            std::ffi::OsString::from(tekst_sciezki(&strona)),
            std::ffi::OsString::from("--preset"),
            std::ffi::OsString::from(preset),
            std::ffi::OsString::from("--od"),
            std::ffi::OsString::from(py_g(od)),
            std::ffi::OsString::from("--dlugosc"),
            std::ffi::OsString::from(py_g(dl)),
            std::ffi::OsString::from("--fps"),
            std::ffi::OsString::from(py_g(fps_val)),
            std::ffi::OsString::from("-o"),
            std::ffi::OsString::from(tekst_sciezki(&tmp)),
        ];
        reszta.extend(html.into_iter().map(std::ffi::OsString::from));
        let cmd: Vec<String> = crate::jarvo_bin::skrypt_argv("html_wideo", &reszta)
            .ok_or_else(|| "Brak jarvo skrypt html_wideo (profil Wideografa nie jest zainstalowany)".to_owned())?
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        (cmd, tmp, od)
    };
    Ok(Przygotowanie { cmd, tmp, proj, od })
}

/// Wstawia wyrenderowane ujęcie do projektu takiego, jaki leży na dysku po renderze: render trwa minuty i w tym
/// czasie projekt mógł zmienić edytor. `przed` to projekt, z którego zakresu powstał render.
pub(crate) fn po_renderze(
    film: &Path,
    clip_id: &str,
    strona: &Path,
    tmp: &Path,
    od: f64,
    przed: Value,
) -> Result<(), String> {
    let wynik = (|| {
        let mut proj = zaladuj_projekt(film)?;
        let idx = klip_po_id(&proj, clip_id)?;
        let (stary, nowy) = (&przed["clips"][klip_po_id(&przed, clip_id)?], &proj["clips"][idx]);
        if ["src", "in", "out"].iter().any(|k| !py_eq(&stary[*k], &nowy[*k])) {
            return Err(
                "Ujęcie zmieniło się w edytorze w czasie renderu, więc zostaje bez podmiany. Popraw je jeszcze raz. / \
                 The shot changed in the editor during the render, so it was not replaced. Try again."
                    .to_owned(),
            );
        }
        let cel = wstaw_ujecie(film, &mut proj, idx, clip_id, tmp, Some(od))?;
        Ok((proj, cel))
    })();
    let _ = fs::remove_file(tmp);
    let (mut proj, cel) = wynik?;
    let strona = system::realpath(strona.as_os_str()).unwrap_or_else(|_| strona.to_path_buf());
    if let Some(wart) = wartosci_strony(&strona)
        && prawda(&wart)
    {
        ustaw_parametry(&mut proj, &cel, wart)?;
    }
    let mut resolve = |raw: &str| -> Option<PathBuf> {
        let p = PathBuf::from(raw);
        if p.is_file() {
            Some(match system::realpath(p.as_os_str()) {
                Ok(r) => r,
                Err(_) => p,
            })
        } else {
            None
        }
    };
    if let Err(b) = normalize(&proj, &mut resolve) {
        return Err(format!(
            "projekt po podmianie nie przechodzi walidacji: {}",
            b.komunikat()
        ));
    }
    let p0 = projekt_z_pliku(film);
    {
        let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
        let rev = obj.get("rev").and_then(int_py).unwrap_or(0) + 1;
        obj.insert("rev".to_owned(), Value::from(rev as i64));
        let mut zmienil = Map::new();
        zmienil.insert("kto".to_owned(), Value::String("jarvo-wideo".to_owned()));
        zmienil.insert("kiedy".to_owned(), f64_value(czas_teraz()));
        obj.insert("zmienil".to_owned(), Value::Object(zmienil));
    }
    let tekst = dumps(&proj, false, false, Some(1));
    let plik = project_path(film);
    zapisz_atomowo(&plik, &tekst).map_err(komunikat)?;
    crate::media::ustaw_czas_proby(&plik);
    let p1 = projekt_z_pliku(film);
    if let (Some(p0), Some(p1)) = (p0, p1) {
        let argv = [
            "popraw-ujecie".to_owned(),
            tekst_sciezki(film),
            clip_id.to_owned(),
            "--bez-renderu".to_owned(),
            "--postep".to_owned(),
        ];
        let polecenie = format!(
            "jarvo skrypt projekt {}",
            argv.iter()
                .map(|x| shlex_quote(x.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let zmiana = zmiana_dodaj(
            film,
            &dane_z_json(&p0),
            &dane_z_json(&p1),
            "popraw-ujecie",
            &polecenie,
            "jarvo-wideo",
            &polecenie,
            &mut || Ok(()),
        );
        if zmiana.map_err(komunikat)?.is_some() {
            crate::media::ustaw_czas_proby(&zmiany_path(film));
        }
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn render_ujecia_nie_cofa_zmian_z_edytora() {
        let narzedzia = crate::media::tools();
        let (Some(ffmpeg), Some(_)) = (narzedzia.ffmpeg, narzedzia.ffprobe) else {
            eprintln!("pominięte: brak ffmpeg");
            return;
        };
        let t = tempfile::tempdir().unwrap();
        let film_ffmpeg = |nazwa: &str| {
            let p = t.path().join(nazwa);
            let ok = std::process::Command::new(&ffmpeg)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=s=64x64:r=10:d=2",
                ])
                .arg(&p)
                .status()
                .unwrap();
            assert!(ok.success());
            p
        };
        let (film, ujecie) = (film_ffmpeg("film.mp4"), film_ffmpeg("ujecie.mp4"));
        let zapisz = |teksty: Value, koniec: f64| {
            let projekt = json!({
                "rev": 3,
                "canvas": {"w": 64, "h": 64, "fps": 24},
                "clips": [{"id": "c1", "src": ujecie, "kind": "video", "in": 0, "out": koniec, "speed": 1}],
                "texts": teksty,
            });
            fs::write(project_path(&film), projekt.to_string()).unwrap();
        };
        zapisz(json!([]), 2.0);
        let przed = zaladuj_projekt(&film).unwrap();
        let strona = t.path().join("anim.html");

        // W czasie renderu właściciel dopisuje napis w edytorze.
        zapisz(json!([{"id": "t1", "text": "Nowy napis", "start": 0, "end": 1}]), 2.0);
        po_renderze(&film, "c1", &strona, &film_ffmpeg("render.mp4"), 0.0, przed.clone()).unwrap();
        let proj = zaladuj_projekt(&film).unwrap();
        assert_eq!(proj["texts"][0]["text"], "Nowy napis", "{proj}");
        assert!(str_py(proj["clips"][0].get("src")).contains("ujecie-c1-1"), "{proj}");
        assert_eq!(proj["rev"], 4);

        // Skrócony w tym czasie klip nie dostaje obrazu ze starego zakresu.
        zapisz(json!([]), 1.9);
        let render = film_ffmpeg("render.mp4");
        let blad = po_renderze(&film, "c1", &strona, &render, 0.0, przed).unwrap_err();
        assert!(
            blad.contains("czasie renderu") && blad.contains("during the render"),
            "{blad}"
        );
        assert_eq!(zaladuj_projekt(&film).unwrap()["clips"][0]["out"], 1.9);
        assert!(!render.exists());
    }
}
