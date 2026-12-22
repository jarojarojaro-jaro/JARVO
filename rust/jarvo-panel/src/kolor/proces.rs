//! Programy zewnętrzne edytora (ffmpeg, ffprobe, jarvo-stt, kolor.py, film.py, projekt.py) i ich ścieżki.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use jarvo_rdzen::fundament::limit_czasu;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

#[derive(Debug)]
pub(super) enum BladProcesu {
    Timeout,
    Io(io::Error),
}

#[derive(Debug)]
pub(super) struct WynikProcesu {
    pub(super) kod: i32,
    pub(super) out: Vec<u8>,
    pub(super) err: Vec<u8>,
}

pub(super) async fn uruchom(args: Vec<OsString>, timeout_s: f64) -> Result<WynikProcesu, BladProcesu> {
    tokio::task::spawn_blocking(move || {
        let Some((pierwszy, reszta)) = args.split_first() else {
            return Err(BladProcesu::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "brak programu",
            )));
        };
        let mut cmd = Command::new(pierwszy);
        cmd.args(reszta);
        match proces::proba(&mut cmd, limit_czasu(timeout_s)) {
            Ok(Some(output)) => Ok(WynikProcesu {
                kod: proces::kod(output.status),
                out: output.stdout,
                err: output.stderr,
            }),
            Ok(None) => Err(BladProcesu::Timeout),
            Err(e) => Err(BladProcesu::Io(e)),
        }
    })
    .await
    .unwrap_or_else(|e| Err(BladProcesu::Io(io::Error::other(e.to_string()))))
}

pub(super) fn stderr_tekst(dane: &[u8]) -> String {
    String::from_utf8_lossy(dane).into_owned()
}

/// `sys.executable`: w panelu Ruście to `JARVO_HERMES_PYTHON`, a bez niego Python z PATH.
pub(super) fn python_hermesa() -> OsString {
    if let Some(v) = std::env::var_os("JARVO_HERMES_PYTHON")
        && !v.is_empty()
    {
        return v;
    }
    for nazwa in ["python3", "python"] {
        if let Some(p) = przenosne::program(OsStr::new(nazwa), None) {
            if let Ok(pelna) = system::abspath(p.as_os_str()) {
                return pelna.into_os_string();
            }
            return p;
        }
    }
    OsString::from("python3")
}

pub(super) fn var_os_niepuste(nazwa: &str) -> Option<OsString> {
    std::env::var_os(nazwa).filter(|v| !v.is_empty())
}

/// `os.environ.get("JARVO_TOOLS_PYTHON") or sys.executable` + klucz pamięci `_kolor_numpy`.
pub(super) fn python_narzedzi() -> (OsString, String) {
    let py = var_os_niepuste("JARVO_TOOLS_PYTHON").unwrap_or_else(python_hermesa);
    let klucz = py.to_string_lossy().into_owned();
    (py, klucz)
}

pub(super) struct Narzedzia {
    pub(super) ffmpeg: Option<OsString>,
    pub(super) stt: Option<OsString>,
}

pub(super) fn tools() -> Narzedzia {
    Narzedzia {
        ffmpeg: przenosne::program(OsStr::new("ffmpeg"), None),
        stt: stt_bin(),
    }
}

pub(super) fn stt_bin() -> Option<OsString> {
    if let Some(env) = std::env::var_os("JARVO_STT_BIN")
        && !env.is_empty()
    {
        return if Path::new(env.as_os_str()).exists() {
            Some(env)
        } else {
            None
        };
    }
    przenosne::program(OsStr::new("jarvo-stt"), None)
}

pub(super) fn os_lub(opt: &Option<OsString>, domyslny: &str) -> OsString {
    opt.clone().unwrap_or_else(|| OsString::from(domyslny))
}

/// Katalog wtyczki w instalacji: `<home>/plugins/jarvo-hq/dashboard`.
pub(super) fn katalog_wtyczki(home: &Path) -> PathBuf {
    let p = home.join("plugins").join("jarvo-hq").join("dashboard");
    system::realpath(p.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| system::pathlib(p.as_os_str()))
}

/// `DZWIEKI` z `plugin_api.py`: `dzwieki/` obok wtyczki albo `../web/dzwieki`, gdy jest `katalog.json`.
pub(super) fn katalog_dzwiekow(home: &Path, plugin_dir: &Path) -> Option<PathBuf> {
    let mut kandydaci = vec![
        zlacz(plugin_dir, "dzwieki"),
        zlacz_wiele(&rodzic_pathlib(plugin_dir), &["web", "dzwieki"]),
    ];
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(zlacz_wiele(&system::pathlib(&v), &["hq", "web", "dzwieki"]));
    }
    kandydaci.push(zlacz_wiele(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &["..", "..", "hq", "web", "dzwieki"],
    ));
    let mut biezacy = Some(home.to_path_buf());
    for _ in 0..3 {
        let Some(d) = biezacy else { break };
        kandydaci.push(zlacz_wiele(&d, &["hq", "web", "dzwieki"]));
        biezacy = d.parent().map(Path::to_path_buf);
    }
    for d in kandydaci {
        if zlacz(&d, "katalog.json").is_file() {
            return Some(d);
        }
    }
    None
}

/// `_wideo_skrypt(name)`: skrypt Wideografa z profilu albo z repo.
pub(super) fn wideo_skrypt(home: &Path, plugin_dir: &Path, nazwa: &str) -> Option<PathBuf> {
    let mut kandydaci = vec![zlacz_wiele(
        &zlacz_wiele(home, &["profiles", "jarvo-wideo", "scripts"]),
        &[nazwa],
    )];
    if let Some(rodzic1) = plugin_dir.parent()
        && let Some(rodzic2) = rodzic1.parent()
    {
        kandydaci.push(zlacz_wiele(
            &zlacz_wiele(&system::pathlib(rodzic2.as_os_str()), &["profiles", "jarvo-wideo", "scripts"]),
            &[nazwa],
        ));
    }
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(zlacz_wiele(
            &zlacz_wiele(&system::pathlib(&v), &["profiles", "jarvo-wideo", "scripts"]),
            &[nazwa],
        ));
    }
    kandydaci.push(zlacz_wiele(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &["..", "..", "profiles", "jarvo-wideo", "scripts", nazwa],
    ));
    for d in kandydaci {
        if d.is_file() {
            return Some(d);
        }
    }
    None
}

/// `_earshot_dostepny()`.
pub(super) fn earshot_dostepny() -> Result<bool, ()> {
    let domyslny = if let Some(root) = var_os_niepuste("JARVO_ROOT") {
        let rozwiniety = system::rozwin_dom(root.as_os_str()).map_err(|_| ())?;
        zlacz_wiele(&system::pathlib(rozwiniety.as_os_str()), &["program", "narzedzia-floty"])
    } else {
        let dom = system::dom().map_err(|_| ())?;
        zlacz_wiele(&dom, &[".cache", "jarvo-narzedzia"])
    };
    let root = match var_os_niepuste("JARVO_NARZEDZIA") {
        Some(v) => system::pathlib(&v),
        None => domyslny,
    };
    let py = zlacz_wiele(
        &zlacz(&root, "venv-earshot"),
        &[if cfg!(windows) { "Scripts" } else { "bin" }, if cfg!(windows) { "python.exe" } else { "python" }],
    );
    Ok(py.is_file() && zlacz_wiele(&root, &["earshot", "earshot", "forge", "sfx.py"]).is_file())
}
