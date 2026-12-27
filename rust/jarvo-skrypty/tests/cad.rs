//! Warsztat 3D (`shared/skills/warsztat-3d`): styk build123d w Pythonie, podgląd `cad_render.cjs` ze stroną
//! `cad_podglad.html` i wpisy skilla we flocie. Skrypty działają naprawdę, a silnik CAD, Three.js i przeglądarkę
//! zastępują atrapy w katalogu tymczasowym. Przypadki i oczekiwania są tutaj.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use jarvo_build::fleet;
use jarvo_fundament::przenosne;
use regex::Regex;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const BEZ_SIECI: &str = "warsztat 3D działa bez sieci (model nie łączy się z internetem)";

/// Atrapa build123d: przyjmuje każde wywołanie, a kształtem jest tylko `Shape` i `Compound`.
const BUILD123D: &str = r#"
__all__ = """Align Axis Box BuildLine BuildPart BuildSketch Color Compound CounterBoreHole Hole Locations Mode Plane
PolarLocations Polyline Pos Rectangle RectangleRounded Text extrude fillet make_face offset""".split()

class Cokolwiek:
    def __init__(self, *_a, children=(), **_k):
        self.children = children
    def __getattr__(self, _nazwa):
        return Cokolwiek()
    def __call__(self, *_a, **_k):
        return Cokolwiek()
    def __getitem__(self, _i):
        return Cokolwiek()
    def __enter__(self):
        return self
    def __exit__(self, *_a):
        return None
    def __len__(self):
        return 1
    def __float__(self):
        return 1.0
    def __mul__(self, inny):
        return inny

class Shape(Cokolwiek): pass
class Compound(Shape): pass
class BuildSketch(Cokolwiek): pass
class BuildLine(Cokolwiek): pass
class BuildPart(Cokolwiek):
    def __init__(self):
        super().__init__()
        self.part = Shape()

def __getattr__(nazwa):
    if nazwa.startswith("__"):
        raise AttributeError(nazwa)
    return Cokolwiek()
"#;

/// Atrapa playwright-core: stronę, moduły z importmap i model bierze przez `page.route` skryptu, wykonuje kod strony
/// z atrapą Three.js, a zamiast zrzutu zapisuje kąt obrotu modelu. Na końcu próbuje adresów z `CAD_OBCE`.
const PLAYWRIGHT: &str = r#"
const fs = require('fs');
const adresy = [];
let obsluz, baza, html, pivot;

const atrapa = () => new Proxy(function () {}, {
  get: (_, k) => (k === 'then' ? undefined : k === Symbol.toPrimitive ? () => 1 : atrapa()),
  set: () => true,
  apply: () => atrapa(),
  construct: () => atrapa(),
});
const three = new Proxy({
  Group: class { constructor() { this.rotation = {}; pivot = this; } add() {} },
  MathUtils: { degToRad: (x) => x },
}, { get: (t, k) => (k === 'then' ? undefined : t[k] ?? atrapa()) });
const dodatki = {
  GLTFLoader: class { async loadAsync(adres) { await pobierz(adres); return atrapa(); } },
  RoomEnvironment: atrapa(),
};

async function pobierz(adres) {
  const url = new URL(adres, baza).href;
  let odp;
  await obsluz({
    request: () => ({ url: () => url }),
    abort: () => { odp = { status: 'odrzucony' }; },
    fulfill: (o) => { odp = o; },
  });
  adresy.push([url, odp.status]);
  return String(odp.body);
}

const strona = {
  on() {},
  async route(_wzor, f) { obsluz = f; },
  async addInitScript(f, dane) { f(dane); },
  async goto(adres) {
    baza = adres;
    html = await pobierz(adres);
    for (const [, a] of html.matchAll(/(?:src|href)="([^"]+)"/g)) await pobierz(a);
    const mapa = JSON.parse(html.match(/<script type="importmap">(.*?)<\/script>/s)[1]).imports;
    const importuj = async (nazwa) => {
      const klucz = Object.keys(mapa).find((k) => k === nazwa || (k.endsWith('/') && nazwa.startsWith(k)));
      await pobierz(klucz ? mapa[klucz] + nazwa.slice(klucz.length) : nazwa);
      return nazwa === 'three' ? three : dodatki;
    };
    const kod = html.match(/<script type="module">(.*?)<\/script>/s)[1]
      .replace(/^import (?:\* as )?(.+?) from '([^']+)';$/gm, "const $1 = await importuj('$2');");
    const AsyncFunction = (async () => {}).constructor;
    await new AsyncFunction('importuj', "'use strict';\n" + kod)(importuj);
    for (const a of JSON.parse(process.env.CAD_OBCE)) await pobierz(a);
  },
  async waitForFunction(warunek) { if (!(0, eval)(warunek)) throw new Error('Timeout'); },
  async evaluate(f, x) { return f(x); },
  async screenshot({ path }) { fs.writeFileSync(path, JSON.stringify(pivot.rotation.y)); },
};

exports.chromium = {
  async launch() {
    global.window = {};
    global.document = atrapa();
    return {
      newPage: async () => strona,
      close: async () => fs.writeFileSync(process.env.CAD_LOG, JSON.stringify({ html, adresy })),
    };
  },
};
"#;

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap()
}

fn skill() -> PathBuf {
    repo().join("shared/skills/warsztat-3d")
}

/// Python z wyjściem w UTF-8 na każdym systemie i bez plików `.pyc` w repo.
fn python() -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "python" } else { "python3" });
    cmd.args(["-X", "utf8", "-B"]).env_remove("PYTHONIOENCODING");
    cmd
}

/// Etapy, które styk build123d wypisał dla modelu (bez eksportu plików).
fn zbuduj(model: &Path) -> Vec<Value> {
    let t = tempdir().unwrap();
    let komenda = t.path().join("komenda.json");
    fs::write(&komenda, r#"{"stop": true}"#).unwrap();
    fs::write(t.path().join("build123d.py"), BUILD123D).unwrap();
    let w = python()
        .env("PYTHONPATH", t.path())
        .arg(skill().join("scripts/cad_model_biblioteka.py"))
        .arg(model)
        .arg(&komenda)
        .output()
        .unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
    let tekst = String::from_utf8(w.stdout).unwrap();
    tekst.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn zbuduj_kod(kod: &str) -> Vec<Value> {
    let t = tempdir().unwrap();
    let model = t.path().join("model.py");
    fs::write(&model, kod).unwrap();
    zbuduj(&model)
}

/// Kopia skryptu podglądu z dala od `node_modules` repo i katalog `npm` na atrapy paczek (NODE_PATH).
struct Podglad {
    kat: TempDir,
    node: OsString,
}

impl Podglad {
    /// `None`, gdy w systemie nie ma `node`.
    fn nowy() -> Option<Self> {
        let Some(node) = przenosne::program(OsStr::new("node"), None) else {
            eprintln!("test pominięty: brak node");
            return None;
        };
        let p = Self {
            kat: tempdir().unwrap(),
            node,
        };
        for nazwa in ["cad_render.cjs", "cad_podglad.html"] {
            let tresc = fs::read_to_string(skill().join("scripts").join(nazwa)).unwrap();
            p.zapisz(&format!("skrypty/{nazwa}"), &tresc);
        }
        Some(p)
    }

    fn plik(&self, rel: &str) -> PathBuf {
        self.kat.path().join(rel)
    }

    fn zapisz(&self, rel: &str, tresc: &str) {
        let p = self.plik(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, tresc).unwrap();
    }

    fn dodaj_playwright(&self) {
        self.zapisz("npm/playwright-core/index.js", PLAYWRIGHT);
    }

    fn dodaj_three(&self) {
        self.zapisz("npm/three/package.json", r#"{"main": "build/three.cjs"}"#);
        for plik in [
            "build/three.cjs",
            "build/three.module.js",
            "examples/jsm/loaders/GLTFLoader.js",
            "examples/jsm/environments/RoomEnvironment.js",
        ] {
            self.zapisz(&format!("npm/three/{plik}"), "");
        }
    }

    fn uruchom(&self, arg: impl AsRef<OsStr>, obce: &[&str]) -> Output {
        let mut cmd = Command::new(&self.node);
        for zmienna in ["NODE_OPTIONS", "CAD_PLAYWRIGHT", "CHROME_PATH", "JARVO_CHROME_BRAK"] {
            cmd.env_remove(zmienna);
        }
        cmd.env("NODE_PATH", self.plik("npm"))
            .env("CAD_LOG", self.plik("log.json"))
            .env("CAD_OBCE", json!(obce).to_string())
            .arg(self.plik("skrypty/cad_render.cjs"))
            .arg(arg)
            .output()
            .unwrap()
    }

    #[track_caller]
    fn odmowa(&self, arg: impl AsRef<OsStr>, komunikat: &str) {
        let w = self.uruchom(arg, &[]);
        assert_eq!(w.status.code(), Some(1), "{w:?}");
        assert_eq!(String::from_utf8(w.stderr).unwrap().trim_end(), komunikat);
    }
}

#[test]
fn model_nie_laczy_sie_z_siecia() {
    let proby = "import socket
from build123d import Shape
for f in (lambda: socket.create_connection(('example.com', 443)), lambda: socket.getaddrinfo('example.com', 80),
          lambda: socket.socket().connect(('127.0.0.1', 9))):
    try:
        f()
        print('POLACZONO')
    except PermissionError as e:
        print('BLOK', e)
wynik = Shape()
";
    let etapy = zbuduj_kod(proby);
    assert_eq!(etapy[0]["stage"], "shape", "{etapy:?}");
    assert_eq!(etapy[0]["stdout"], format!("BLOK {BEZ_SIECI}\n").repeat(3));

    let etapy = zbuduj_kod("import socket\nsocket.create_connection(('example.com', 443))\n");
    let blad = json!({"stage": "error", "network": true, "type": "BezSieci", "text": BEZ_SIECI,
        "line": null, "code": null, "stdout": ""});
    assert_eq!(etapy, [blad]);
}

/// Samo wczytanie styku niczego nie blokuje: dopiero `zablokuj_siec` odcina ten sam, działający adres.
#[test]
fn siec_odcina_dopiero_blokada() {
    let program = "import socket, sys
import cad_model_biblioteka as cad_model
for _ in range(2):
    try:
        socket.create_connection(('127.0.0.1', int(sys.argv[1])), 10).close()
        print('POLACZONO')
    except PermissionError as e:
        print('BLOK', e)
    cad_model.zablokuj_siec()
";
    let serwer = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let w = python()
        .env("PYTHONPATH", skill().join("scripts"))
        .args(["-c", program])
        .arg(serwer.local_addr().unwrap().port().to_string())
        .output()
        .unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
    let tekst = String::from_utf8(w.stdout).unwrap();
    let linie: Vec<_> = tekst.lines().collect();
    assert_eq!(linie, ["POLACZONO", &format!("BLOK {BEZ_SIECI}")]);
}

#[test]
fn skill_ma_swoje_pliki_i_jest_u_trzech_agentow() {
    let (meta, tresc) = fleet::read_skill(&skill().join("SKILL.md")).unwrap();
    assert_eq!(meta["name"], "warsztat-3d");
    assert_eq!(meta["metadata"]["jarvo"]["autonomy"], "A0");
    let odnosnik = Regex::new("`((?:references|assets)/[^`]+)`").unwrap();
    let pliki: Vec<_> = odnosnik.captures_iter(&tresc).map(|c| skill().join(&c[1])).collect();
    assert!(!pliki.is_empty());
    for p in pliki {
        assert!(p.exists(), "{}", p.display());
    }

    let lock = fleet::load_yaml(&repo().join("vendor/skills.lock.yaml")).unwrap();
    let wpis = json!({"source": "jarvo", "path": "shared/skills/warsztat-3d", "dest": "design/warsztat-3d"});
    for agent in ["jarvo-web", "jarvo-wideo", "jarvo-mobile"] {
        assert!(lock["agents"][agent].as_array().unwrap().contains(&wpis), "{agent}");
        let toolbox = fleet::load_yaml(&repo().join("profiles").join(agent).join("toolbox.yaml")).unwrap();
        let narzedzia = toolbox["tools"].as_array().unwrap();
        for nazwa in ["build123d", "three"] {
            assert!(narzedzia.iter().any(|n| n["name"] == nazwa), "{agent}: {nazwa}");
        }
    }
}

/// Każdy przykład ze skilla dochodzi do kształtu w `wynik` przy odciętej sieci i zakazanym `export_to_pcbway`.
#[test]
fn przyklady_daja_ksztalt_bez_sieci() {
    let mut przyklady = 0;
    for wpis in fs::read_dir(skill().join("assets/przyklady")).unwrap() {
        let p = wpis.unwrap().path();
        if p.extension().is_none_or(|e| e != "py") {
            continue;
        }
        let etapy = zbuduj(&p);
        let nazwy: Vec<_> = etapy.iter().map(|e| &e["stage"]).collect();
        assert_eq!(nazwy, ["shape", "done"], "{}: {etapy:?}", p.display());
        przyklady += 1;
    }
    assert!(przyklady > 0);
}

/// Strona, Three.js i model idą tylko z `cad.jarvo`, obcy adres jest odrzucany, a film obraca model o pełne koło.
#[test]
fn podglad_wczytuje_strone_bez_sieci_i_obraca_model() {
    let Some(p) = Podglad::nowy() else { return };
    p.dodaj_playwright();
    p.dodaj_three();
    p.zapisz("chrome", "");
    p.zapisz("model.glb", "glTF");
    fs::create_dir(p.plik("klatki")).unwrap();
    let zadanie = json!({"tryb": "obrot", "glb": p.plik("model.glb"), "katalog": p.plik("klatki"), "klatek": 4,
        "w": 64, "h": 48, "kat": 35, "wysokosc": 25, "kolor": null, "tlo": "#F4F4F2", "siatka": true,
        "krawedzie": true, "skala": 1, "chrome": p.plik("chrome")});
    p.zapisz("zadanie.json", &zadanie.to_string());

    let obce = ["https://example.com/three.module.js", "http://example.com/model.glb"];
    let w = p.uruchom(p.plik("zadanie.json"), &obce);
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
    let wynik: Value = serde_json::from_slice(&w.stdout).unwrap();
    assert_eq!(wynik["katalog"], zadanie["katalog"]);
    assert_eq!(wynik["bledy"], json!([]));

    let log: Value = serde_json::from_slice(&fs::read(p.plik("log.json")).unwrap()).unwrap();
    let adresy = log["adresy"].as_array().unwrap();
    let (wlasne, odrzucone) = adresy.split_at(adresy.len() - obce.len());
    assert!(wlasne.iter().all(|a| a[1] == 200), "{wlasne:?}");
    for plik in ["three/build/three.module.js", "model.glb"] {
        let adres = format!("http://cad.jarvo/{plik}");
        assert!(wlasne.iter().any(|a| a[0] == adres), "{adres}: {wlasne:?}");
    }
    assert_eq!(odrzucone, obce.map(|a| json!([a, "odrzucony"])));
    let token = Regex::new("@@[A-Z_]+@@").unwrap();
    assert!(!token.is_match(log["html"].as_str().unwrap()));

    assert_eq!(fs::read_dir(p.plik("klatki")).unwrap().count(), 4);
    for (i, kat) in ["-35", "-125", "-215", "-305"].iter().enumerate() {
        let klatka = p.plik(&format!("klatki/k{i:05}.png"));
        assert_eq!(fs::read_to_string(klatka).unwrap(), *kat);
    }
}

/// Build podstawia tokeny `@@PY@@` tylko w plikach .md, więc komunikat skryptu ma dojść do agenta gotowy, co do znaku.
#[test]
fn komunikaty_podgladu_sa_gotowe_dla_agenta() {
    let Some(p) = Podglad::nowy() else { return };
    p.odmowa("--sprawdz", "brak playwright-core (Node)");
    p.zapisz("zadanie.json", "{}");
    let zadanie = p.plik("zadanie.json");
    p.odmowa(
        &zadanie,
        "brak playwright-core (Node): zainstaluj narzędzia npm floty (NODE_PATH)",
    );
    p.dodaj_playwright();
    p.odmowa(
        "--sprawdz",
        "brak paczki three (Node): zainstaluj narzędzia npm floty (NODE_PATH)",
    );
    p.odmowa(
        &zadanie,
        "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.",
    );

    p.dodaj_three();
    let w = p.uruchom("--sprawdz", &[]);
    assert!(w.status.success(), "{w:?}");
    let wynik: Value = serde_json::from_slice(&w.stdout).unwrap();
    let three = fs::canonicalize(wynik["three"].as_str().unwrap()).unwrap();
    assert_eq!(three, fs::canonicalize(p.plik("npm/three")).unwrap());
}

#[test]
fn komunikaty_o_zlym_wyniku_modelu_sa_gotowe_dla_agenta() {
    for (kod, komunikat) in [
        (
            "x = 1\n",
            "skrypt modelu nie ustawił zmiennej `wynik` (na końcu: wynik = czesc.part)",
        ),
        ("wynik = []\n", "`wynik` to pusta lista"),
        (
            "wynik = 5\n",
            "`wynik` ma typ int, a ma być kształtem build123d (Part, Solid, Compound)",
        ),
    ] {
        let etapy = zbuduj_kod(kod);
        let blad = json!({"stage": "error", "network": false, "type": "ValueError", "text": komunikat,
            "line": null, "code": null, "stdout": ""});
        assert_eq!(etapy, [blad], "{kod}");
    }
}
