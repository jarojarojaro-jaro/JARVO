//! `voxel.py`: Voxel ASCII (silnikjava, MIT) — gotowe sceny, podgląd, arkusz, film z projektu edytora.
//! Pipeline renderu 3D (numpy/scipy/Pillow) zostaje w silniku (`run.py`); ten skrypt go woła jak oryginał.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use serde_json::{Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json as fjson;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor::py_g;
use crate::narzedzia as nz;

static SCHEMAT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/voxel.json")).expect("schemat voxel.json")
});

const KROJ_SILNIKA: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf";
const WATKI: i64 = 2;
const JEDEN_WATEK: [(&str, &str); 4] = [
    ("OMP_NUM_THREADS", "1"),
    ("OPENBLAS_NUM_THREADS", "1"),
    ("MKL_NUM_THREADS", "1"),
    ("NUMEXPR_NUM_THREADS", "1"),
];
const START: &str = "import runpy, sys; sys.path.insert(0, sys.argv[1]); import voxlib.look as L; L.FONT = sys.argv[2]; sys.argv = [sys.argv[1] + '/run.py', *sys.argv[3:]]; runpy.run_path(sys.argv[0], run_name='__main__')";

fn tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn kroj() -> Option<String> {
    let mut kandydaci: Vec<PathBuf> = vec![PathBuf::from(KROJ_SILNIKA)];
    if let Some(dejavu) = std::env::var_os("JARVO_FONTY_DEJAVU").filter(|v| !v.is_empty()) {
        kandydaci.insert(1, PathBuf::from(dejavu).join("DejaVuSansMono-Bold.ttf"));
    }
    for d in ["/usr/share/fonts/TTF", "/usr/share/fonts/dejavu"] {
        kandydaci.push(PathBuf::from(d).join("DejaVuSansMono-Bold.ttf"));
    }
    kandydaci
        .into_iter()
        .find(|k| k.is_file())
        .map(|k| k.to_string_lossy().into_owned())
}

fn stem(tekst: &str) -> String {
    let p = Path::new(tekst);
    match p.file_stem() {
        Some(s) => s.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

fn wyglad_docstringu(tekst: &str) -> String {
    let bez = tekst.trim_start();
    if !bez.starts_with("\"\"\"") {
        return String::new();
    }
    let czesci: Vec<&str> = bez.split("\"\"\"").collect();
    if czesci.len() < 2 {
        return String::new();
    }
    let srodek = czesci[1].trim();
    srodek.lines().next().unwrap_or("").to_owned()
}

/// Klucze słownikowe `VARIANTS = {...}` z poziomu modułu (jak `ast.parse` w oryginale).
fn warianty_z_tekstu(tekst: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bajty = tekst.as_bytes();
    let mut od = 0usize;
    while od < bajty.len() {
        let koniec = tekst[od..].find('\n').map(|i| od + i).unwrap_or(bajty.len());
        let linia = &tekst[od..koniec];
        if linia.starts_with("VARIANTS") {
            let mut i = od + "VARIANTS".len();
            while i < bajty.len() && (bajty[i] as char).is_whitespace() {
                i += 1;
            }
            if i < bajty.len() && bajty[i] == b'=' {
                i += 1;
                while i < bajty.len() && (bajty[i] as char).is_whitespace() {
                    i += 1;
                }
                if i < bajty.len() && bajty[i] == b'{' {
                    let mut gleb = 0i32;
                    while i < bajty.len() {
                        let c = bajty[i] as char;
                        if c == '"' || c == '\'' {
                            let cudz = bajty[i];
                            let pocz = i + 1;
                            let mut j = pocz;
                            while j < bajty.len() {
                                if bajty[j] == b'\\' {
                                    j += 2;
                                    continue;
                                }
                                if bajty[j] == cudz {
                                    break;
                                }
                                j += 1;
                            }
                            if j >= bajty.len() {
                                break;
                            }
                            if gleb == 1 {
                                let po_trim = tekst[j + 1..].trim_start();
                                if po_trim.starts_with(':') {
                                    out.push(unescape_klucza(&tekst[pocz..j]));
                                    i = j + 1;
                                    continue;
                                }
                            }
                            i = j + 1;
                            continue;
                        }
                        match c {
                            '{' | '[' | '(' => gleb += 1,
                            '}' | ']' | ')' => {
                                gleb -= 1;
                                if gleb == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                    break;
                }
            }
        }
        od = koniec + 1;
    }
    out
}

fn unescape_klucza(s: &str) -> String {
    s.replace("\\\\", "\\").replace("\\'", "'").replace("\\\"", "\"")
}

fn sceny(voxel: &Path) -> Result<Vec<Value>, BladSkryptu> {
    let katalog = voxel.join("scenes");
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&katalog) {
        for wpis in rd.flatten() {
            let p = wpis.path();
            if p.extension().and_then(|e| e.to_str()) == Some("py") && p.is_file() {
                pliki.push(p);
            }
        }
    }
    pliki.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    let mut out = Vec::new();
    for p in pliki {
        let tekst = fs::read_to_string(&p).map_err(|e| BladSkryptu::from(jarvo_rdzen::Blad::systemu(e, &p)))?;
        let warianty = warianty_z_tekstu(&tekst);
        let opis = wyglad_docstringu(&tekst);
        let mut mapa = Map::new();
        mapa.insert(
            "scena".to_owned(),
            Value::String(p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
        );
        mapa.insert(
            "warianty".to_owned(),
            Value::Array(warianty.into_iter().map(Value::String).collect()),
        );
        mapa.insert("opis".to_owned(), Value::String(opis));
        out.push(Value::Object(mapa));
    }
    Ok(out)
}

fn polecenie(voxel: &Path, scena: &str, argv: &[String], font: Option<&str>) -> Result<Vec<String>, BladSkryptu> {
    let venv = nz::py();
    let python = if Path::new(&venv).exists() {
        venv
    } else {
        nz::sys_executable()
    };
    let mut cmd = Vec::new();
    if let Some(f) = font.filter(|f| *f != KROJ_SILNIKA) {
        cmd.push(python);
        cmd.push("-c".to_owned());
        cmd.push(START.to_owned());
        cmd.push(voxel.to_string_lossy().into_owned());
        cmd.push(f.to_owned());
        cmd.push(scena.to_owned());
        cmd.extend(argv.iter().cloned());
    } else {
        cmd.push(python);
        cmd.push(voxel.join("run.py").to_string_lossy().into_owned());
        cmd.push(scena.to_owned());
        cmd.extend(argv.iter().cloned());
    }
    Ok(cmd)
}

fn uruchom_polecenie(cmd: &[String]) -> i32 {
    let ostatnie: Vec<&str> = cmd.iter().rev().take(6).rev().map(String::as_str).collect();
    eprintln!("▶ {}", ostatnie.join(" "));
    let mut proces = Command::new(&cmd[0]);
    proces.args(&cmd[1..]);
    for (k, v) in JEDEN_WATEK {
        proces.env(k, v);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: nice(15) tylko obniża priorytet procesu potomnego przed exec.
        unsafe {
            proces.pre_exec(|| {
                libc::nice(15);
                Ok(())
            });
        }
    }
    match proces.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn katalog_wyniku(pola: &Map<String, Value>) -> (String, String, Option<String>) {
    let scena = tekst(pola, "scena").unwrap_or_default();
    let wariant = tekst(pola, "wariant");
    let tag = format!(
        "{}{}",
        stem(&scena),
        wariant.as_ref().map(|w| format!("-{w}")).unwrap_or_default()
    );
    let out = tekst(pola, "out").unwrap_or_else(|| format!("out/wideo/src/voxel/{tag}"));
    (out, scena, wariant)
}

fn normalizuj_sciezke(s: &str) -> String {
    s.replace('\\', "/")
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let mut args: Vec<String> = argv.to_vec();
    let mut z_kodu: Vec<String> = Vec::new();
    if let Some(i) = args.iter().position(|a| a == "--") {
        z_kodu = args[i + 1..].to_vec();
        args.truncate(i);
    }
    let pola = match parsuj_skrypt(&SCHEMAT, &args) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    if cmd != "film" && !z_kodu.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "opcje po `--` tylko przy `film` (idą do projekt.py z-kodu)".to_owned(),
        ));
    }
    if !nz::silnikjava_gotowe()? {
        return Err(BladSkryptu::SystemExit(
            "✗ brak silnikjava: python3 $HERMES_HOME/scripts/narzedzia.py instaluj silnikjava".to_owned(),
        ));
    }
    let voxel = nz::VOXEL.as_path();
    if cmd == "sceny" {
        let lista = sceny(voxel)?;
        println!("{}", fjson::dumps(&Value::Array(lista), false, false, Some(1)));
        return Ok(0);
    }
    let (out, scena_arg, wariant) = katalog_wyniku(&pola);
    let scena = if scena_arg.ends_with(".py") {
        std::fs::canonicalize(&scena_arg)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| scena_arg.clone())
    } else {
        scena_arg.clone()
    };
    let surowy: String;
    if cmd == "film" && tekst(&pola, "surowy").is_some() {
        let s = tekst(&pola, "surowy").unwrap();
        if !Path::new(&s).is_file() {
            return Err(BladSkryptu::SystemExit(format!("✗ brak {s}")));
        }
        surowy = s;
    } else {
        let font = kroj();
        let Some(font) = font else {
            return Err(BladSkryptu::SystemExit(
                "✗ brak kroju DejaVu Sans Mono Bold (instalacja Jarva: JARVO_FONTY_DEJAVU, Linux: fonts-dejavu-core)"
                    .to_owned(),
            ));
        };
        let mut opcje: Vec<String> = vec!["--out".to_owned(), out.clone()];
        if let Some(w) = &wariant {
            opcje.push("--variant".to_owned());
            opcje.push(w.clone());
        }
        if pola.get("odnowa").and_then(Value::as_bool).unwrap_or(false) {
            opcje.push("--force".to_owned());
        }
        match cmd.as_str() {
            "podglad" => {
                opcje.push("--preview".to_owned());
                let t = pola
                    .get("t")
                    .and_then(Value::as_str)
                    .unwrap_or("8")
                    .to_owned();
                for x in t.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                    opcje.push(x.to_owned());
                }
            }
            "arkusz" => opcje.push("--sheet".to_owned()),
            _ => {
                opcje.push("--video".to_owned());
                opcje.push("--jobs".to_owned());
                let watki = pola.get("watki").and_then(Value::as_i64).unwrap_or(WATKI).max(1);
                opcje.push(watki.to_string());
                if let Some(s) = pola.get("sekundy").and_then(Value::as_f64) {
                    opcje.push("--seconds".to_owned());
                    opcje.push(py_g(s));
                }
            }
        }
        let polecenie = polecenie(voxel, &scena, &opcje, Some(&font))?;
        if uruchom_polecenie(&polecenie) != 0 {
            return Ok(1);
        }
        if cmd != "film" {
            let mut pliki: Vec<String> = Vec::new();
            if let Ok(rd) = fs::read_dir(&out) {
                for wpis in rd.flatten() {
                    let nazwa = wpis.file_name().to_string_lossy().into_owned();
                    if nazwa.ends_with(".png") && !nazwa.starts_with('.') && wpis.path().is_file() {
                        pliki.push(normalizuj_sciezke(&format!("{out}/{nazwa}")));
                    }
                }
            }
            pliki.sort();
            let mut odp = Map::new();
            odp.insert("katalog".to_owned(), Value::String(out.clone()));
            odp.insert(
                "pliki".to_owned(),
                Value::Array(pliki.into_iter().map(Value::String).collect()),
            );
            println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
            return Ok(0);
        }
        surowy = format!(
            "{}/{}{}.mp4",
            out.trim_end_matches('/'),
            stem(&scena_arg),
            wariant.as_ref().map(|w| format!("-{w}")).unwrap_or_default()
        );
    }
    let o = tekst(&pola, "o").unwrap_or_default();
    let projekt_py = crate::util::here().join("projekt.py");
    let mut cmd_proj: Vec<String> = vec![
        "z-kodu".to_owned(),
        o.clone(),
        "--obraz".to_owned(),
        surowy.clone(),
    ];
    cmd_proj.extend(z_kodu.iter().cloned());
    cmd_proj.push("--render".to_owned());
    let mut pokaz: Vec<String> = vec![normalizuj_sciezke(&projekt_py.to_string_lossy())];
    pokaz.extend(cmd_proj.iter().cloned());
    eprintln!("▶ projekt edytora: {}", pokaz.join(" "));
    if crate::projekt::uruchom(&cmd_proj) != 0 {
        return Ok(1);
    }
    let mut odp = Map::new();
    odp.insert("film".to_owned(), Value::String(o.clone()));
    odp.insert(
        "projekt".to_owned(),
        Value::String(zmien_rozszerzenie(&o, ".edycja.json")),
    );
    odp.insert("obraz".to_owned(), Value::String(surowy));
    println!("{}", fjson::dumps(&Value::Object(odp), false, false, None));
    Ok(0)
}

fn zmien_rozszerzenie(sciezka: &str, nowe: &str) -> String {
    let p = Path::new(sciezka);
    let bez = match p.file_stem() {
        Some(s) => {
            let rodzic = p.parent().map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
            let nazwa = format!("{}{}", s.to_string_lossy(), nowe);
            if rodzic.is_empty() {
                nazwa
            } else {
                format!("{rodzic}/{nazwa}")
            }
        }
        None => format!("{sciezka}{nowe}"),
    };
    bez
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
