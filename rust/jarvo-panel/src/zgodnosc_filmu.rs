//! Trasy filmowe panelu (`/edit/…`) kontra odpowiedzi zamrożone na kodzie sprzed scalenia z `jarvo-wideo` (4810431f7).
//!
//! Każda grupa działa w osobnym procesie, w stałym katalogu `/tmp/jarvo-zgodnosc/<grupa>`, z atrapami ffmpeg, ffprobe,
//! jarvo-stt i jarvo. Atrapy zapisują argumenty, więc wzorzec obejmuje też polecenia i treść list `ffconcat`.
//! Wzorce: `tests/dane/zgodnosc-filmu/<grupa>.json`; małe przypadki pełnym tekstem, losowe (stałe ziarno) skrótem.
//!
//! - `cargo test -p jarvo-panel zgodnosc_filmu`: pierwsze przypadki każdej losowej grupy,
//! - `JARVO_ZGODNOSC=pelna`: wszystkie: 1500 projektów, 8000 ustawień koloru, 1000 nagrań mowy,
//! - `JARVO_ZGODNOSC=zapisz`: nowy wzorzec z bieżącego kodu; `JARVO_ZGODNOSC_ZRZUT=/katalog`: pełne teksty do `diff -r`.
//!
//! Powtórzenie dowodu na starym kodzie: `scripts/zgodnosc-filmu.sh`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use jarvo_fundament::przenosne::Zamek;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use url::form_urlencoded;

/// Klucz wzorca ze skrótami losowych przypadków, po kolei.
const LOSOWE: &str = "losowe";
/// Zmyślony klucz w treści recenzji; we wzorcu słowo KLUCZ.
const KLUCZ: &str = concat!("sk-ant-", "abcdefghijklmnopqrstuvwxyz0123");
const CZAS: u64 = 1_700_000_000;
/// 1×1, przezroczysty.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

const FFMPEG: &str = r#"#!/bin/sh
wpis=$(printf '%s\n' "$@"; for a; do case "$a" in *.ffconcat) echo "== $a"; cat "$a";; esac; done)
printf '%s\n\036\n' "$wpis" >> "$DOM/polecenia"
prev=; src=; for a; do [ "$prev" = -i ] && [ -z "$src" ] && src=$a; prev=$a; done
[ -f "$src.wyjscie" ] && { cat "$src.wyjscie"; cat "$src.wyjscie" >&2; }
case "$prev" in -) case "$*" in *" -f rawvideo "*|*rawvideo*) cat "$DOM/klatka";; *mjpeg*) echo "obraz $*" | cksum;; esac;; /*) echo film > "$prev";; esac
[ ! -f "$src.kod" ]
"#;
const FFPROBE: &str = r#"#!/bin/sh
for a; do :; done
cat "$a.probe" 2>/dev/null || cat "$DOM/domyslny.probe"
"#;
const STT: &str = r#"#!/bin/sh
printf '%s\n' stt "$@" >> "$DOM/polecenia"; printf '\036\n' >> "$DOM/polecenia"
prev=; for a; do [ "$prev" = --json ] && cat "$DOM/stt" > "$a"; prev=$a; done
cat "$DOM/stt"
"#;
const JARVO: &str = r#"#!/bin/sh
printf '%s\n' jarvo "$@" >> "$DOM/polecenia"; printf '\036\n' >> "$DOM/polecenia"
prev=; for a; do [ "$prev" = -o ] && echo lektor > "$a"; prev=$a; done
"#;

/// Katalog programów i narzędzi floty o nazwie spoza UTF-8; pusty poza grupą `sciezki`.
fn spoza_utf8() -> &'static OsStr {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStrExt::from_bytes(b"narzedzia\xff");
    #[cfg(not(unix))]
    OsStr::new("narzedzia")
}

fn skrot(t: &[u8]) -> String {
    jarvo_fundament::skrot::hex(&Sha256::digest(t))[..16].to_owned()
}

fn plik(p: &Path, tresc: impl AsRef<[u8]>) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, tresc).unwrap();
    ustaw_czas(p, CZAS);
}

fn ustaw_czas(p: &Path, sekundy: u64) {
    let czas = std::time::UNIX_EPOCH + std::time::Duration::from_secs(sekundy);
    let f = std::fs::File::options().write(true).open(p).unwrap();
    f.set_modified(czas).unwrap();
}

/// Pliki katalogu po nazwie: kolejność `read_dir` jest inna na tmpfs, inna na ext4.
fn po_nazwie(kat: &Path) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(kat).unwrap().map(|e| e.unwrap().path()).collect();
    l.sort_unstable();
    l
}

fn program(p: &Path, tresc: &str) {
    plik(p, tresc);
    #[cfg(unix)]
    std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

struct Proba {
    dom: PathBuf,
    film: PathBuf,
    app: Router,
    rt: tokio::runtime::Runtime,
    pelna: bool,
    zrzut: Option<PathBuf>,
    wyniki: BTreeMap<String, String>,
    losowe: Vec<String>,
}

impl Proba {
    fn nowa(dom: PathBuf) -> Self {
        for (n, t) in [
            ("ffmpeg", FFMPEG),
            ("ffprobe", FFPROBE),
            ("jarvo-stt", STT),
            ("jarvo", JARVO),
        ] {
            program(&dom.join("bin").join(n), t);
        }
        let film = dom.join("jarvo/workspaces/film");
        let probe = |w: i64, h: i64, fps: &str, s: &str, extra: Value, dzwiek: bool| {
            let mut v =
                json!({"codec_type": "video", "codec_name": "h264", "width": w, "height": h, "r_frame_rate": fps});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let mut st = if w > 0 { vec![v] } else { vec![] };
            if dzwiek {
                st.push(json!({"codec_type": "audio", "codec_name": "aac"}));
            }
            json!({"streams": st, "format": {"duration": s}}).to_string()
        };
        let hlg = json!({"color_transfer": "arib-std-b67", "color_primaries": "bt2020", "color_space": "bt2020nc"});
        for (n, p) in [
            ("a.mp4", probe(1920, 1080, "30000/1001", "10.0", json!({}), true)),
            ("b.mov", probe(1080, 1920, "25/1", "100", hlg, false)),
            (
                "Zażółć gęślą.mp4",
                probe(1280, 720, "24000/1001", "7.5", json!({"tags": {"rotate": "90"}}), true),
            ),
            ("c.webm", probe(1280, 720, "60/1", "5.5", json!({}), true)),
            ("foto.png", probe(640, 480, "25/1", "", json!({}), false)),
            ("lektor/x.mp3", probe(0, 0, "", "33.3", json!({}), true)),
            ("muzyka tła.mp3", probe(0, 0, "", "61.25", json!({}), true)),
            ("whoosh.wav", probe(0, 0, "", "0.7", json!({}), true)),
        ] {
            plik(&film.join(n), format!("tresc {n}"));
            plik(&film.join(format!("{n}.probe")), p);
        }
        plik(&dom.join("domyslny.probe"), probe(0, 0, "", "3.0", json!({}), true));
        plik(&dom.join("stt"), "{}");
        let klatka: Vec<u8> = (0u32..1_600_000)
            .map(|i| ((i / 6 * 7) ^ (i % 6 * 41) ^ (i >> 9)) as u8)
            .collect();
        plik(&dom.join("klatka"), klatka);
        let wtyczka = dom.join("plugins/jarvo-hq/dashboard");
        plik(&wtyczka.join("dzwieki/katalog.json"), "{}");
        plik(&wtyczka.join("dzwieki/x.mp3"), "dźwięk");
        let look = |g: Value| json!({"do_czego": "próba", "grade": g}).to_string();
        plik(
            &wtyczka.join("looki/cieply.json"),
            look(
                json!({"ekspozycja": 0.2, "balans": [1.1, 1, 0.9], "krzywe": {"master": [[0, 0], [0.5, 0.55], [1, 1]]}}),
            ),
        );
        plik(
            &wtyczka.join("looki/zimny-kino.json"),
            look(json!({"saturation": -20, "srodek": [1, 1.05, 1.1], "odcienie": {"niebieski": 30}})),
        );
        plik(
            &wtyczka.join("looki/filmowy.cube"),
            "TITLE \"f\"\nLUT_3D_SIZE 2\n0 0 0.05\n0.9 0 0\n0 0.9 0\n0.9 0.95 0\n0 0 0.9\n0.9 0 0.9\n0 0.9 0.9\n1 0.95 0.9\n",
        );
        let app = crate::media::router(dom.clone())
            .merge(crate::kolor::router(dom.clone()))
            .merge(crate::eksport::router(dom.clone()));
        let tryb = std::env::var("JARVO_ZGODNOSC").unwrap_or_default();
        Self {
            film,
            app,
            rt: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
            pelna: tryb == "pelna" || tryb == "zapisz",
            zrzut: std::env::var_os("JARVO_ZGODNOSC_ZRZUT").map(PathBuf::from),
            wyniki: BTreeMap::new(),
            losowe: Vec::new(),
            dom,
        }
    }

    fn f(&self, n: &str) -> String {
        self.film.join(n).to_str().unwrap().to_owned()
    }

    /// Bez chwil i losowych nazw: czasy epoki, identyfikatory zadań i katalogi robocze.
    fn bez_losu(&self, t: &str) -> String {
        static LOS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"\b1[789]\d{8}(\.\d+)?\b|\b[0-9a-f]{12}\b|"z[0-9a-f]{10}"|glos-[0-9a-f]+|jarvo-kolor-[^/\s]*?\.raw|nagranie-[\d-]+"#).unwrap()
        });
        let t = t.replace(self.dom.to_str().unwrap(), "DOM").replace(KLUCZ, "KLUCZ");
        LOS.replace_all(&t, "LOS").into_owned()
    }

    fn popros(&self, metoda: &str, uri: &str, cialo: impl Into<Vec<u8>>) -> String {
        let z = Request::builder()
            .method(metoda)
            .uri(uri)
            .body(Body::from(cialo.into()))
            .unwrap();
        let (kod, b) = self.rt.block_on(async {
            let o = self.app.clone().oneshot(z).await.unwrap();
            (o.status().as_u16(), to_bytes(o.into_body(), usize::MAX).await.unwrap())
        });
        let t = std::str::from_utf8(&b).map_or_else(|_| format!("bajty {}", skrot(&b)), |t| self.bez_losu(t));
        format!("{metoda} {} -> {kod} {t}\n", uri.split('?').next().unwrap())
    }

    fn post(&self, uri: &str, cialo: &Value) -> String {
        self.popros("POST", uri, cialo.to_string())
    }

    fn get(&self, uri: &str, pary: &[(&str, &str)]) -> String {
        let q = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pary)
            .finish();
        self.popros("GET", &format!("{uri}?{q}"), "")
    }

    /// Zadanie w tle aż do końca: ostatni widok.
    fn zadanie(&self, uri: &str, cialo: &Value) -> String {
        let z = Request::post(uri).body(Body::from(cialo.to_string())).unwrap();
        let (kod, mut widok) = self.rt.block_on(async {
            let o = self.app.clone().oneshot(z).await.unwrap();
            let kod = o.status().as_u16();
            (kod, to_bytes(o.into_body(), usize::MAX).await.unwrap())
        });
        while let Ok(v) = serde_json::from_slice::<Value>(&widok)
            && let Some(id) = v.get("id").and_then(Value::as_str)
            && v.get("ended").is_none()
        {
            std::thread::sleep(std::time::Duration::from_millis(3));
            let z = Request::get(format!("/edit/job/{id}")).body(Body::empty()).unwrap();
            widok = self.rt.block_on(async {
                to_bytes(self.app.clone().oneshot(z).await.unwrap().into_body(), usize::MAX)
                    .await
                    .unwrap()
            });
        }
        format!("{uri} -> {kod} {}\n", self.bez_losu(&String::from_utf8_lossy(&widok)))
    }

    /// Polecenia uruchomione od ostatniego odczytu, w stałej kolejności (część biegnie równolegle).
    fn polecenia(&self) -> String {
        let p = self.dom.join("polecenia");
        let t = std::fs::read_to_string(&p).unwrap_or_default();
        let _ = std::fs::remove_file(&p);
        let mut l: Vec<&str> = t.split("\n\u{1e}\n").filter(|x| !x.is_empty()).collect();
        l.sort_unstable();
        self.bez_losu(&l.join("\n--\n"))
    }

    /// Treść plików katalogu.
    fn pliki(&self, kat: &Path) -> String {
        let mut out = Vec::new();
        let mut stos = vec![kat.to_owned()];
        while let Some(d) = stos.pop() {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stos.push(p);
                } else {
                    let t = std::fs::read(&p).unwrap_or_default();
                    let t = if p.extension().is_some_and(|x| x == "cube") {
                        format!(
                            "{} {}",
                            String::from_utf8_lossy(&t).lines().next().unwrap_or(""),
                            skrot(&t)
                        )
                    } else {
                        self.bez_losu(&String::from_utf8_lossy(&t))
                    };
                    out.push(format!("== {}\n{t}\n", p.strip_prefix(kat).unwrap().display()));
                }
            }
        }
        out.sort_unstable();
        out.concat()
    }

    fn wynik(&mut self, nazwa: &str, tekst: String) {
        self.zrzuc(nazwa, &tekst);
        assert!(
            self.wyniki.insert(nazwa.to_owned(), tekst).is_none(),
            "{nazwa} drugi raz"
        );
    }

    fn zrzuc(&self, nazwa: &str, tekst: &str) {
        if let Some(d) = &self.zrzut {
            let d = d.join(self.dom.file_name().unwrap());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("{}.txt", nazwa.replace('/', "_"))), tekst).unwrap();
        }
    }

    /// Kolejny losowy przypadek: we wzorcu tylko skrót.
    fn losowy(&mut self, tekst: String) {
        let s = skrot(tekst.as_bytes())[..8].to_owned();
        self.zrzuc(&format!("{:04}", self.losowe.len()), &tekst);
        self.losowe.push(s);
    }

    fn ile(&self, szybko: usize, pelna: usize) -> usize {
        if self.pelna { pelna } else { szybko }
    }

    fn sprawdz(self, grupa: &str) {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/dane/zgodnosc-filmu")
            .join(format!("{grupa}.json"));
        if std::env::var("JARVO_ZGODNOSC").is_ok_and(|v| v == "zapisz") {
            let mut m: Map<String, Value> = self.wyniki.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
            if !self.losowe.is_empty() {
                m.insert(LOSOWE.to_owned(), self.losowe.chunks(12).map(|x| x.join(" ")).collect());
            }
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, serde_json::to_string_pretty(&m).unwrap() + "\n").unwrap();
            return;
        }
        let wzor: Map<String, Value> = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        let losowe = wzor.get(LOSOWE).and_then(Value::as_array).into_iter().flatten();
        let losowe: Vec<&str> = losowe.flat_map(|x| x.as_str().unwrap().split(' ')).collect();
        let inne: Vec<usize> = (0..self.losowe.len())
            .filter(|&i| losowe.get(i) != Some(&self.losowe[i].as_str()))
            .collect();
        assert!(
            inne.is_empty(),
            "{} z {} losowych przypadków inaczej niż przed scaleniem: {inne:?}",
            inne.len(),
            self.losowe.len()
        );
        let zle: Vec<String> = self
            .wyniki
            .iter()
            .filter(|(k, v)| wzor.get(*k).and_then(Value::as_str) != Some(v))
            .map(|(k, v)| {
                format!(
                    "## {k}\nbyło: {}\njest: {v}",
                    wzor.get(k).and_then(Value::as_str).unwrap_or("(brak wzorca)")
                )
            })
            .collect();
        assert!(
            zle.is_empty(),
            "{} z {} inaczej niż przed scaleniem:\n{}",
            zle.len(),
            self.wyniki.len(),
            zle.join("\n")
        );
    }
}

/// Uruchamia grupę w osobnym procesie z własnym otoczeniem; ten sam test w potomku robi właściwą pracę.
fn grupa(nazwa: &str, przypadki: fn(&mut Proba)) {
    let dom = Path::new("/tmp/jarvo-zgodnosc").join(nazwa);
    if std::env::var_os("DOM").is_some_and(|d| d == dom.as_os_str()) {
        let mut p = Proba::nowa(dom);
        przypadki(&mut p);
        return p.sprawdz(nazwa);
    }
    std::fs::create_dir_all("/tmp/jarvo-zgodnosc").unwrap();
    let _zamek = Zamek::new(&dom.with_extension("zamek"), true)
        .zajmij(&mut || Ok(()))
        .unwrap();
    let _ = std::fs::remove_dir_all(&dom);
    std::fs::create_dir_all(dom.join("tmp")).unwrap();
    let bin = dom.join("bin");
    let katalogi: [PathBuf; 4] = [dom.join(spoza_utf8()), bin.clone(), "/usr/bin".into(), "/bin".into()];
    let sciezka = std::env::join_paths(katalogi).unwrap();
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", &format!("zgodnosc_filmu::{nazwa}"), "--nocapture"])
        .env_clear();
    for k in ["JARVO_ZGODNOSC", "JARVO_ZGODNOSC_ZRZUT", "RUST_BACKTRACE"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    let wynik = c
        .env("DOM", &dom)
        .env("HOME", &dom)
        .env("PATH", sciezka)
        .env("JARVO_NARZEDZIA", dom.join(spoza_utf8()))
        .env("TMPDIR", dom.join("tmp"))
        .env("TZ", "UTC")
        .env("JARVO_DATA_DIR", dom.join("jarvo"))
        .env("JARVO_BIN", bin.join("jarvo"))
        .env("JARVO_KOLOR_CACHE", dom.join("lut"))
        .env("JARVO_WIDEO_KODER", "cpu")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert!(
        wynik.status.success(),
        "{}{}",
        String::from_utf8_lossy(&wynik.stdout),
        String::from_utf8_lossy(&wynik.stderr)
    );
    let _ = std::fs::remove_dir_all(&dom);
}

// ------------------------------------------------------------------------------------------------- losowe dane

struct Los(u64);

impl Los {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
    fn szansa(&mut self, p: usize) -> bool {
        self.n(100) < p
    }
    /// Liczba z krokiem 1/1000: suwaki edytora nie dają gęstszych.
    fn f(&mut self, a: f64, b: f64) -> f64 {
        ((a + (b - a) * (self.n(1 << 20) as f64 / f64::from(1u32 << 20))) * 1000.0).round() / 1000.0
    }
    fn z<T: Clone>(&mut self, l: &[T]) -> T {
        l[self.n(l.len())].clone()
    }
    /// Zwykle z zakresu, czasem granica, liczba całkowita, tekst albo zła wartość.
    fn liczba(&mut self, a: f64, b: f64) -> Value {
        match self.n(24) {
            0 => json!(a),
            1 => json!(b),
            2 => json!(a as i64),
            3 => json!(b as i64),
            4 => json!(a - 1.0),
            5 => json!(b * 3.0 + 1.0),
            6 => json!(format!(" {} ", self.f(a, b))),
            7 => json!("1_0"),
            8 => Value::Null,
            9 => json!(true),
            10 => json!("zła"),
            11 => json!(0),
            _ => json!(self.f(a, b)),
        }
    }
    fn tekst(&mut self) -> String {
        let n = 1 + self.n(6);
        let l = [
            "Ala", "ma", "kota", "i", "psa.", "yyy", "<b>&\"x'", "że", "GPT", "4", "–", "Hej,", "😀",
        ];
        (0..n).map(|_| self.z(&l)).collect::<Vec<_>>().join(" ")
    }
    fn opcje(&mut self, m: &mut Map<String, Value>, p: usize, zakresy: &[(&str, f64, f64)]) {
        for (k, a, b) in zakresy {
            if self.szansa(p) {
                let v = self.liczba(*a, *b);
                m.insert((*k).to_owned(), v);
            }
        }
    }
    fn grade(&mut self) -> Value {
        if self.szansa(3) {
            return self.z(&[Value::Null, json!([]), json!("x"), json!({})]);
        }
        let mut m = Map::new();
        if self.szansa(50) {
            let n = self.z(&["cieply", "zimny-kino", "filmowy", "nie-ma", "Zła nazwa"]);
            let sila = self.liczba(0.0, 1.0);
            m.insert(
                "look".into(),
                self.z(&[
                    json!(n),
                    json!({"nazwa": n}),
                    json!({"nazwa": n, "sila": sila}),
                    json!({"nazwa": n, "sila": 1}),
                ]),
            );
        }
        self.opcje(
            &mut m,
            25,
            &[
                ("brightness", -100.0, 100.0),
                ("contrast", -100.0, 100.0),
                ("saturation", -100.0, 100.0),
                ("temperature", -100.0, 100.0),
                ("ekspozycja", -3.0, 3.0),
                ("odcien", -100.0, 100.0),
                ("pivot", 0.2, 0.8),
                ("gestosc", -100.0, 100.0),
                ("vibrance", -100.0, 100.0),
                ("skora", 0.0, 1.0),
            ],
        );
        if self.szansa(30) {
            m.insert("wejscie".into(), json!(self.z(&["rec709", "hlg", "pq", "log", "x"])));
        }
        for (k, a, b) in [
            ("balans", 0.5, 2.0),
            ("cienie", -0.2, 0.2),
            ("srodek", 0.5, 2.0),
            ("swiatla", 0.5, 2.0),
        ] {
            if self.szansa(20) {
                let n = if self.szansa(90) { 3 } else { 2 };
                m.insert(k.into(), (0..n).map(|_| self.liczba(a, b)).collect());
            }
        }
        if self.szansa(40) {
            let mut kr = Map::new();
            for k in ["master", "r", "g", "b"] {
                if self.szansa(50) {
                    let mut p = vec![json!([self.z(&[json!(0), json!(0.0)]), self.liczba(0.0, 1.0)])];
                    for _ in 0..self.n(4) {
                        p.push(json!([self.f(0.0, 1.0), self.liczba(0.0, 1.0)]));
                    }
                    p.push(json!([
                        self.z(&[json!(1), json!(1.0)]),
                        self.z(&[json!(1), json!(1.0), json!(0.9)])
                    ]));
                    kr.insert(k.into(), Value::Array(p));
                }
            }
            m.insert("krzywe".into(), Value::Object(kr));
        }
        for (pole, klucze) in [
            (
                "odcienie",
                &[
                    ("czerwien", -100.0, 100.0),
                    ("pomarancz", -100.0, 100.0),
                    ("zielen", -100.0, 100.0),
                    ("niebieski", -100.0, 100.0),
                    ("magenta", -100.0, 100.0),
                ][..],
            ),
            (
                "wykonczenie",
                &[
                    ("poswiata", 0.0, 1.0),
                    ("deband", 0.0, 1.0),
                    ("winieta", 0.0, 1.0),
                    ("ostrosc", -1.0, 1.0),
                    ("ziarno", 0.0, 1.0),
                ][..],
            ),
        ] {
            if self.szansa(30) {
                let mut o = Map::new();
                self.opcje(&mut o, 45, klucze);
                m.insert(pole.into(), Value::Object(o));
            }
        }
        Value::Object(m)
    }

    fn projekt(&mut self, f: &dyn Fn(&str) -> String) -> Value {
        let mut p = Map::new();
        if self.szansa(90) {
            let (w, h) = self.z(&[(1920, 1080), (1080, 1920), (3840, 2160), (720, 720), (641, 361)]);
            let fps = self.liczba(1.0, 60.0);
            p.insert(
                "canvas".into(),
                self.z(&[
                    json!({"w": w, "h": h, "fps": 30}),
                    json!({"w": w, "h": h, "fps": fps}),
                    json!({"w": w, "h": format!("{h}")}),
                ]),
            );
        }
        let mut klipy = Vec::new();
        for i in 0..1 + self.n(4) {
            let mut c = Map::new();
            let src = if self.szansa(2) {
                "nie-ma.mp4"
            } else {
                self.z(&["a.mp4", "a.mp4", "b.mov", "Zażółć gęślą.mp4", "foto.png", "c.webm"])
            };
            let a = self.f(0.0, 4.0);
            let a = if self.szansa(30) { a.floor() } else { a };
            c.insert("src".into(), json!(f(src)));
            c.insert(
                "in".into(),
                if a == a.floor() && self.szansa(50) {
                    json!(a as i64)
                } else {
                    json!(a)
                },
            );
            if self.szansa(94) {
                let d = if self.szansa(3) { -1.0 } else { self.f(0.2, 4.0) };
                c.insert("out".into(), json!(a + d));
            }
            if self.szansa(60) {
                c.insert("id".into(), json!(format!("c{i}")));
            }
            if self.szansa(30) {
                c.insert("label".into(), json!(self.tekst()));
            }
            self.opcje(
                &mut c,
                35,
                &[
                    ("speed", 0.25, 4.0),
                    ("volume", 0.0, 2.0),
                    ("fx", 0.0, 1.0),
                    ("fy", 0.0, 1.0),
                    ("zoom", 1.0, 3.0),
                    ("fadeIn", 0.0, 3.0),
                    ("fadeOut", 0.0, 3.0),
                ],
            );
            for (k, l) in [
                ("fit", &["cover", "blur", "contain", "x"][..]),
                ("voice", &["lekki", "sredni", "mocny", "x"][..]),
            ] {
                if self.szansa(40) {
                    c.insert(k.into(), json!(self.z(l)));
                }
            }
            if self.szansa(15) {
                c.insert("muted".into(), json!(true));
            }
            if self.szansa(40) {
                c.insert("color".into(), self.grade());
            }
            if self.szansa(40) {
                c.insert("transition".into(), json!({"type": self.z(&["fade", "blur", "wipeleft", "slideup", "nie"]), "dur": self.liczba(0.1, 3.0)}));
            }
            klipy.push(Value::Object(c));
        }
        if self.szansa(25) && klipy.len() > 1 && klipy[0]["out"].is_number() {
            // Ciąg dalszy tego samego ujęcia.
            let mut c = klipy[0].clone();
            c["in"] = klipy[0]["out"].clone();
            c["out"] = json!(klipy[0]["out"].as_f64().unwrap() + 1.0);
            klipy[1] = c;
        }
        p.insert("clips".into(), Value::Array(klipy));
        let mut teksty = Vec::new();
        for _ in 0..self.n(4) {
            let (s, t) = (self.f(0.0, 5.0), self.tekst());
            let mut m = Map::new();
            m.insert("start".into(), json!(s));
            m.insert("end".into(), json!(s + self.f(0.0, 3.0)));
            if self.szansa(60) {
                m.insert(
                    "words".into(),
                    t.split(' ')
                        .enumerate()
                        .map(|(i, x)| json!([i as f64 * 0.3, i as f64 * 0.3 + 0.2, x]))
                        .collect(),
                );
            }
            m.insert("text".into(), json!(t));
            for (k, l) in [("hl", 40), ("cap", 50)] {
                if self.szansa(l) {
                    m.insert(k.into(), json!(true));
                }
            }
            self.opcje(&mut m, 40, &[("size", 10.0, 200.0), ("x", 0.0, 1.0), ("y", 0.0, 1.0)]);
            teksty.push(Value::Object(m));
        }
        p.insert("texts".into(), Value::Array(teksty));
        let mut dzwiek = Vec::new();
        for i in 0..self.n(4) {
            let mut m = Map::new();
            let a = self.f(0.0, 2.0);
            m.insert(
                "src".into(),
                json!(f(self.z(&["lektor/x.mp3", "muzyka tła.mp3", "whoosh.wav", "a.mp4"]))),
            );
            m.insert("in".into(), json!(a));
            m.insert("out".into(), json!(a + self.f(0.1, 20.0)));
            m.insert("id".into(), json!(format!("a{i}")));
            self.opcje(
                &mut m,
                40,
                &[
                    ("start", 0.0, 3.0),
                    ("volume", 0.0, 2.0),
                    ("fadeIn", 0.0, 3.0),
                    ("fadeOut", 0.0, 3.0),
                ],
            );
            for (k, l) in [
                ("label", &["Lektor", "Muzyka", "efekt x", ""][..]),
                ("rola", &["muzyka", "mowa", "efekt", "x"][..]),
                ("voice", &["lekki", "mocny"][..]),
            ] {
                if self.szansa(30) {
                    m.insert(k.into(), json!(self.z(l)));
                }
            }
            dzwiek.push(Value::Object(m));
        }
        p.insert("audio".into(), Value::Array(dzwiek));
        if self.szansa(50) {
            p.insert(
                "sciszanie".into(),
                json!({"wlacz": self.szansa(70), "db": self.liczba(6.0, 24.0)}),
            );
        }
        if self.szansa(40) {
            p.insert(
                "notes".into(),
                json!([{"text": self.tekst(), "t": self.liczba(0.0, 9.0), "done": self.szansa(50)}, {"text": " "}, 5]),
            );
        }
        if self.szansa(30) {
            let mut bloki = Vec::new();
            for _ in 0..1 + self.n(3) {
                let s = self.f(0.0, 6.0);
                bloki.push(json!({"start": s, "end": s + self.f(0.0, 4.0), "x": self.liczba(0.0, 1.0), "warstwa": self.z(&["tyl", "przod"]),
                    "kamera": {"ruch": self.z(&["najazd", "odjazd", "przesuniecie", "brak"]), "sila": self.liczba(0.05, 1.0), "krzywa": self.z(&["plynnie", "uderzenie"]), "kierunek": self.z(&["lewo", "gora"])},
                    "slowa": (0..self.n(4)).map(|_| json!({"tekst": self.tekst(), "t": self.liczba(0.0, 2.0), "waga": self.liczba(0.0, 3.0), "z": self.liczba(0.3, 3.0)})).collect::<Vec<_>>()}));
            }
            p.insert(
                "typo".into(),
                json!({"bloki": bloki, "kamera": {"styl": self.z(&["brak", "spokojna", "dynamiczna"])}}),
            );
        }
        Value::Object(p)
    }

    /// Słowa jak z jarvo-stt: chwile z milisekundami, przerwy, wtrącenia, końce zdań.
    fn slowa(&mut self, ile: usize) -> (Value, f64) {
        let l = [
            "Ala",
            "ma",
            "kota.",
            "i",
            "yyy",
            "eee",
            "że",
            "GPT",
            "4",
            "A",
            "dwa",
            "Hej,",
            "ale",
            "niesamowicie",
            "Konstantynopolitańczykowianeczka",
            "the",
            "Hej,\n",
        ];
        let mut t = self.f(0.0, 1.0);
        let w = (0..ile)
            .map(|_| {
                let (a, d) = (t, self.f(0.02, 0.6));
                t = a
                    + d
                    + if self.szansa(20) {
                        self.f(0.0, 2.0)
                    } else {
                        self.f(-0.02, 0.05)
                    };
                json!([
                    (a * 1000.0).round() / 1000.0,
                    ((a + d) * 1000.0).round() / 1000.0,
                    self.z(&l)
                ])
            })
            .collect();
        (w, t)
    }
}

fn eksport(p: &Proba, projekt: &Value) -> Value {
    let teksty = projekt["texts"].as_array().map_or(&[][..], Vec::as_slice);
    let slowa: Map<String, Value> = teksty
        .iter()
        .enumerate()
        .map(|(i, t)| {
            (
                i.to_string(),
                vec![PNG; t["words"].as_array().map_or(0, Vec::len)].into(),
            )
        })
        .collect();
    json!({"path": p.f("a.mp4"), "project": projekt, "texts": vec![PNG; teksty.len()], "karaoke": slowa})
}

fn nle(p: &Proba, film: &str, format: &str, projekt: &Value) -> String {
    p.post(
        "/edit/nle",
        &json!({"path": film, "project": projekt, "format": format}),
    )
}

// ------------------------------------------------------------------------------------------------- grupy

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn projekty() {
    grupa("projekty", |p| {
        let mowa: Vec<Value> =
            "Dzień dobry wam. A dziś yyy zrobimy film o kotach, bo koty są super! Koniec tego odcinka."
                .split(' ')
                .enumerate()
                .map(|(i, s)| json!([i as f64 * 0.37, i as f64 * 0.37 + 0.3, s]))
                .collect();
        plik(&p.film.join("a.mowa.json"), json!({"v": 2, "words": mowa}).to_string());
        plik(
            &p.film.join("a.mp4.wyjscie"),
            (0..40)
                .map(|i| format!("lavfi.astats.Overall.RMS_level=-{}.5\n", 40 + i % 13))
                .collect::<String>(),
        );
        let mut r = Los(0xdead_beef_1234);
        for i in 0..p.ile(40, 1500) {
            let pr = r.projekt(&|n| p.f(n));
            let mut t = String::new();
            for f in ["fcpxml", "otio", "srt", "vtt", "rozdzialy"] {
                t += &p.post("/edit/nle", &json!({"path": p.f("a.mp4"), "project": pr, "format": f}));
            }
            if i % 5 == 0 {
                t += &p.post(
                    "/edit/nle",
                    &json!({"path": p.f("a.mp4"), "project": pr, "format": "folder", "kopie": i % 10 == 0}),
                );
            }
            t += &p.zadanie("/edit/export", &eksport(p, &pr));
            t += &p.polecenia();
            let nle = p.film.join("a-nle");
            t += &p.pliki(&nle);
            let _ = std::fs::remove_dir_all(nle);
            for e in po_nazwie(&p.film) {
                let n = e.file_name().unwrap().to_str().unwrap();
                if n.starts_with("a.") && !["a.mp4", "a.mp4.probe", "a.mp4.wyjscie", "a.mowa.json"].contains(&n) {
                    t += &format!("== {n}\n{}", p.bez_losu(&std::fs::read_to_string(&e).unwrap()));
                    std::fs::remove_file(e).unwrap();
                }
            }
            let _ = std::fs::remove_file(p.film.join("a-edycja.mp4"));
            p.losowy(t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn kolor() {
    grupa("kolor", |p| {
        let mut r = Los(0x1234_5678_9abc);
        for i in 0..p.ile(120, 8000) {
            let g = r.grade();
            let mut t = p.post("/edit/kolor-przyblizenie", &json!({"grade": g}));
            if i % 20 == 0 {
                let (src, c) = (p.f(r.z(&["a.mp4", "b.mov", "foto.png"])), r.f(0.0, 9.0));
                t += &p.post(
                    "/edit/kolor-klatka",
                    &json!({"src": src, "t": c, "bok": r.z(&[320, 720, 1920]), "grade": g}),
                );
                t += &p.post("/edit/kolor-scopes", &json!({"src": src, "t": c, "grade": g}));
                t += &p.polecenia();
            }
            p.losowy(t);
        }
        let lut = p.pliki(&p.dom.join("lut"));
        if p.pelna {
            p.wynik("tablice", skrot(lut.as_bytes()));
        }
        p.wynik("looki", p.get("/edit/kolor-looki", &[]));
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn mowa() {
    grupa("mowa", |p| {
        let mut r = Los(0xabc_def1_2345);
        for _ in 0..p.ile(40, 1000) {
            let ile = r.n(60);
            let (w, koniec) = r.slowa(ile);
            let cisze: String = (0..r.n(8))
                .map(|_| {
                    let a = r.f(0.0, koniec);
                    format!(
                        "[x] silence_start: {a}\n[x] silence_end: {} | silence_duration: 1\n",
                        a + r.f(0.0, 1.5)
                    )
                })
                .collect();
            plik(&p.film.join("c.webm.wyjscie"), cisze);
            plik(&p.dom.join("stt"), json!({"words": w}).to_string());
            let mut t = p.zadanie("/edit/speech", &json!({"src": p.f("c.webm"), "force": true}));
            t += &p.get("/edit/speech", &[("src", &p.f("c.webm"))]);
            t += &p.get("/edit/srt", &[("path", &p.f("c.auto.srt"))]);
            t += &std::fs::read_to_string(p.film.join("c.auto.srt")).unwrap_or_default();
            t += &p.post(
                "/edit/napisy",
                &json!({"words": w, "fps": r.z(&[24.0, 29.97, 60.0]), "pion": r.szansa(50), "karaoke": r.szansa(30),
                "ciecia": (0..r.n(8)).map(|_| r.f(0.0, koniec)).collect::<Vec<_>>()}),
            );
            t += &p.polecenia();
            p.losowy(t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn dzwiek() {
    grupa("dzwiek", |p| {
        let film = p.f("a.mp4");
        for (i, tempo) in [
            json!("1e30"),
            json!("-1e30"),
            json!("+10%"),
            json!("inf"),
            json!("-inf"),
            json!("1e309"),
            json!("nan"),
            json!(""),
            json!("%"),
            json!(" -7.5 % "),
            json!("1_0"),
            json!("x"),
            json!(5),
            json!(2.5),
            json!(1e1),
            json!(true),
            Value::Null,
            json!("99999999999999999999"),
            json!("70"),
        ]
        .into_iter()
        .enumerate()
        {
            let t = p.post(
                "/edit/lektor",
                &json!({"path": film, "text": "Ala ma kota", "tempo": tempo}),
            ) + &p.polecenia();
            p.wynik(&format!("tempo-{i:02} {tempo}"), t);
        }
        for (i, w) in [
            "-20.4", "nie", "1_0", "-1e30", "1e30", "inf", "-inf", "nan", "1e400", "-0.5", "٣",
        ]
        .into_iter()
        .enumerate()
        {
            let n = format!("k{i}.wav");
            plik(&p.film.join(&n), "x");
            plik(
                &p.film.join(format!("{n}.wyjscie")),
                format!("lavfi.astats.Overall.RMS_level=-31.6\nlavfi.astats.Overall.RMS_level={w}\n"),
            );
            let t = p.get("/edit/klucz", &[("path", &p.f(&n))]) + &p.get("/edit/klucz", &[("path", &p.f(&n))]);
            p.wynik(&format!("klucz {w}"), t);
        }
        for (i, c) in [
            "\"abc\"",
            "\"0.9\"",
            "[1]",
            "{\"a\":1}",
            "[]",
            "null",
            "true",
            "0.5",
            "0.05",
            "1e400",
            "NaN",
            "\"nan\"",
            "123456789012345678901234567890",
        ]
        .into_iter()
        .enumerate()
        {
            let n = format!("r{i}.wav");
            plik(&p.film.join(&n), "x");
            plik(&p.dom.join("stt"), format!("linia\n{{\"czesc\": {c}, \"x\": 1}}\n"));
            let pary = [("path", p.f(&n))];
            let t = p.get("/edit/rola", &[("path", &pary[0].1)]) + &p.get("/edit/rola", &[("path", &pary[0].1)]);
            p.wynik(&format!("rola {c}"), t);
        }
        let kat = p.dom.join("plugins/jarvo-hq/dashboard/dzwieki");
        for (i, k) in [
            "[1]",
            "5",
            "null",
            "{zepsuty",
            "{}",
            "{\"dzwieki\": [123]}",
            "{\"dzwieki\": \"abc\"}",
            "{\"dzwieki\": {\"a\": 1}}",
            "{\"dzwieki\": {}}",
            "{\"dzwieki\": true}",
            "{\"dzwieki\": 7}",
            "{\"dzwieki\": [{\"id\": \"x\", \"plik\": \"x.mp3\"}, 5], \"role\": [1], \"kategorie\": \"k\"}",
            "{\"dzwieki\": [5, {\"id\": \"x\", \"plik\": \"x.mp3\"}]}",
            "{\"dzwieki\": [{\"id\": \"x\", \"plik\": \"../looki/cieply.json\"}]}",
            "{\"dzwieki\": [{\"id\": \"x\", \"plik\": 1.50}]}",
            "{\"dzwieki\": [{\"id\": 1}, {\"id\": \"x\"}]}",
            "{\"dzwieki\": [{\"id\": \"x\", \"plik\": \"brak.mp3\"}]}",
        ]
        .into_iter()
        .enumerate()
        {
            plik(&kat.join("katalog.json"), k);
            let mut t = p.get("/edit/dzwieki", &[]) + &p.get("/edit/dzwiek-plik", &[("id", "x")]);
            t += &p.post("/edit/dzwiek", &json!({"path": film, "id": "x"}));
            let _ = std::fs::remove_dir_all(p.film.join("dzwieki"));
            p.wynik(&format!("biblioteka-{i:02} {k}"), t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn looki() {
    grupa("looki", |p| {
        let src = p.f("a.mp4");
        let kat = p.dom.join("plugins/jarvo-hq/dashboard/looki");
        let ksztalty = [
            "[1]",
            "[]",
            "5",
            "\"x\"",
            "null",
            "{}",
            "{zepsuty",
            "{\"grade\": 5}",
            "{\"grade\": [1]}",
            "{\"grade\": \"a\"}",
            "{\"grade\": []}",
            "{\"grade\": {}}",
            "{\"grade\": {\"saturation\": \"x\"}}",
            "{\"grade\": {\"contrast\": 20, \"look\": {\"nazwa\": \"cieply\"}}}",
        ];
        for (i, k) in ksztalty.into_iter().enumerate() {
            plik(&kat.join(format!("l{i}.json")), k);
            let g = json!({"look": {"nazwa": format!("l{i}"), "sila": 0.5}, "contrast": 10});
            let mut t = String::new();
            for u in ["przyblizenie", "klatka", "scopes", "pomiar", "auto"] {
                t += &p.post(
                    &format!("/edit/kolor-{u}"),
                    &json!({"src": src, "t": 1, "in": 1, "out": 2, "grade": g}),
                );
            }
            t += &p.post("/edit/kolor-dopasuj", &json!({"wzor": {"src": src, "in": 0, "out": 1}, "ujecia": [{"id": "c1", "src": p.f("c.webm"), "in": 0, "out": 1, "grade": g}]}));
            t += &p.zadanie(
                "/edit/export",
                &json!({"path": src, "project": {"clips": [{"src": src, "in": 0, "out": 1, "color": g}]}}),
            );
            p.polecenia();
            p.wynik(&format!("look-{i:02} {k}"), t);
        }
        for (n, k) in [
            ("zly", "LUT_3D_SIZE 2\n0 0 0\n"),
            (
                "dobry",
                "LUT_3D_SIZE 2\r\n0 0 0\r\n1 0 0\r\n0 1 0\r\n1 1 0\r\n0 0 1\r\n1 0 1\r\n0 1 1\r\n1 1 1\r\n",
            ),
        ] {
            plik(&kat.join(format!("{n}.cube")), k);
            let t = p.post(
                "/edit/kolor-przyblizenie",
                &json!({"grade": {"look": {"nazwa": n, "sila": 0.5}}}),
            );
            p.wynik(&format!("cube {n}"), t);
        }
        plik(&kat.join("stary.json"), "{\"grade\": {\"contrast\": 20}}");
        let stary = std::time::UNIX_EPOCH - std::time::Duration::from_secs(86400);
        std::fs::File::options()
            .write(true)
            .open(kat.join("stary.json"))
            .unwrap()
            .set_modified(stary)
            .unwrap();
        for u in ["klatka", "scopes"] {
            p.post(
                &format!("/edit/kolor-{u}"),
                &json!({"src": src, "t": 1, "grade": {"look": {"nazwa": "stary", "sila": 0.5}}}),
            );
        }
        p.zadanie("/edit/export", &json!({"path": src, "project": {"clips": [{"src": src, "in": 0, "out": 1, "color": {"look": {"nazwa": "stary", "sila": 0.5}}}]}}));
        let t = p.polecenia();
        p.wynik("look sprzed 1970", t);
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn nauka() {
    grupa("nauka", |p| {
        let kat = p.dom.join("jarvo/state/edytor/looki");
        let naucz = |p: &Proba| {
            p.post(
                "/edit/kolor-naucz",
                &json!({"path": p.f("a.mp4"), "src": p.f("c.webm"), "in": 0, "out": 2, "nazwa": "Mój Look 1"}),
            )
        };
        let zwykla = naucz(p);
        let kat = if kat.is_dir() {
            kat
        } else {
            szukaj(&p.dom.join("jarvo"), "moj-look-1.json")
                .unwrap()
                .parent()
                .unwrap()
                .to_owned()
        };
        p.wynik("zwykła", zwykla + &p.pliki(&kat));
        std::fs::create_dir(kat.join("katalog.json")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/nie/ma/tego", kat.join("zerwane.json")).unwrap();
        let t = naucz(p);
        p.wynik("wpisy niebędące plikami", t);
        for (i, k) in [
            "[1]",
            "5",
            "{zepsuty",
            "{\"grade\": 5}",
            "{\"grade\": [1]}",
            "{\"grade\": []}",
            "{}",
        ]
        .into_iter()
        .enumerate()
        {
            plik(&kat.join("a.json"), k);
            let t = naucz(p) + &p.pliki(&kat);
            p.wynik(&format!("sąsiad-{i} {k}"), t);
        }
        p.polecenia();
    });
}

fn szukaj(kat: &Path, nazwa: &str) -> Option<PathBuf> {
    std::fs::read_dir(kat).ok()?.flatten().find_map(|e| {
        let p = e.path();
        if p.is_dir() {
            szukaj(&p, nazwa)
        } else {
            p.ends_with(nazwa).then_some(p)
        }
    })
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn ksztalty() {
    grupa("ksztalty", |p| {
        let film = p.f("a.mp4");
        let klip = json!({"src": film, "in": 0, "out": 2, "id": "c1"});
        // Projekt o złych kształtach.
        for (i, pr) in [
            json!([]),
            json!("x"),
            json!(5),
            json!({}),
            json!({"clips": {}}),
            json!({"clips": [5]}),
            json!({"clips": [null]}),
            json!({"canvas": 5, "clips": [klip]}),
            json!({"canvas": {"w": "x"}, "clips": [klip]}),
            json!({"clips": [klip], "texts": 5}),
            json!({"clips": [klip], "texts": [5]}),
            json!({"clips": [klip], "audio": "ab"}),
            json!({"clips": [klip], "audio": [[]]}),
            json!({"clips": [klip], "typo": 5}),
            json!({"clips": [klip], "typo": {"bloki": 5}}),
            json!({"clips": [klip], "typo": {"bloki": [5]}}),
            json!({"clips": [klip], "typo": {"bloki": [{"start": 0, "end": 1, "slowa": 5}]}}),
            json!({"clips": [klip], "sciszanie": 5}),
            json!({"clips": [klip], "notes": 5}),
            json!({"clips": [klip], "notes": {"a": 1}}),
            json!({"clips": [{"src": film, "in": "x", "out": 2}]}),
            json!({"clips": [{"src": film, "in": 5, "out": 2}]}),
            json!({"clips": [{"src": 5, "in": 0, "out": 2}]}),
            json!({"clips": [{"src": film, "in": 0, "out": 2, "transition": 5}]}),
            json!({"clips": [{"src": film, "in": 0, "out": 2, "transition": {"type": "fade", "dur": "x"}}]}),
            json!({"clips": [klip], "texts": [{"start": 0, "end": 1, "text": "a", "words": 5}]}),
            json!({"clips": [klip], "texts": [{"start": 0, "end": 1, "text": "a b", "words": [[0, 1], 5]}]}),
            json!({"clips": vec![klip.clone(); 201]}),
            json!({"clips": [klip], "zKodu": 5}),
            json!({"clips": [{"src": film, "in": 0, "out": 2, "fps": 0, "speed": "1e400"}]}),
        ]
        .into_iter()
        .enumerate()
        {
            let t = nle(p, &film, "fcpxml", &pr)
                + &nle(p, &film, "otio", &pr)
                + &p.zadanie("/edit/export", &json!({"path": film, "project": pr, "texts": []}));
            p.polecenia();
            p.wynik(&format!("projekt-{i:02}"), t);
        }
        // Katalogu na tablice kolorów nie da się założyć.
        let _ = std::fs::remove_dir_all(p.dom.join("lut"));
        plik(&p.dom.join("lut"), "");
        let pr = json!({"clips": [{"src": film, "in": 0, "out": 1, "color": {"ekspozycja": 0.5}}]});
        let mut t = nle(p, &film, "folder", &pr)
            + &nle(p, &film, "fcpxml", &pr)
            + &p.zadanie("/edit/export", &json!({"path": film, "project": pr}));
        t += &p.post(
            "/edit/kolor-klatka",
            &json!({"src": film, "t": 1, "grade": {"ekspozycja": 0.5}}),
        );
        p.wynik("zajęty katalog tablic", t);
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn mowa_obok() {
    grupa("mowa_obok", |p| {
        let film = p.f("a.mp4");
        let klip = json!({"src": film, "in": 0, "out": 2, "id": "c1"});
        // Mowa obok filmu z wartościami spoza JSON.
        for (i, m) in [
            "{\"words\": [[0, NaN, \"kot\"], [0.5, 1, \"ma\"]]}",
            "{\"words\": [[0, 0.4, \"kot\"], [0.5, 1, \"ma\"]], \"x\": NaN}",
            "{\"words\": [[0, 0.4, \"kot\"]], \"x\": Infinity}",
            "null",
            "[]",
            "{zepsuty",
            "{\"words\": 5}",
            "{\"words\": [5]}",
            "{\"words\": [[0, 0.4]]}",
        ]
        .into_iter()
        .enumerate()
        {
            plik(&p.film.join("a.mowa.json"), m);
            let pr = json!({"clips": [klip]});
            let t = nle(p, &film, "otio", &pr)
                + &nle(p, &film, "rozdzialy", &pr)
                + &p.get("/edit/speech", &[("src", &film)]);
            let t = t + &p.bez_losu(&std::fs::read_to_string(p.film.join("a.otio")).unwrap());
            p.wynik(&format!("mowa-{i} {m}"), t);
        }
        std::fs::remove_file(p.film.join("a.mowa.json")).unwrap();
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn sciezki() {
    grupa("sciezki", |p| {
        let kat = p.dom.join(spoza_utf8());
        for n in ["ffmpeg", "jarvo-stt"] {
            std::fs::create_dir_all(&kat).unwrap();
            std::fs::rename(p.dom.join("bin").join(n), kat.join(n)).unwrap();
        }
        plik(&p.dom.join("stt"), "{\"czesc\": 0.9}");
        let film = p.f("a.mp4");
        let sam = [("path", film.as_str())];
        for (n, t) in [
            ("klucz", p.get("/edit/klucz", &sam)),
            ("rola", p.get("/edit/rola", &sam)),
            (
                "bez efektów",
                p.post("/edit/efekt", &json!({"path": film, "rodzaj": "?"})),
            ),
        ] {
            let t = t + &p.polecenia();
            p.wynik(n, t);
        }
        for n in ["venv-earshot/bin/python", "earshot/earshot/forge/sfx.py"] {
            plik(&kat.join(n), "");
        }
        let t = p.post("/edit/efekt", &json!({"path": film, "rodzaj": "?"}));
        p.wynik("efekty", t);
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn chwile() {
    grupa("chwile", |p| {
        // Napisy z chwilami, których nie da się zamienić na klatki.
        let slowa = json!([[0, 1, "kot"]]);
        for (i, c) in [
            json!({"words": slowa, "ciecia": [1e308]}),
            json!({"words": [[1e40, 1e40, "kot"]]}),
            json!({"words": [[0, 1e308, "kot"]]}),
            json!({"words": [[1e20, 1.1e20, "kot"], [2e20, 2.1e20, "ma"]]}),
            json!({"words": [[-1e19, 0, "kot"]], "ciecia": [1e19]}),
            json!({"words": [[0, "nan", "a"], ["inf", 2, "b"]]}),
            json!({"words": [["nan", 1, "a"], [0, 2, "b"]], "ciecia": ["inf"]}),
            json!({"words": [[0, "inf", "a"], ["nan", 2, "b"]]}),
            json!({"words": [[0, "nan", "yyy"]], "ciecia": ["nan"]}),
            json!({"words": [], "ciecia": ["nan"]}),
            json!({"words": slowa, "fps": "nan"}),
            json!({"words": slowa, "fps": 500}),
            json!({"words": slowa, "fps": "x"}),
            json!({"words": [5]}),
            json!({"words": [[0]]}),
            json!({"words": {"a": 1}}),
            json!({"words": ["01a"]}),
            json!({"words": [{}]}),
        ]
        .into_iter()
        .enumerate()
        {
            let t = p.post("/edit/napisy", &c);
            p.wynik(&format!("napisy-{i:02}"), t);
        }
        for (i, s) in [
            "99999999999999999999:00:00,000 --> 99999999999999999999:00:01,000\nx",
            "00:00:00,000 --> 00:00:01,000\na\n\n999999999999999999999999999999999999999999:00:00,0 --> 00:00:01,0\nx",
            "00:00:01,000 --> 00:00:00,000\nx",
            "0:0:0.5 --> 0:0:1.50\n<b>a</b>\nb",
            "a --> b\nx",
            "",
            "00:00:00,123456789012345678901 --> 00:00:01,000\nx",
        ]
        .into_iter()
        .enumerate()
        {
            plik(&p.film.join("n.srt"), s);
            let t = p.get("/edit/srt", &[("path", &p.f("n.srt"))]);
            p.wynik(&format!("srt-{i}"), t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn sonda() {
    grupa("sonda", |p| {
        let film = p.f("a.mp4");
        // Wyjście ffprobe o nieznanym kształcie.
        for (i, o) in [
            "{\"streams\": {\"a\": 1}}",
            "[1]",
            "{\"streams\": [5]}",
            "zepsute",
            "{\"streams\": [{\"codec_type\": \"video\", \"r_frame_rate\": \"a/b\", \"width\": 1, \"height\": 1}]}",
        ]
        .into_iter()
        .enumerate()
        {
            let muzyka = p.dom.join("jarvo/knowledge/wideo/muzyka");
            let (v, m) = (p.f(&format!("p{i}.mp4")), muzyka.join(format!("p{i}.mp3")));
            let m = m.to_str().unwrap();
            for n in [v.as_str(), m] {
                plik(Path::new(n), "x");
                plik(Path::new(&format!("{n}.probe")), o);
            }
            // panel układa pliki od najnowszych; przy równych czasach decydowałaby kolejność `read_dir`
            for (k, x) in po_nazwie(&p.film).into_iter().filter(|x| x.is_file()).enumerate() {
                ustaw_czas(&x, CZAS + k as u64);
            }
            let mut t = p.post("/edit/wyodrebnij", &json!({"path": film, "src": v}))
                + &p.get("/edit/muzyka", &[])
                + &p.get("/edit/media", &[("path", m)])
                + &p.get("/edit/info", &[("path", &v)]);
            for u in ["klatka", "pomiar", "auto"] {
                t += &p.post(
                    &format!("/edit/kolor-{u}"),
                    &json!({"src": v, "t": 1, "in": 0, "out": 1}),
                );
            }
            t += &p.post("/edit/glos-tlo", &json!({"src": v, "in": 0, "out": 1}));
            t += &nle(p, &film, "fcpxml", &json!({"clips": [{"src": v, "in": 0, "out": 1}]}));
            p.polecenia();
            std::fs::remove_dir_all(muzyka).unwrap();
            p.wynik(&format!("ffprobe-{i} {o}"), t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn tresc() {
    grupa("tresc", |p| {
        let film = p.f("a.mp4");
        // Treść żądania, której serde_json sam nie przyjmie albo przyjmuje inaczej.
        for (i, c) in [
            format!(r#"{{"path": "{film}", "text": "a \ud83d b"}}"#),
            format!(r#"{{"path": "{film}", "text": "a \ud83d\ude00 b", "tempo": NaN}}"#),
            format!(r#"{{"path": "{film}", "text": "a", "tempo": Infinity}}"#),
            format!(r#"{{"path": "{film}", "text": 1.50, "tempo": 1e1}}"#),
            format!(r#"{{"path": "{film}", "text": 123456789012345678901234567890}}"#),
            format!(r#"{{"path": "{film}", "text": "a", "\udc00": 1}}"#),
            format!(r#"{{"path": "{film}", "text": "a￾b"}}"#),
            "[1]".to_owned(),
            String::new(),
            "{".to_owned(),
            format!("\u{feff}{{\"path\": \"{film}\", \"text\": \"bom\"}}"),
        ]
        .into_iter()
        .enumerate()
        {
            let t = p.popros("POST", "/edit/lektor", c) + &p.polecenia();
            p.wynik(&format!("tresc-{i:02}"), t);
        }
    });
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "atrapy programów i ścieżki wzorców są linuksowe")]
fn recenzja() {
    grupa("recenzja", |p| {
        let film = p.f("a.mp4");
        plik(&p.dom.join("plugins/jarvo-wiedza/plugin.yaml"), "name: wiedza\n");
        plik(
            &p.dom.join("jarvo/state/wiedza-agenci.json"),
            json!({"jarvo-wideo": {"short": "Kadr", "orzeczenia": "orzeczenia/kadr"}}).to_string(),
        );
        std::fs::create_dir_all(p.dom.join("jarvo/knowledge")).unwrap();
        let data = Regex::new(r"\b20\d\d-\d\d-\d\d\b|zapis=\d+").unwrap();
        let mut r = Los(0x1357_9bdf);
        let powody = [
            "Muzyka ciszej pod mową.",
            "muzyka  ciszej pod mową",
            "Łagodne przejścia",
            "Hasło: tajne1234",
            "Napis: „duży” [x], #1",
            KLUCZ,
            "Napis (×7)",
            "ZAŻÓŁĆ gęślą",
            "",
        ];
        for i in 0..40 {
            let po =
                json!([{"id": "c1", "src": film, "in": 0, "out": 2}, {"id": "c2", "src": film, "in": 1, "out": 3}]);
            plik(
                &p.film.join("a.edycja.json"),
                json!({"rev": i, "clips": po}).to_string(),
            );
            let el = json!({"c1": {"id": "c1", "src": film, "in": 0, "out": 2}});
            let zmiany = json!({"wersja": 1, "zmiany": [{"id": "z1", "op": r.z(&["tnij", "kolor"]), "powod": r.z(&powody), "kto": "a", "status": "nowa",
                "przed": {"clips": {"el": {"c1": {"id": "c1", "src": film, "in": 0, "out": 1}}, "ids": ["c1", "c2"]}}, "po": {"clips": {"el": el, "ids": ["c1", "c2"]}}}, 5]});
            plik(&p.film.join("a.zmiany.json"), zmiany.to_string());
            let d = r.z(&["zostaw", "popraw", "odrzuc", "odrzuc", "nie"]);
            let t = p.post("/edit/zmiana", &json!({"path": film, "id": r.z(&["z1", "z1", "z1", "z2"]), "decyzja": d, "notatka": r.z(&["", "za głośno", "x"])}));
            let t = t
                + &p.get("/edit/zmiana", &[("path", &film), ("id", "z1")])
                + &std::fs::read_to_string(p.film.join("a.edycja.json")).unwrap();
            let t = data.replace_all(&p.bez_losu(&t), "LOS").into_owned();
            p.wynik(&format!("{i:02}"), t);
        }
        let t = p.pliki(&p.dom.join("jarvo/knowledge")) + &p.pliki(&p.film);
        p.wynik("skarbiec", data.replace_all(&t, "LOS").into_owned());
    });
}
