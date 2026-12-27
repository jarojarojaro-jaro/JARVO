//! Narzędzia Wideografa, które zostały w JavaScripcie i Pythonie: ruch i style animacji, grafika HTML Studia, podział
//! zdań lektora, próba mediów na żywo i lock paczek npm. Skrypty działają naprawdę, oczekiwania są tutaj.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jarvo_fundament::przenosne;
use jarvo_fundament::testowe::Katalog;
use serde_json::{Value, json};

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap()
}

fn json_pliku(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

/// JSON, który udane polecenie wypisało na stdout.
fn wynik_json(cmd: &mut Command) -> Value {
    let w = cmd.output().unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
    serde_json::from_slice(&w.stdout).unwrap()
}

/// `node` bez opcji z otoczenia albo `None`, gdy nie ma go w systemie.
fn node() -> Option<Command> {
    let Some(program) = przenosne::program(OsStr::new("node"), None) else {
        eprintln!("test pominięty: brak node");
        return None;
    };
    let mut cmd = Command::new(program);
    cmd.env_remove("NODE_OPTIONS");
    Some(cmd)
}

/// Python z wyjściem w UTF-8 na każdym systemie i bez plików `.pyc` w repo.
fn python() -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "python" } else { "python3" });
    cmd.args(["-X", "utf8", "-B"]).env_remove("PYTHONIOENCODING");
    cmd
}

/// Wynik programu JS, który dostaje w `moduly` zaimportowane skrypty Wideografa.
fn moduly_js(kod: &str, skrypty: &[&str]) -> Option<Value> {
    let mut cmd = node()?;
    let t = Katalog::nowy();
    let plik = t.sciezka().join("proba.mjs");
    let wstep = "import { pathToFileURL } from 'node:url';
const moduly = await Promise.all(process.argv.slice(2).map((p) => import(pathToFileURL(p).href)));";
    fs::write(&plik, format!("{wstep}\n{kod}")).unwrap();
    let katalog = repo().join("profiles/jarvo-wideo/scripts");
    cmd.arg(&plik).args(skrypty.iter().map(|s| katalog.join(s)));
    Some(wynik_json(&mut cmd))
}

fn liczba(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn liczby(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(liczba).collect()
}

fn najmniejsza(liczby: &[f64]) -> f64 {
    liczby.iter().copied().fold(f64::INFINITY, f64::min)
}

fn najwieksza(liczby: &[f64]) -> f64 {
    liczby.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

#[track_caller]
fn blisko(jest: f64, ma_byc: f64, tolerancja: f64) {
    assert!(
        (jest - ma_byc).abs() <= tolerancja,
        "{jest} zamiast {ma_byc} ± {tolerancja}"
    );
}

/// Instalator robi `npm ci` z tego locka: ma mieć te same paczki co package.json, każdą z sumą i z rejestru npm,
/// a toolbox Wideografa ma podawać tę samą wersję HyperFrames.
#[test]
fn lock_npm_floty_z_hyperframes_i_sumami() {
    let katalog = repo().join("infra/node");
    let pkg = json_pliku(&katalog.join("package.json"));
    let lock = json_pliku(&katalog.join("package-lock.json"));
    assert_eq!(lock["lockfileVersion"], json!(3));
    assert_eq!(lock["name"], pkg["name"]);
    let paczki = lock["packages"].as_object().unwrap();
    assert_eq!(paczki[""]["dependencies"], pkg["dependencies"]);
    for (nazwa, wersja) in pkg["dependencies"].as_object().unwrap() {
        assert_eq!(&paczki[&format!("node_modules/{nazwa}")]["version"], wersja, "{nazwa}");
    }
    for (sciezka, paczka) in paczki {
        if sciezka.is_empty() || paczka["link"] == json!(true) {
            continue;
        }
        let suma = paczka["integrity"].as_str().unwrap_or_default();
        let adres = paczka["resolved"].as_str().unwrap_or_default();
        assert!(suma.starts_with("sha512-"), "{sciezka}: {suma:?}");
        assert!(adres.starts_with("https://registry.npmjs.org/"), "{sciezka}");
    }
    assert!(!fs::read(katalog.join("package-lock.json")).unwrap().contains(&b'\r'));

    let wersja = pkg["dependencies"]["hyperframes"].as_str().unwrap();
    assert_eq!(wersja, "0.10.58");
    let toolbox = jarvo_build::fleet::load_yaml(&repo().join("profiles/jarvo-wideo/toolbox.yaml")).unwrap();
    let narzedzia = toolbox["tools"].as_array().unwrap();
    let hyperframes = narzedzia.iter().find(|n| n["name"] == "hyperframes").unwrap();
    assert_eq!(hyperframes["version"], wersja);
    let instalacja = hyperframes["install"]["spec"].as_str().unwrap();
    assert!(
        instalacja.starts_with(&format!("hyperframes@{wersja} z infra/node")),
        "{instalacja}"
    );
}

/// Pliki próby na żywo (PNG napisu, GLB sześcianu) są poprawne, a kod STT i TTS bramy to poprawny Python.
#[test]
fn proba_mediow_na_zywo_ma_dziewiec_punktow_i_poprawne_pliki() {
    let program = r#"
import base64, json, sys
sys.path.insert(0, sys.argv[1])
import natywnie_media as nm
compile(nm.GLOS_BRAMY, "glos_bramy", "exec")
print(json.dumps({"punkty": [nr for nr, _opis, _f in nm.PUNKTY], "png": nm.png_napisu(8, 10),
                  "glb": base64.b64encode(nm.glb_szescianu()).decode()}))
"#;
    let w = wynik_json(python().args(["-c", program]).arg(repo().join("tests/live")));
    assert_eq!(w["punkty"], json!(["1", "2", "3", "4", "5", "6", "7", "8", "9"]));

    let adres = w["png"].as_str().unwrap();
    let png = STANDARD
        .decode(adres.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(png[16..24], [0, 0, 0, 8, 0, 0, 0, 10], "szerokość i wysokość");

    let glb = STANDARD.decode(w["glb"].as_str().unwrap()).unwrap();
    let u32_le = |od: usize| u32::from_le_bytes(glb[od..od + 4].try_into().unwrap());
    assert_eq!(&glb[..4], b"glTF");
    assert_eq!(u32_le(4), 2, "wersja glTF");
    assert_eq!(u32_le(8) as usize, glb.len());
    assert_eq!(glb.len() % 4, 0);
    assert_eq!(&glb[16..20], b"JSON");
    let gltf: Value = serde_json::from_slice(&glb[20..20 + u32_le(12) as usize]).unwrap();
    assert_eq!(gltf["accessors"][0]["count"], json!(8));
    assert_eq!(gltf["buffers"][0]["byteLength"], json!(96 + 72));
}

#[test]
fn proba_mediow_na_zywo_bez_instalacji_konczy_sie_raportem() {
    let t = Katalog::nowy();
    let wyniki = t.sciezka().join("wyniki");
    let proba = |opcja: &str, wartosc: &OsStr| {
        python()
            .arg(repo().join("tests/live/natywnie_media.py"))
            .arg("--wyniki")
            .arg(&wyniki)
            .arg(opcja)
            .arg(wartosc)
            .output()
            .unwrap()
    };

    let w = proba("--punkty", OsStr::new("10"));
    let bledy = String::from_utf8_lossy(&w.stderr);
    assert_eq!(w.status.code(), Some(2), "{bledy}");
    assert!(bledy.contains("nieznane punkty: 10"), "{bledy}");
    assert!(!wyniki.exists());

    let w = proba("--korzen", t.sciezka().join("brak").as_os_str());
    assert_eq!(w.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&w.stderr), "", "ślad błędu na ekranie");
    let raport = json_pliku(&wyniki.join("raport.json"));
    assert_eq!(serde_json::from_slice::<Value>(&w.stdout).unwrap(), raport);
    assert_eq!(raport["ok"], json!(false));
    let blad = raport["blad"].as_str().unwrap();
    assert!(blad.contains("brak instalacji Jarva"), "{blad}");
    assert!(liczba(&raport["s"]) >= 0.0);
    let pliki: Vec<_> = fs::read_dir(t.sciezka())
        .unwrap()
        .map(|p| p.unwrap().file_name())
        .collect();
    assert_eq!(pliki, ["wyniki"], "pliki poza katalogiem wyników");
}

/// Atrapa playwright-core: zapisuje opcje `chromium.launch` i „zrzut” (sam początek PNG) w podanym miejscu.
const PLAYWRIGHT: &str = r"
const fs = require('fs');
const strona = { goto: async () => {}, evaluate: async () => {}, close: async () => {},
                 screenshot: async (o) => fs.writeFileSync(o.path, Buffer.from('89504e47', 'hex')) };
module.exports.chromium = { launch: async (o) => {
  fs.writeFileSync(process.env.ATRAPA_PW_ZAPIS, JSON.stringify(o));
  return { newPage: async () => strona, close: async () => {} };
} };
";

/// System z `ATRAPA_SYSTEM` zamiast tego, na którym biegnie test.
const SYSTEM: &str = r"
const fs = require('fs');
const s = JSON.parse(process.env.ATRAPA_SYSTEM);
const pliki = { '/proc/1/cgroup': s.cgroup, '/proc/sys/kernel/apparmor_restrict_unprivileged_userns': s.zakaz };
const { existsSync, readFileSync } = fs;
Object.defineProperty(process, 'platform', { value: s.platforma });
Object.defineProperty(process, 'getuid', { value: () => s.uid });
fs.existsSync = (p) => (p === '/.dockerenv' ? s.dockerenv : existsSync(p));
fs.readFileSync = (p, ...reszta) => (Object.hasOwn(pliki, p) ? pliki[p] : readFileSync(p, ...reszta));
";

/// playwright-core sam wyłącza piaskownicę Chromium, gdy `chromiumSandbox` nie jest `true`. Grafika Studia ma ją
/// wyłączać tylko tam, gdzie piaskownica nie ruszy: Linux jako root, w kontenerze albo z zakazem przestrzeni nazw.
#[test]
fn grafika_html_studia_z_piaskownica_poza_kontenerem() {
    let linux = json!({
        "platforma": "linux", "uid": 1000, "dockerenv": false, "cgroup": "0::/init.scope\n", "zakaz": "0\n"
    });
    for (opis, zmiany, piaskownica) in [
        ("zwykły Linux", json!({}), true),
        ("root", json!({"uid": 0}), false),
        ("plik /.dockerenv", json!({"dockerenv": true}), false),
        ("cgroup Dockera", json!({"cgroup": "0::/docker/1f2e\n"}), false),
        ("zakaz przestrzeni nazw", json!({"zakaz": "1\n"}), false),
        ("macOS", json!({"platforma": "darwin", "uid": 0}), true),
    ] {
        let Some(mut cmd) = node() else { return };
        let mut system = linux.clone();
        for (pole, wartosc) in zmiany.as_object().unwrap() {
            system[pole] = wartosc.clone();
        }
        let t = Katalog::nowy();
        let k = t.sciezka();
        let paczka = k.join("node_modules/playwright-core");
        fs::create_dir_all(&paczka).unwrap();
        fs::write(
            paczka.join("package.json"),
            r#"{"name": "playwright-core", "main": "index.js"}"#,
        )
        .unwrap();
        fs::write(paczka.join("index.js"), PLAYWRIGHT).unwrap();
        fs::write(k.join("system.cjs"), SYSTEM).unwrap();
        let html = k.join("g.html");
        fs::write(&html, "<html><body>Zażółć</body></html>").unwrap();

        cmd.arg("--require")
            .arg(k.join("system.cjs"))
            .arg(repo().join("profiles/jarvo-studio/scripts/render_html.cjs"))
            .arg(&html)
            .arg(k.join("out").join("post"))
            .args(["--size", "100x50"])
            .env("NODE_PATH", k.join("node_modules"))
            .env("CHROME_PATH", &html)
            .env("ATRAPA_PW_ZAPIS", k.join("launch.json"))
            .env("ATRAPA_SYSTEM", system.to_string());
        let wynik = wynik_json(&mut cmd);

        let opcje = json_pliku(&k.join("launch.json"));
        let bez_piaskownicy = opcje["args"].as_array().unwrap().contains(&json!("--no-sandbox"));
        assert_eq!(opcje["chromiumSandbox"], json!(piaskownica), "{opis}");
        assert_eq!(bez_piaskownicy, !piaskownica, "{opis}");
        assert_eq!(Path::new(opcje["executablePath"].as_str().unwrap()), html, "{opis}");
        let grafika = wynik["outputs"][0]["file"].as_str().unwrap();
        assert!(grafika.ends_with("out/post-100x50.png"), "{grafika}");
        assert!(!grafika.contains('\\'), "{grafika}");
        assert_eq!(fs::read(grafika).unwrap(), b"\x89PNG");
    }
}

const RUCH: &str = r"
const [R] = moduly;
const charaktery = Object.entries(R.CHARAKTERY).map(([nazwa, c]) => {
  const probki = Array.from({ length: 201 }, (_, i) => R.ladowanie(i / 200 * c.czas, 0, nazwa));
  const kon = R.ladowanie(c.czas + 1, 0, nazwa), pocz = R.ladowanie(-1, 0, nazwa);
  return { nazwa, skala: probki.map((l) => l.skala), sy: probki.map((l) => l.sy),
           koniec: [kon.p, kon.skala, kon.sy, kon.u], poczatek: [pocz.p, pocz.skala],
           wyjscie: R.wyjscie(c.czas * 0.5, 0, nazwa).p };
});
const ops = [];
const g = { save() {}, restore() {}, beginPath() {}, moveTo(...a) { ops.push(['m', ...a]); },
            lineTo(...a) { ops.push(['l', ...a]); }, stroke() { ops.push(['s']); },
            createLinearGradient() { return { addColorStop(o, c) { ops.push(['c', o, c]); } }; } };
const ruch = R.smuga(g, (t) => [1000 * t, 50], 1, 10, '#ff3300');
const stoi = R.smuga(g, () => [5, 5], 1, 10, '#ff3300');
let blad = '';
try { R.ladowanie(0, 0, 'nerwowy'); } catch (e) { blad = String(e.message); }
console.log(JSON.stringify({ charaktery, ops, ruch, stoi, blad, spoczynek: R.rozciagniecie(0) }));
";

/// Każdy charakter ruchu kończy dokładnie w celu, a po drodze przestrzeliwuje i ściska tyle, ile ma w opisie.
#[test]
fn ruch_js_laduje_w_celu_i_smuzy_tylko_w_ruchu() {
    let wynik = moduly_js(RUCH, &["ruch.js"]);
    let Some(w) = wynik else { return };
    let charaktery = w["charaktery"].as_array().unwrap();
    let nazwy: Vec<_> = charaktery.iter().map(|c| c["nazwa"].as_str().unwrap()).collect();
    assert_eq!(nazwy.join(" "), "zaufanie luksus odwazny zabawny spokojny przyjazny");
    for c in charaktery {
        assert_eq!(c["koniec"], json!([1, 1, 1, 1]), "{}", c["nazwa"]);
        assert_eq!(c["poczatek"], json!([0, 0.92]), "{}", c["nazwa"]);
        // wyjście trwa połowę czasu wejścia
        assert_eq!(c["wyjscie"], json!(0), "{}", c["nazwa"]);
    }
    let skala = |i: usize| najwieksza(&liczby(&charaktery[i]["skala"]));
    let sciesniecie = |i: usize| najmniejsza(&liczby(&charaktery[i]["sy"]));
    // zaufanie: nie skacze i nie ściska
    blisko(skala(0), 1.0, 1e-6);
    assert_eq!(sciesniecie(0), 1.0);
    // luksus
    blisko(skala(1), 1.02, 0.002);
    // odważny
    blisko(skala(2), 1.12, 0.002);
    assert!(sciesniecie(2) < 0.9);

    assert_eq!(w["ruch"], json!(true));
    assert_eq!(w["stoi"], json!(false));
    let ops = w["ops"].as_array().unwrap();
    assert!(ops.contains(&json!(["c", 0, "#ff330000"])), "ogon: {ops:?}");
    assert!(ops.contains(&json!(["c", 1, "#ff3300"])), "głowa: {ops:?}");
    assert_eq!(ops.iter().filter(|o| **o == json!(["s"])).count(), 1, "{ops:?}");
    assert_eq!(w["spoczynek"], json!({"sx": 1, "sy": 1}));
    let blad = w["blad"].as_str().unwrap();
    assert!(blad.contains("nieznany charakter"), "{blad}");
}

const STYLE: &str = r"
const [K, M, C, P, X] = moduly;
const g = { beginPath() {}, moveTo() {}, lineTo() {}, closePath() {}, fill() {}, save() {}, restore() {}, clip() {} };
const linia = (ziarno) => K.kreska(g, [[100, 100], [300, 140], [500, 100]], { ziarno });
const plan = [[0, 2], [8, 1], [24, 2]];
const ekspozycja = Object.fromEntries([0, 7, 8, 23, 24, 26].map((f) => {
  const e = K.ekspozycja(f, plan);
  return [f, [e.f, e.id, e.krok]];
}));
const para = M.para([[0, 0], [100, 0], [100, 100], [0, 100]], [[300, 0], [400, 100], [200, 100]], { n: 120 });
const polowa = M.przemiana(para, 0.5), [sx, sy] = M.srodek(polowa), Q = M.macierzScisku(0.7, 1.3);
const papier = P.kafelPapieru(256), ziarno = P.kafelZiarna(64).filter((_, i) => i % 4 === 0);
const bf = X.bufor(8, 4);
X.linia(bf, 0, 0, 7, 3, 2);
const pal = X.paleta(['#000000', '#ffffff', '#808080', '#404040', '#c0c0c0'], { dzien: [1, 0], noc: [0, 1] });
console.log(JSON.stringify({
  linie: [linia(3), linia(3), linia(4)], ekspozycja, rysunek: K.rysunek(1.0, 24),
  pola: [0, 0.5, 1].map((u) => M.pole(M.przemiana(para, u))),
  promienie: polowa.map((p) => Math.hypot(p[0] - sx, p[1] - sy)),
  wyznacznik: Q[0] * Q[3] - Q[1] * Q[2],
  uderzenie: [M.uderzenie(1 - 2 / 30, 1), M.uderzenie(1, 1), M.uderzenie(3, 1)],
  kolory: [M.mieszajKolor('#ff0000', '#0000ff', 0), M.mieszajKolor('#ff0000', '#0000ff', 1),
           M.zOklab(M.oklab('#ffb627'))],
  szew: Array.from({ length: 256 }, (_, y) => Math.abs(papier[y * 256 * 4] - papier[(y * 256 + 255) * 4])),
  jasnosc_ziarna: ziarno.reduce((a, b) => a + b, 0) / ziarno.length,
  kropka: [P.promienKropki(1, 6.5), P.promienKropki(0, 6.5)],
  linia_pikseli: Array.from(bf.px).join(''),
  stopnie: [0, 0.2, 0.5, 1].map((u) => Array.from(pal.tablica('dzien', 'noc', u))),
  bayer: [0, 1, 2, 3].flatMap((y) => [0, 1, 2, 3].map((x) => X.bayer(x, y))),
  tryby: Object.keys(C.TRYBY), ekran: [C.wlaczanie(0, 0), C.wlaczanie(1, 0), C.wylaczanie(0.1, 0)],
}));
";

/// Ta sama klatka daje ten sam rysunek (render w kilku przeglądarkach naraz), a przemiany, kafle i palety trzymają
/// pole, jasność i kolory.
#[test]
fn style_animacji_js_sa_powtarzalne_i_trzymaja_ksztalt() {
    let skrypty = ["kreska.js", "morph.js", "crt.js", "plotno.js", "piksel.js"];
    let Some(w) = moduly_js(STYLE, &skrypty) else { return };

    let linie: Vec<Vec<[f64; 2]>> = serde_json::from_value(w["linie"].clone()).unwrap();
    assert!(linie[0] == linie[1], "to samo ziarno, inny rysunek");
    assert_eq!(linie[0].len(), linie[2].len());
    let odleglosci: Vec<f64> = linie[0]
        .iter()
        .zip(&linie[2])
        .map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
        .collect();
    let wrzenie = najwieksza(&odleglosci);
    assert!(
        wrzenie > 1.0 && wrzenie < 3.0,
        "nowe ziarno ma być widać, ale linia ta sama: {wrzenie}"
    );

    // klatka → [klatka rysunku, numer rysunku, krok]
    for (klatka, rysunek) in [
        ("0", [0, 0, 2]),
        ("7", [6, 3, 2]),
        ("8", [8, 4, 1]),
        ("23", [23, 19, 1]),
        ("24", [24, 20, 2]),
        ("26", [26, 21, 2]),
    ] {
        assert_eq!(w["ekspozycja"][klatka], json!(rysunek), "klatka {klatka}");
    }
    assert_eq!(w["rysunek"]["t"], json!(1));
    assert_eq!(w["rysunek"]["krok"], json!(2));
    assert_eq!(w["rysunek"]["id"], json!(12));

    // kwadrat 100 × 100 → koło → trójkąt 200 × 100
    let pola = liczby(&w["pola"]);
    blisko(pola[0], 10_000.0, 0.01);
    blisko(pola[1], 10_000.0, 100.0);
    blisko(pola[2], 10_000.0, 100.0);
    let promienie = liczby(&w["promienie"]);
    assert!(
        najwieksza(&promienie) - najmniejsza(&promienie) < 0.5,
        "w połowie drogi ma być koło"
    );
    blisko(liczba(&w["wyznacznik"]), 1.0, 1e-6);
    let uderzenie = liczby(&w["uderzenie"]);
    assert_eq!([uderzenie[0], uderzenie[2]], [0.0, 0.0]);
    assert!(uderzenie[1] > 0.0);
    assert_eq!(w["kolory"], json!(["#ff0000", "#0000ff", "#ffb627"]));

    assert!(najwieksza(&liczby(&w["szew"])) <= 3.0, "widać szew kafla papieru");
    blisko(liczba(&w["jasnosc_ziarna"]), 128.0, 2.0);
    let kropka = liczby(&w["kropka"]);
    assert_eq!(kropka[0], 0.0);
    blisko(kropka[1], 6.5 / 2.0 * std::f64::consts::SQRT_2, 1e-6);

    assert_eq!(w["linia_pikseli"], "22000000002200000000220000000022");
    // biel → jasnoszary → ciemnoszary → czerń
    assert_eq!(w["stopnie"], json!([[1, 0], [4, 3], [3, 4], [0, 1]]));
    let bayer = liczby(&w["bayer"]);
    assert_eq!(bayer.iter().filter(|prog| **prog < 0.5).count(), 8);
    assert_eq!(w["tryby"], json!(["crt", "vhs", "hud"]));
    assert_eq!(w["ekran"], json!([0, 1, 0.5]));
}

#[test]
fn lektor_nie_tnie_zdan_na_skrotach() {
    let program = r#"
import importlib.machinery, importlib.util, json, sys
loader = importlib.machinery.SourceFileLoader("jarvo_tts", sys.argv[1])
tts = importlib.util.module_from_spec(importlib.util.spec_from_loader("jarvo_tts", loader))
loader.exec_module(tts)
print(json.dumps([tts.podziel_zdania(tekst) for tekst in sys.argv[2:]]))
"#;
    let tekst = "Shipped on Oct. 5th, Dr. Smith said it is 42% faster! Next one.\nNew line. J. R. Tolkien.";
    let w = wynik_json(
        python()
            .args(["-c", program])
            .arg(repo().join("infra/bin/jarvo-tts"))
            .args([tekst, "  \n\n"]),
    );
    let zdania = json!([
        "Shipped on Oct. 5th, Dr. Smith said it is 42% faster!",
        "Next one.",
        "New line.",
        "J. R. Tolkien."
    ]);
    assert_eq!(w, json!([zdania, []]));
}

#[test]
fn lektor_odrzuca_szybkosc_poza_zakresem() {
    let t = Katalog::nowy();
    let w = python()
        .arg(repo().join("infra/bin/jarvo-tts"))
        .args(["Hi.", "-o", "x.wav", "--szybkosc", "3"])
        .current_dir(t.sciezka())
        .output()
        .unwrap();
    let bledy = String::from_utf8_lossy(&w.stderr);
    assert_eq!(w.status.code(), Some(2), "{bledy}");
    assert!(bledy.contains("--szybkosc: od 0.5 do 2.0"), "{bledy}");
    assert_eq!(fs::read_dir(t.sciezka()).unwrap().count(), 0, "plik mimo błędu");
}
