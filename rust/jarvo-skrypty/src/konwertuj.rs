//! Natywne wejście skryptu `konwertuj.py` (skill `konwersja-plikow`).
//!
//! Logika formatów, tras, silników, metadanych i pakietów Office/ODF jest w modułach pod `konwertuj/`;
//! tutaj argparse (przez `jarvo_argumenty::parsuj_skrypt`), wyjście JSON i kody wyjścia oryginału.

mod dokumenty;
mod ffmpeg;
mod formaty;
mod graf;
mod metadane;
mod narzedzia;
mod pdf;
mod svg;
mod zip;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json::{dumps, prawdziwa};

use formaty::{
    baza_kroku, cel_sciezka, format_info, format_znany, norm, parse_rozmiar, rdzen, rozmiar_plikow,
    sufiks, wolna_sciezka, ze_sufiksem, Opcje,
};
use narzedzia::{
    as_posix, dolacz, mkdir_p, program, przenies, py_round2, realpath, rodzic, run, sciezka_arg,
    wypisz_stderr, wypisz_stdout, Blad,
};

const OPIS: &str = r#"Konwerter plików Jarva: plik → inny format na serwerze, bez wysyłania gdziekolwiek (wzór: convt, kod własny).

    python3 konwertuj.py <plik…|katalog> --na <format> [-o wynik | --katalog DIR] [--jakosc 1-100]
                         [--rozmiar 1080|720p|50%|1920x1080] [--strony 1-3,5] [--dpi 150] [--polacz] [-r]
    python3 konwertuj.py <plik> --cele          # na co można zamienić ten plik (JSON)
    python3 konwertuj.py <plik…> --metadane     # co plik mówi o człowieku: miejsce GPS, telefon, data, autor, firma (JSON)
    python3 konwertuj.py <plik…|katalog> --usun-metadane [-o wynik | --katalog DIR]   # ten sam plik bez metadanych
    python3 konwertuj.py --formaty              # formaty i silniki dostępne tutaj (JSON)

Silniki (co jest w instalacji, to działa; bez silnika trasa znika): Pillow (zdjęcia, HEIC z iPhone'a, AVIF, PSD,
zdjęcia → PDF), FFmpeg (wideo, audio, GIF, SVG → PNG z librsvg), PDFium przez pypdfium2 (PDF → obrazy stron i tekst),
pikepdf (mniejszy PDF: obrazy zmniejszone do dpi jakości i przeliczone na JPEG), qpdf (łączenie PDF, mniejszy PDF:
obrazy przeliczone na JPEG w jakości --jakosc, gdy wychodzi mniej, bez zmiany liczby pikseli), Ghostscript tylko
tam, gdzie już jest (obraz Jarva: mniejszy PDF), pandoc (Word, ODT, Markdown, HTML, EPUB, RTF), Chromium (HTML → PDF
i SVG → PNG, bez sieci), LibreOffice (Excel, PowerPoint, stare .doc/.xls/.ppt: w obrazie dodatek `office`, natywnie
LibreOffice zainstalowany na tym komputerze).
Trasa: najtańsza przez najwyżej 3 kroki (np. DOCX → HTML → PDF, XLSX → PDF → PNG).
Natywnie (docs/NATYWNIE.md E04, E07, E09): programy z instalacji Jarva pełną ścieżką z PATH procesów Jarva (pandoc,
qpdf, exiftool, ffmpeg; Chromium z CHROME_PATH), na Windows bez okna konsoli. Venv narzędzi floty ma Pillow,
pillow-heif, pypdfium2 i pikepdf; w Pythonie bez Pillow (np. starszy venv) skrypt sam przechodzi do Pythona Hermesa
z instalacji, a gdzie brak pypdfium2 albo pikepdf (Konwerter panelu w Pythonie Hermesa), strony PDF renderuje Python
venvu OCR (JARVO_OCR_PYTHON), a mniejszy PDF robi Python venvu narzędzi
(JARVO_TOOLS_PYTHON), ten sam skrypt z zadaniem JSON na wejściu. Domyślne ścieżki obrazu tylko na Linuksie i macOS.
Wynik obok pliku (albo -o / --katalog); istniejącego pliku nie nadpisuje: nazwa-2.ext.
--rozmiar: 1080 = dłuższy bok najwyżej 1080 px, 720p = krótszy bok 720, 50% = połowa, 1920x1080 = zmieść w polu;
nigdy nie powiększa. --jakosc: zdjęcia (domyślnie 85), film (domyślnie 75), audio (kb/s ≈ 3,2 × jakość),
PDF → PDF (mniejszy plik). Ten sam format z --rozmiar albo --jakosc = zmniejszenie pliku.
--polacz: kilka plików (zdjęcia, PDF, dokumenty) → jeden PDF. --strony: strony PDF do obrazów i tekstu („1-3,5”, „4-”).
Metadane (miejsce GPS, telefon, daty, autor, opisy) nie przechodzą do wyniku zamiany zdjęcia, filmu ani dźwięku;
profil koloru i obrót zostają. --usun-metadane (exiftool, FFmpeg, qpdf): ten sam format bez przekodowania, a wynik
jest sprawdzany (coś zostało = błąd, nie plik); bez -o wynik obok: <nazwa>-bez-metadanych.<ext>. Dokumenty: PDF
(exiftool + qpdf przepisuje plik, więc stare wersje metadanych nie zostają w środku) oraz DOCX, XLSX, PPTX, ODT, ODS,
ODP (właściwości dokumentu: autor, firma, program, szablon, daty, historia zmian, własne pola; treść bez zmian).
Komentarze i śledzone zmiany z nazwiskami to treść: skrypt je wskazuje (`uwagi`), ale nie usuwa.
Wynik: JSON {pliki, trasa, rozmiar_przed, rozmiar_po, sek}; kod 1 = błąd z opisem po polsku.
"#;

const POMOCNICY: &[&str] = &["--pdfium-zadanie", "--pikepdf-zadanie"];

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "konwertuj.py",
        "opis": OPIS,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "pliki",
                    "nargs": "*",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--na"], "na", "str", Value::Null, Some("format wyniku, np. pdf, jpg, mp4, mp3, docx")),
                    akcja_opcji(&["-o"], "wyjscie", "str", Value::Null, Some("plik wyniku (jeden plik albo --polacz)")),
                    akcja_opcji(&["--katalog"], "katalog", "str", Value::Null, Some("katalog wyników (domyślnie obok każdego pliku)")),
                    akcja_opcji(&["--jakosc"], "jakosc", "int", Value::Null, Some("1–100")),
                    akcja_opcji(&["--rozmiar"], "rozmiar", "str", Value::Null, Some("1080 | 720p | 50% | 1920x1080 (nie powiększa)")),
                    akcja_opcji(&["--strony"], "strony", "str", Value::Null, Some("strony PDF do obrazów, np. 1-3,5")),
                    akcja_opcji(&["--dpi"], "dpi", "int", Value::from(150), Some("PDF → obraz i zdjęcia → PDF (domyślnie 150)")),
                    akcja_flaga(&["--polacz"], "polacz", "kilka plików → jeden PDF"),
                    akcja_flaga(&["-r"], "rekursywnie", "katalog z podkatalogami"),
                    akcja_flaga(&["--cele"], "cele", "na co można zamienić plik"),
                    akcja_flaga(&["--formaty"], "formaty", "formaty i silniki dostępne tutaj"),
                    akcja_flaga(&["--metadane"], "metadane", "co plik mówi o człowieku (GPS, telefon, data, autor)"),
                    akcja_flaga(&["--usun-metadane"], "usun_metadane", "ten sam plik bez metadanych (zdjęcia, filmy, dźwięk, PDF, Word, Excel, PowerPoint)")
                ]
            }
        ]
    })
}

fn kolumny_terminala() -> i64 {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80)
}

fn uzycie_tekst() -> String {
    let parts: Vec<&str> = vec![
        "[-h]",
        "[--na NA]",
        "[-o WYJSCIE]",
        "[--katalog KATALOG]",
        "[--jakosc JAKOSC]",
        "[--rozmiar ROZMIAR]",
        "[--strony STRONY]",
        "[--dpi DPI]",
        "[--polacz]",
        "[-r]",
        "[--cele]",
        "[--formaty]",
        "[--metadane]",
        "[--usun-metadane]",
    ];
    let pos: Vec<&str> = vec!["[pliki ...]"];
    let prefiks = "usage: ";
    let prog = "konwertuj.py";
    let text_width = kolumny_terminala() - 2;
    let pelne = format!("{prog} {}", parts.join(" "));
    if (prefiks.len() + pelne.len()) as i64 <= text_width {
        return format!("{prefiks}{pelne}\n");
    }
    let indent = " ".repeat(prefiks.len() + prog.len() + 1);
    let get_lines = |lista: &[&str], indent: &str, prefix: Option<&str>| -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut line: Vec<String> = Vec::new();
        let indent_length = indent.chars().count() as i64;
        let mut line_len = match prefix {
            Some(p) => p.chars().count() as i64 - 1,
            None => indent_length - 1,
        };
        for part in lista {
            let part_len = part.chars().count() as i64;
            if line_len + 1 + part_len > text_width && !line.is_empty() {
                lines.push(format!("{indent}{}", line.join(" ")));
                line.clear();
                line_len = indent_length - 1;
            }
            line.push((*part).to_owned());
            line_len += part_len + 1;
        }
        if !line.is_empty() {
            lines.push(format!("{indent}{}", line.join(" ")));
        }
        if prefix.is_some()
            && let Some(pierwsza) = lines.first_mut()
        {
            *pierwsza = pierwsza.chars().skip(indent_length as usize).collect();
        }
        lines
    };
    let mut wszystkie: Vec<&str> = vec![prog];
    wszystkie.extend(parts.iter().copied());
    let mut linie = get_lines(&wszystkie, &indent, Some(prefiks));
    linie.extend(get_lines(&pos, &indent, None));
    format!("{prefiks}{}\n", linie.join("\n"))
}

fn blad_argumentow(tekst: &str) -> i32 {
    wypisz_stderr(&format!(
        "{}konwertuj.py: error: {tekst}\n",
        uzycie_tekst()
    ));
    2
}

fn pole_str(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn pole_bool(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn pole_int(pola: &Map<String, Value>, klucz: &str) -> Option<i64> {
    pola.get(klucz).and_then(Value::as_i64)
}

fn niepusty(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(|x| !x.is_empty())
}

fn dump(v: &Value) {
    wypisz_stdout(&format!("{}\n", dumps(v, false, false, Some(1))));
}

fn main_zadanie(flaga: &str) -> i32 {
    let mut tekst = String::new();
    let _ = std::io::stdin().read_to_string(&mut tekst);
    let silnik = if flaga == "--pdfium-zadanie" {
        "PDFium"
    } else {
        "pikepdf"
    };
    let wynik = match serde_json::from_str::<Value>(&tekst) {
        Ok(z) => {
            if flaga == "--pdfium-zadanie" {
                pdf::wykonaj_pdfium(&z)
            } else {
                pdf::wykonaj_pikepdf(&z)
            }
        }
        Err(e) => {
            let mut m = Map::new();
            m.insert(
                "blad".to_owned(),
                Value::String(format!("{silnik}: JSONDecodeError: {e}")),
            );
            Value::Object(m)
        }
    };
    wypisz_stdout(&format!("{}\n", dumps(&wynik, false, false, None)));
    if wynik
        .get("blad")
        .is_some_and(prawdziwa)
    {
        1
    } else {
        0
    }
}

fn pliki_z_pola(pola: &Map<String, Value>) -> Vec<String> {
    pola.get("pliki")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn czy_format_znany(fmt: &str) -> bool {
    format_znany(&norm(fmt))
}

fn sklad_sciezki(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

fn zbierz_rekurencyjnie(kat: &Path, out: &mut Vec<PathBuf>) {
    let Ok(wpisy) = fs::read_dir(kat) else {
        return;
    };
    let mut lista: Vec<PathBuf> = wpisy
        .flatten()
        .map(|w| {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            dolacz(kat, &nazwa)
        })
        .collect();
    lista.sort_by_key(|p| sklad_sciezki(p));
    for p in lista {
        let sym = fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false);
        if p.is_dir() {
            if !sym {
                zbierz_rekurencyjnie(&p, out);
            }
        } else if p.is_file()
            && czy_format_znany(&sufiks(&p))
            && !formaty::nazwa_pliku(&p).starts_with('.')
        {
            out.push(p);
        }
    }
}

fn pliki(wejscia: &[String], rekursywnie: bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for w in wejscia {
        let p = sciezka_arg(w);
        if p.is_dir() {
            let mut zebrane: Vec<PathBuf> = Vec::new();
            if rekursywnie {
                zbierz_rekurencyjnie(&p, &mut zebrane);
            } else if let Ok(wpisy) = fs::read_dir(&p) {
                for wpis in wpisy.flatten() {
                    let nazwa = wpis.file_name().to_string_lossy().into_owned();
                    let x = dolacz(&p, &nazwa);
                    if x.is_file()
                        && czy_format_znany(&sufiks(&x))
                        && !formaty::nazwa_pliku(&x).starts_with('.')
                    {
                        zebrane.push(x);
                    }
                }
            }
            zebrane.sort_by_key(|p| sklad_sciezki(p));
            out.extend(zebrane);
        } else {
            out.push(p);
        }
    }
    out
}

fn konwertuj(
    src: &Path,
    na: &str,
    dst: Option<&Path>,
    katalog: Option<&Path>,
    opt: Option<&Opcje>,
) -> Result<Map<String, Value>, Blad> {
    let t0 = Instant::now();
    let src = jarvo_fundament::system::pathlib(src.as_os_str());
    if !src.is_file() {
        return Err(Blad(format!("Nie ma pliku: {}", src.to_string_lossy())));
    }
    let mut opt = opt.cloned().unwrap_or_else(Opcje::domyslne);
    if opt.zasoby.is_none() {
        opt.zasoby = Some(rodzic(&src));
    }
    let z = formaty::format_pliku(&src)?;
    let na = norm(na);
    if !format_znany(&na) {
        return Err(Blad(format!(
            "Nie znam formatu „{na}”. Formaty: python3 konwertuj.py --formaty"
        )));
    }
    parse_rozmiar(opt.rozmiar.as_deref())?;
    let kroki = graf::trasa(&z, &na, Some(&opt));
    let Some(kroki) = kroki else {
        if z == na {
            let nazwa = format_info(&na).map_or(na.as_str(), |(_, n, _)| n);
            return Err(Blad(format!(
                "Plik już jest w formacie {nazwa}. Żeby go zmniejszyć, podaj --rozmiar albo --jakosc."
            )));
        }
        let z_nazwa = format_info(&z).map_or(z.as_str(), |(_, n, _)| n);
        let na_nazwa = format_info(&na).map_or(na.as_str(), |(_, n, _)| n);
        return Err(Blad(format!(
            "Nie umiem zamienić {z_nazwa} na {na_nazwa}.{}",
            graf::podpowiedz(&z, &na)
        )));
    };
    let out = cel_sciezka(&src, &na, dst, katalog)?;
    if realpath(&out) == realpath(&src) {
        return Err(Blad(
            "Wynik nadpisałby plik źródłowy: podaj inną nazwę (-o).".to_owned(),
        ));
    }
    mkdir_p(&rodzic(&out))?;
    let tmpdir = narzedzia::TempDir::nowy("konwertuj-")
        .map_err(|e| Blad(format!("nie utworzę katalogu tymczasowego: {e}")))?;
    let tmp = tmpdir.sciezka().to_path_buf();
    let mut biezace: Vec<PathBuf> = vec![src.clone()];
    for (i, (a, b, sil)) in kroki.iter().enumerate() {
        let mut nastepne: Vec<PathBuf> = Vec::new();
        for (nr, plik) in biezace.iter().enumerate() {
            let baza = if i == 0 {
                rdzen(&out)
            } else {
                baza_kroku(plik)
            };
            let cel = dolacz(&tmp, &format!("krok{i}-{nr}-{baza}.{b}"));
            nastepne.extend(graf::zamien(sil, plik, &cel, a, b, &opt, &tmp)?);
        }
        biezace = nastepne;
    }
    let mut wyniki: Vec<PathBuf> = Vec::new();
    for p in &biezace {
        let q = if biezace.len() == 1 {
            out.clone()
        } else {
            let nazwa = format!("{}{}", baza_kroku(p), sufiks(&out));
            let kandydat = formaty::z_nazwa(&out, &nazwa)?;
            wolna_sciezka(&kandydat)
        };
        przenies(p, &q)?;
        wyniki.push(q);
    }
    drop(tmpdir);
    if format_info(&z).is_some_and(|(g, _, _)| matches!(g, "obraz" | "wideo" | "audio")) {
        metadane::dopilnuj(&wyniki)?;
    }
    let przed = fs::metadata(&src).map_or(0, |m| m.len() as i64);
    let po = rozmiar_plikow(&wyniki);
    let sek = py_round2(t0.elapsed().as_secs_f64());
    let trasa_lista: Vec<Value> = kroki
        .iter()
        .map(|(a, b, s)| Value::String(format!("{a}→{b} ({s})")))
        .collect();
    let pliki_lista: Vec<Value> = wyniki
        .iter()
        .map(|p| Value::String(as_posix(p)))
        .collect();
    let mut wynik = Map::new();
    wynik.insert("wejscie".to_owned(), Value::String(as_posix(&src)));
    wynik.insert("na".to_owned(), Value::String(na.clone()));
    wynik.insert("trasa".to_owned(), Value::Array(trasa_lista));
    wynik.insert("pliki".to_owned(), Value::Array(pliki_lista));
    wynik.insert("rozmiar_przed".to_owned(), Value::from(przed));
    wynik.insert("rozmiar_po".to_owned(), Value::from(po));
    wynik.insert("sek".to_owned(), Value::from(sek));
    if z == na && po >= przed {
        wynik.insert(
            "uwaga".to_owned(),
            Value::String("wynik nie jest mniejszy od oryginału: zostaw oryginał".to_owned()),
        );
    }
    Ok(wynik)
}

fn polacz(
    srcs: &[PathBuf],
    dst: &Path,
    opt: Option<&Opcje>,
) -> Result<Map<String, Value>, Blad> {
    let t0 = Instant::now();
    let opt = opt.cloned().unwrap_or_else(Opcje::domyslne);
    let srcs: Vec<PathBuf> = srcs
        .iter()
        .map(|p| jarvo_fundament::system::pathlib(p.as_os_str()))
        .collect();
    if srcs.len() < 2 {
        return Err(Blad("Do łączenia potrzeba co najmniej dwóch plików.".to_owned()));
    }
    for s in &srcs {
        if !s.is_file() {
            return Err(Blad(format!("Nie ma pliku: {}", s.to_string_lossy())));
        }
    }
    let dst = wolna_sciezka(&ze_sufiksem(dst, ".pdf")?);
    mkdir_p(&rodzic(&dst))?;
    let mut formaty_lista = Vec::new();
    for s in &srcs {
        formaty_lista.push(formaty::format_pliku(s)?);
    }
    let wszystkie_obraz = formaty_lista
        .iter()
        .all(|f| graf::pillow_otwiera(f))
        && graf::silnik_pillow_dostepny();
    if wszystkie_obraz {
        graf::obrazy_do_pdf(&srcs, &dst, &opt)?;
    } else {
        if program("qpdf").is_none() {
            return Err(Blad(
                "Łączenie PDF wymaga qpdf (jest w instalacji Jarva).".to_owned(),
            ));
        }
        let tmpdir = narzedzia::TempDir::nowy("polacz-")
            .map_err(|e| Blad(format!("nie utworzę katalogu tymczasowego: {e}")))?;
        let tmp = tmpdir.sciezka().to_path_buf();
        let mut czesci: Vec<PathBuf> = Vec::new();
        for (i, (s, f)) in srcs.iter().zip(formaty_lista.iter()).enumerate() {
            if f == "pdf" {
                czesci.push(s.clone());
                continue;
            }
            let cel = dolacz(&tmp, &format!("{i:03}.pdf"));
            let o = Opcje {
                jakosc: None,
                rozmiar: None,
                strony: None,
                dpi: opt.dpi,
                zasoby: Some(rodzic(s)),
            };
            let r = konwertuj(s, "pdf", Some(&cel), None, Some(&o))?;
            if let Some(lista) = r.get("pliki").and_then(Value::as_array) {
                for p in lista {
                    if let Some(tekst) = p.as_str() {
                        czesci.push(PathBuf::from(tekst));
                    }
                }
            }
        }
        let mut cmd: Vec<String> = vec![
            "qpdf".to_owned(),
            "--empty".to_owned(),
            "--pages".to_owned(),
        ];
        for c in &czesci {
            cmd.push(narzedzia::abspath(c).to_string_lossy().into_owned());
        }
        cmd.push("--".to_owned());
        cmd.push(narzedzia::abspath(&dst).to_string_lossy().into_owned());
        run(&cmd, "qpdf", 600, None, &[0, 3], None)?;
        drop(tmpdir);
    }
    let sek = py_round2(t0.elapsed().as_secs_f64());
    let wejscie: Vec<Value> = srcs
        .iter()
        .map(|s| Value::String(as_posix(s)))
        .collect();
    let mut wynik = Map::new();
    wynik.insert("wejscie".to_owned(), Value::Array(wejscie));
    wynik.insert("na".to_owned(), Value::String("pdf".to_owned()));
    wynik.insert(
        "trasa".to_owned(),
        Value::Array(vec![Value::String("połączenie w jeden PDF".to_owned())]),
    );
    wynik.insert(
        "pliki".to_owned(),
        Value::Array(vec![Value::String(as_posix(&dst))]),
    );
    wynik.insert("rozmiar_przed".to_owned(), Value::from(rozmiar_plikow(&srcs)));
    wynik.insert(
        "rozmiar_po".to_owned(),
        Value::from(rozmiar_plikow(std::slice::from_ref(&dst))),
    );
    wynik.insert("sek".to_owned(), Value::from(sek));
    Ok(wynik)
}

fn glowny(argv: &[String]) -> Result<i32, Blad> {
    let schemat = schemat_argumentow();
    let pola = match parsuj_skrypt(&schemat, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(Blad(blad.to_string())),
    };
    if pole_bool(&pola, "formaty") {
        dump(&graf::formaty());
        return Ok(0);
    }
    let jakosc = pole_int(&pola, "jakosc");
    if let Some(j) = jakosc
        && !(1..=100).contains(&j)
    {
        return Err(Blad("--jakosc od 1 do 100".to_owned()));
    }
    let wejscia = pliki_z_pola(&pola);
    let rekursywnie = pole_bool(&pola, "rekursywnie");
    let pliki = pliki(&wejscia, rekursywnie);
    if pliki.is_empty() {
        return Ok(blad_argumentow("podaj plik (albo --formaty)"));
    }
    if pole_bool(&pola, "cele") {
        let f = formaty::format_pliku(&pliki[0])?;
        let cele = graf::cele(&f)?;
        let mut wynik = Map::new();
        wynik.insert("plik".to_owned(), Value::String(as_posix(&pliki[0])));
        wynik.insert("format".to_owned(), Value::String(f));
        wynik.insert("cele".to_owned(), Value::Array(cele));
        dump(&Value::Object(wynik));
        return Ok(0);
    }
    if pole_bool(&pola, "metadane") {
        let mut lista = Vec::new();
        for p in &pliki {
            lista.push(Value::Object(metadane::metadane(p)?));
        }
        if lista.len() == 1 {
            dump(&lista.remove(0));
        } else {
            dump(&Value::Array(lista));
        }
        return Ok(0);
    }
    let na = pole_str(&pola, "na");
    let wyjscie = pole_str(&pola, "wyjscie");
    let katalog = pole_str(&pola, "katalog");
    let usun_metadane = pole_bool(&pola, "usun_metadane");
    let polacz_flaga = pole_bool(&pola, "polacz");
    if usun_metadane && (niepusty(&na) || polacz_flaga) {
        return Err(Blad(
            "--usun-metadane zostawia format: bez --na i --polacz (zamiana na inny format też je usuwa)."
                .to_owned(),
        ));
    }
    if !niepusty(&na) && !polacz_flaga && !usun_metadane {
        return Ok(blad_argumentow(
            "podaj --na <format> (albo --cele, --polacz, --metadane, --usun-metadane)",
        ));
    }
    let opt = Opcje {
        jakosc,
        rozmiar: pole_str(&pola, "rozmiar"),
        strony: pole_str(&pola, "strony"),
        dpi: pole_int(&pola, "dpi").unwrap_or(150),
        zasoby: None,
    };
    if polacz_flaga {
        let dst = if niepusty(&wyjscie) {
            sciezka_arg(wyjscie.as_deref().unwrap_or(""))
        } else {
            let kat = if niepusty(&katalog) {
                sciezka_arg(katalog.as_deref().unwrap_or(""))
            } else {
                rodzic(&pliki[0])
            };
            let nazwa = format!("{}-razem.pdf", rdzen(&pliki[0]));
            wolna_sciezka(&dolacz(&kat, &nazwa))
        };
        let wynik = polacz(&pliki, &dst, Some(&opt))?;
        dump(&Value::Object(wynik));
        return Ok(0);
    }
    if niepusty(&wyjscie) && pliki.len() > 1 {
        return Err(Blad(
            "-o tylko dla jednego pliku; dla wielu użyj --katalog.".to_owned(),
        ));
    }
    let mut wyniki: Vec<Map<String, Value>> = Vec::new();
    let mut bledy: Vec<Value> = Vec::new();
    for p in &pliki {
        let dst = if niepusty(&wyjscie) {
            Some(sciezka_arg(wyjscie.as_deref().unwrap_or("")))
        } else {
            None
        };
        let kat = if niepusty(&katalog) {
            Some(sciezka_arg(katalog.as_deref().unwrap_or("")))
        } else {
            None
        };
        let rezultat = if usun_metadane {
            metadane::usun_metadane(p, dst.as_deref(), kat.as_deref())
        } else {
            let mut o = opt.clone();
            o.zasoby = None;
            konwertuj(p, na.as_deref().unwrap_or(""), dst.as_deref(), kat.as_deref(), Some(&o))
        };
        match rezultat {
            Ok(r) => wyniki.push(r),
            Err(e) => {
                if pliki.len() == 1 {
                    return Err(e);
                }
                let mut b = Map::new();
                b.insert("plik".to_owned(), Value::String(as_posix(p)));
                b.insert("blad".to_owned(), Value::String(e.0));
                bledy.push(Value::Object(b));
            }
        }
    }
    let byly_wyniki = !wyniki.is_empty();
    if pliki.len() == 1 {
        dump(&Value::Object(wyniki.remove(0)));
    } else {
        let mut wynik = Map::new();
        wynik.insert(
            "wyniki".to_owned(),
            Value::Array(wyniki.into_iter().map(Value::Object).collect()),
        );
        wynik.insert("bledy".to_owned(), Value::Array(bledy.clone()));
        dump(&Value::Object(wynik));
    }
    Ok(if !bledy.is_empty() && !byly_wyniki { 1 } else { 0 })
}

/// Uruchamia `konwertuj.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if let Some(pierwszy) = argv.first()
        && POMOCNICY.contains(&pierwszy.as_str())
    {
        return main_zadanie(pierwszy);
    }
    match glowny(argv) {
        Ok(kod) => kod,
        Err(e) => {
            wypisz_stderr(&format!("✗ {e}\n"));
            1
        }
    }
}
