//! Zadania koloru edytora filmu (pomiar klipu, auto, dopasowanie ujęć, nauka looku) na obliczeniach
//! `jarvo skrypt kolor` z `jarvo_wideo::kolor_math`: klatki czyta ffmpeg, reszta liczy się natywnie.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use jarvo_fundament::json::{dumps, prawdziwa};
use jarvo_fundament::sciezka::nazwa_path;
use jarvo_fundament::system;
use jarvo_fundament::wspolne::Klatka;
use jarvo_wideo::bledy::BladSkryptu;
use jarvo_wideo::edytor::Kontekst;
use jarvo_wideo::kolor_math::{self, BOK, Info, KLATEK, Pomiar, Twarze};
use jarvo_wideo::tor::kolor_norm;
use serde_json::{Map, Value};

use super::{Stan, tor};

const ZLY_GRADE: &str = "zły grade koloru";

fn f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Klatki klipu równo z zakresu `od..do`. Rozmiar i czas daje pamięć `ffprobe` panelu.
fn klatki(stan: &Stan, src: &Path, od: Option<f64>, do_: Option<f64>) -> Result<Vec<Klatka>, String> {
    let v = std::fs::metadata(src)
        .map(|_| crate::media::probe(src))
        .map_err(|_| "nie można odczytać pliku".to_owned())?;
    let info = Info {
        duration: v.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
        w: super::int_z_value(v.get("w")),
        h: super::int_z_value(v.get("h")),
        // panel mierzy klatki HDR bez przeliczenia na SDR
        sdr: String::new(),
    };
    if info.w <= 0 || info.h <= 0 {
        return Err("brak obrazu".to_owned());
    }
    let ts = kolor_math::chwile(&info, od, do_, KLATEK as i64);
    kolor_math::klatki_info(&stan.kolor(), src, &info, &ts, BOK, None).map_err(|e| match e {
        BladSkryptu::SystemExit(tekst) => tekst,
        _ => "ffmpeg: błąd".to_owned(),
    })
}

fn klip_src(klip: &Value) -> Result<PathBuf, String> {
    let s = klip
        .get("src")
        .and_then(Value::as_str)
        .ok_or_else(|| "brak src klipu".to_owned())?;
    Ok(system::pathlib(OsStr::new(s)))
}

type Zmierzone = (Vec<Klatka>, Option<Twarze>, Option<String>);

fn zmierz(stan: &Stan, klip: &Value) -> Result<Zmierzone, String> {
    let czas = |k: &str| klip.get(k).and_then(Value::as_f64);
    let fr = klatki(stan, &klip_src(klip)?, czas("od"), czas("do"))?;
    let (tw, uw) = kolor_math::twarze_z_uwaga(&fr, true);
    // odpowiedź panelu podaje typ błędu bez modułu Pythona (`URLError`)
    Ok((fr, tw, uw.map(|u| u.replacen("(urllib.error.", "(", 1))))
}

fn pomiar_po(ctx: &Kontekst, fr: &[Klatka], grade: Option<&Value>, tw: Option<&Twarze>) -> Result<Pomiar, String> {
    let grade = grade.unwrap_or(&Value::Null);
    tor::sprawdz_look(grade, ctx).map_err(|()| ZLY_GRADE.to_owned())?;
    kolor_math::pomiar_po(fr, grade, tw, ctx)
}

fn zaokragl_3(x: f64) -> f64 {
    format!("{x:.3}").parse::<f64>().unwrap_or(x)
}

fn klip_zaokraglony(klip: &Value) -> Value {
    let mut m = klip.as_object().cloned().unwrap_or_default();
    for k in ["od", "do"] {
        if let Some(x) = m.get(k).and_then(Value::as_f64) {
            m.insert(k.to_owned(), f64_value(zaokragl_3(x)));
        }
    }
    Value::Object(m)
}

pub(super) fn wykonaj_zadanie(stan: &Stan, zad: &Value) -> Result<Value, String> {
    let ctx = stan.kolor();
    let mut wynik = Map::new();
    wynik.insert("progi".to_owned(), kolor_math::progi());
    let rodzaj = zad.get("rodzaj").and_then(Value::as_str).unwrap_or("");
    if rodzaj == "pomiar" {
        let klip = zad.get("klip").ok_or_else(|| "brak klipu".to_owned())?;
        let (fr, tw, uw) = zmierz(stan, klip)?;
        let przed = kolor_math::pomiar(&fr, tw.as_ref())?;
        let po = pomiar_po(&ctx, &fr, klip.get("grade"), tw.as_ref())?;
        wynik.insert("przed".to_owned(), przed.to_value());
        wynik.insert("po".to_owned(), po.to_value());
        wynik.insert("skora_uwaga".to_owned(), uw.map_or(Value::Null, Value::String));
        if let Some(sas) = zad.get("sasiad")
            && prawdziwa(sas)
        {
            let (fs, tws, _) = zmierz(stan, sas)?;
            let ms = pomiar_po(&ctx, &fs, sas.get("grade"), tws.as_ref())?;
            wynik.insert("sasiad".to_owned(), ms.to_value());
        }
    } else {
        let wzor_klip = zad.get("wzor").ok_or_else(|| "brak wzorca".to_owned())?;
        let (fr, tw, _) = zmierz(stan, wzor_klip)?;
        let wzor = pomiar_po(&ctx, &fr, wzor_klip.get("grade"), tw.as_ref())?;
        wynik.insert("wzor".to_owned(), wzor.to_value());
        let sila = zad.get("sila").and_then(Value::as_f64).unwrap_or(0.7);
        let mut ujecia = Vec::new();
        if let Some(Value::Array(lista)) = zad.get("ujecia") {
            for u in lista {
                let id = u.get("id").cloned().unwrap_or_else(|| Value::String(String::new()));
                let (fu, tu, _) = zmierz(stan, u)?;
                let grade = u.get("grade").unwrap_or(&Value::Null);
                tor::sprawdz_look(grade, &ctx).map_err(|()| ZLY_GRADE.to_owned())?;
                let baza = kolor_norm(grade).unwrap_or_default();
                let dop = kolor_math::dopasuj(&wzor, &fu, tu.as_ref(), &baza, sila, &ctx)?;
                let mut wpis = Map::new();
                wpis.insert("id".to_owned(), id);
                wpis.extend(dop.to_map());
                ujecia.push(Value::Object(wpis));
            }
        }
        wynik.insert("ujecia".to_owned(), Value::Array(ujecia));
    }
    Ok(Value::Object(wynik))
}

pub(super) fn auto_klip(stan: &Stan, klip: &Value, baza: &Map<String, Value>) -> Result<Value, String> {
    let klip = klip_zaokraglony(klip);
    let ctx = stan.kolor();
    let (fr, tw, uw) = zmierz(stan, &klip)?;
    tor::sprawdz_look(&Value::Object(baza.clone()), &ctx).map_err(|()| ZLY_GRADE.to_owned())?;
    let w = kolor_math::auto(&fr, tw.as_ref(), baza, &ctx)?;
    let color = kolor_norm(&Value::Object(w.grade)).map_or(Value::Null, Value::Object);
    let mut out = Map::new();
    out.insert("color".to_owned(), color);
    out.insert("przed".to_owned(), w.przed.to_value());
    out.insert("po".to_owned(), w.po.to_value());
    out.insert("kroki".to_owned(), Value::Array(w.kroki));
    out.insert("skora_uwaga".to_owned(), uw.map_or(Value::Null, Value::String));
    out.insert("droga".to_owned(), Value::String("jarvo skrypt kolor".to_owned()));
    Ok(Value::Object(out))
}

pub(super) fn naucz_klip(stan: &Stan, klip: &Value, kat: &Path, nazwa: &str) -> Result<(), String> {
    let src = klip_src(klip)?;
    let czas = |k: &str| klip.get(k).and_then(Value::as_f64).map(zaokragl_3);
    let g = kolor_math::naucz_przepis(&klatki(stan, &src, czas("od"), czas("do"))?, None)?;
    let mut rec = Map::new();
    rec.insert(
        "do_czego".to_owned(),
        Value::String(format!("nauczony z {}", nazwa_path(&src))),
    );
    rec.insert("grade".to_owned(), Value::Object(g));
    let tekst = dumps(&Value::Object(rec), false, false, Some(1));
    let plik = kat.join(format!("{nazwa}.json"));
    std::fs::write(&plik, tekst.as_bytes()).map_err(|e| e.to_string())?;
    kolor_math::wypiecz_looki(kat, &stan.kolor()).map_err(|e| match e {
        BladSkryptu::Traceback { typ, .. } if typ == "json.decoder.JSONDecodeError" => "zły JSON looku".to_owned(),
        BladSkryptu::Traceback { typ, tekst } if typ == "AttributeError" && tekst.ends_with("'get'") => {
            "look to nie obiekt".to_owned()
        }
        BladSkryptu::Traceback { typ, .. } if typ == "AttributeError" => "grade to nie obiekt".to_owned(),
        BladSkryptu::Traceback { tekst, .. } | BladSkryptu::SystemExit(tekst) => tekst,
        BladSkryptu::SystemExitKod(_) | BladSkryptu::Lancuch(_) => "zły look".to_owned(),
    })?;
    Ok(())
}

#[cfg(test)]
mod testy {
    #[test]
    fn opis_kodu_http_jak_w_axum() {
        for kod in 100..600 {
            let axum = axum::http::StatusCode::from_u16(kod).unwrap().canonical_reason();
            assert_eq!(jarvo_wideo::maska::powod_http(kod), axum.unwrap_or("???"), "{kod}");
        }
    }
}
