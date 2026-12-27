//! Strażnik kluczy zgód: odczyty, kopie i wysyłka miejsc poufnych.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), wiersze 4067-4743. Bez Pythona i PyO3.

pub(crate) use crate::kasowanie::{
    KodPowloki, MAX_ZAGNIEZDZEN, POWLOKI, PS_Z_WARTOSCIA, cele_windows, kod_powloki, kod_powloki_windows, parametr_ps,
    skrot_ps, wartosc_opcji,
};
use jarvo_fundament::wspolne::wartosc_lub;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use serde_json::Value;

use jarvo_fundament::json::dumps;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system;

use crate::klucze::{Miejsca, nazwa_poufna};
use crate::powloka::{
    Arg, Jezyk, KLUCZOWE, KOD_PYTHONA, MAX_POLECENIA, NAGLOWKI, ODGLOB, PRZYPISANIE, Polecenie, Slowo, Zmienne, windows,
};

pub(crate) const RADA_KLUCZA: &str = "użyj klucza bez wypisywania go (w tym samym poleceniu `set -a; . plik.env; set +a; program` albo narzędzie, które samo bierze swój klucz, jak ssh, git, gh czy adb), a właścicielowi podaj nazwę zmiennej, nie jej wartość";
pub(crate) const DRZEWO: &str = "w czytanym drzewie";

pub(crate) const KL_WYPISUJACE: &[&str] = &[
    "cat", "tac", "nl", "head", "tail", "less", "more", "most", "view", "strings", "xxd", "od", "hexdump", "hd",
    "base64", "base32", "basenc", "uuencode", "grep", "egrep", "fgrep", "zgrep", "rgrep", "rg", "ag", "ack", "sed",
    "awk", "gawk", "mawk", "nawk", "cut", "sort", "uniq", "diff", "diff3", "sdiff", "comm", "paste", "join", "fold",
    "fmt", "pr", "column", "rev", "expand", "unexpand", "iconv", "jq", "yq", "bat", "batcat", "vim", "vi", "nvim",
    "nano", "emacs", "ed", "ex", "sqlite3", "openssl", "dd", "look", "zcat", "zless", "zmore", "tr", "split", "csplit",
    "xclip", "xsel", "wl-copy", "pbcopy", "clip",
];

pub(crate) const KL_KOPIUJACE: &[&str] = &[
    "cp", "mv", "install", "scp", "rsync", "rclone", "tar", "bsdtar", "zip", "7z", "7za", "gzip", "bzip2", "xz",
    "zstd", "lz4", "pigz",
];

pub(crate) const KL_GREPY: &[&str] = &["grep", "egrep", "fgrep", "zgrep", "rgrep", "rg", "ag", "ack"];

pub(crate) const KL_WEJSCIE_DOZWOLONE: &[&str] = &[
    "gh", "docker", "podman", "ssh-add", "npm", "pnpm", "yarn", "vault", "op", "kubectl", "helm", "gcloud", "aws",
    "az", "heroku", "vercel", "netlify", "wrangler", "flyctl", "doctl", "source", ".",
];

pub(crate) static KL_OPCJE: LazyLock<HashMap<&'static str, (&'static str, Vec<&'static str>)>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    let grep = (
        "efmABCDd",
        vec![
            "--regexp",
            "--file",
            "--max-count",
            "--after-context",
            "--before-context",
            "--context",
            "--include",
            "--exclude",
            "--exclude-dir",
            "--exclude-from",
            "--label",
            "--binary-files",
            "--devices",
            "--directories",
        ],
    );
    m.insert("grep", grep.clone());
    m.insert(
        "rg",
        (
            "efgmtTABCjMrE",
            vec![
                "--regexp",
                "--file",
                "--glob",
                "--iglob",
                "--type",
                "--type-not",
                "--max-count",
                "--after-context",
                "--before-context",
                "--context",
                "--threads",
                "--max-columns",
                "--replace",
                "--max-depth",
                "--ignore-file",
                "--pre",
                "--sort",
                "--sortr",
                "--encoding",
                "--engine",
                "--type-add",
                "--max-filesize",
                "--path-separator",
                "--colors",
            ],
        ),
    );
    let ag = (
        "GgABCm",
        vec![
            "--ignore",
            "--ignore-dir",
            "--file-search-regex",
            "--after",
            "--before",
            "--context",
            "--max-count",
            "--depth",
        ],
    );
    m.insert("ag", ag.clone());
    m.insert("sed", ("efl", vec!["--expression", "--file", "--line-length"]));
    let awk = ("fvF", vec!["--file", "--assign", "--field-separator"]);
    m.insert("awk", awk.clone());
    m.insert("head", ("nc", vec!["--lines", "--bytes"]));
    m.insert("tail", ("ncs", vec!["--lines", "--bytes", "--pid", "--sleep-interval"]));
    m.insert(
        "cut",
        (
            "bcdf",
            vec![
                "--bytes",
                "--characters",
                "--delimiter",
                "--fields",
                "--output-delimiter",
            ],
        ),
    );
    m.insert(
        "sort",
        (
            "kotST",
            vec![
                "--key",
                "--output",
                "--field-separator",
                "--temporary-directory",
                "--buffer-size",
            ],
        ),
    );
    m.insert("jq", ("fL", vec!["--from-file", "--indent", "--arg", "--argjson"]));
    m.insert("xxd", ("cglso", vec!["--cols", "--groupsize", "--len", "--seek"]));
    m.insert("od", ("AjNtw", Vec::new()));
    m.insert("base64", ("w", vec!["--wrap"]));
    m.insert("strings", ("nt", vec!["--bytes", "--radix", "--encoding"]));
    m.insert(
        "diff",
        (
            "CUDLIFx",
            vec!["--label", "--exclude", "--exclude-from", "--ignore-matching-lines"],
        ),
    );
    m.insert("sqlite3", ("", vec!["-cmd", "-separator", "-newline", "-nullvalue"]));
    m.insert("egrep", grep.clone());
    m.insert("fgrep", grep.clone());
    m.insert("zgrep", grep.clone());
    m.insert("rgrep", grep);
    m.insert("ack", ag);
    m.insert("gawk", awk.clone());
    m.insert("mawk", awk.clone());
    m.insert("nawk", awk);
    m.insert("zcat", ("", Vec::new()));
    m
});

pub(crate) const KL_PY_CZYTA: &[&str] = &["read_text", "read_bytes"];
pub(crate) const KL_PY_KOPIUJE: &[&str] = &["copy", "copy2", "copyfile", "copytree", "move"];
pub(crate) const KL_PY_CZYTA_PLIK: &[&str] = &[
    "dotenv_values",
    "loadtxt",
    "genfromtxt",
    "read_csv",
    "read_json",
    "load_workbook",
    "connect",
    "fromfile",
];

pub(crate) const WZOR_KL_OBCY_CZYTA: &str = r"readFileSync|readFile\b|createReadStream|Bun\.file|Deno\.read(?:Text)?File|File\.read|IO\.read|file_get_contents|fopen|slurp|copyFile|cpSync|\bopen\s*\(|File\.open|<\$?\w*>";
pub(crate) static KL_OBCY_CZYTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_KL_OBCY_CZYTA).expect("wzór odczytu w obcym kodzie"));

// Stałe powłoki z sekcji kasowania (wiersze 1885-1889); do połączenia z `crate::kasowanie`.
pub(crate) static PYTHON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:python|pypy|py)(?:\d+(?:\.\d+)*)?w?(?:\n)?\z").expect("wzór Pythona"));
const JEZYKI_NODE: &[&str] = &["-e", "--eval", "-p", "--print"];
const JEZYKI_BUN: &[&str] = &["-e", "--eval", "-p", "--print"];
const JEZYKI_DENO: &[&str] = &["eval"];
const JEZYKI_PERL: &[&str] = &["-e", "-E"];
const JEZYKI_RUBY: &[&str] = &["-e"];
const JEZYKI_PHP: &[&str] = &["-r"];
pub(crate) static INNE_JEZYKI: LazyLock<HashMap<&'static str, &'static [&'static str]>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("node", JEZYKI_NODE);
    m.insert("bun", JEZYKI_BUN);
    m.insert("deno", JEZYKI_DENO);
    m.insert("perl", JEZYKI_PERL);
    m.insert("ruby", JEZYKI_RUBY);
    m.insert("php", JEZYKI_PHP);
    m
});

static ADD_FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\*\*\* Add File:\s*(.+?)\s*$").expect("wzór nagłówka Add File"));
static SOCAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:FILE|OPEN|GOPEN|READLINE):([^,]+)").expect("wzór socat"));
static CURL_URLENC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^=@]*@([^\n]+)\n?\z").expect("wzór --data-urlencode"));
static CURL_FORM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^=]*=[@<]([^;]+)").expect("wzór -F"));
static CUT_ENV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\\/])(?:\.env(?:\.[\w.-]+)?|[^\\/]*\.env)(?:\n)?\z").expect("wzór nazw plików env")
});
static ZDALNY1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^/\\:]+:").expect("wzór zdalnej ścieżki"));
static ZDALNY2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:[\\/]").expect("wzór dysku Windows"));
static TAR_TRYB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]+\z").expect("wzór trybu tar"));
static FLAGA_C: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-[a-zA-Z]*c\z").expect("wzór flagi -c"));
static FLAGA_E: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-[a-zA-Z]*[eE]\z").expect("wzór flagi -e"));
static MEDIA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:MEDIA:|file://)([^\s"'<>]+)"#).expect("wzór MEDIA/file"));

#[derive(Clone, Debug, Default)]
pub(crate) struct Odczyt {
    pub program: String,
    pub miejsce: String,
    pub pokaz: String,
}

type KluczMiejsc = (Vec<String>, Vec<String>);
type MapaMiejsc = HashMap<KluczMiejsc, Arc<Miejsca>>;
static MIEJSCA_KLUCZY: LazyLock<Mutex<MapaMiejsc>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn bez_powtorzen(lista: Vec<String>) -> Vec<String> {
    let mut wynik = Vec::new();
    for x in lista {
        if !wynik.contains(&x) {
            wynik.push(x);
        }
    }
    wynik
}

fn miejsca_kluczy() -> Arc<Miejsca> {
    let mut domy = crate::kasowanie::domy();
    domy.extend(crate::klucze::domy());
    let domy = bez_powtorzen(domy);
    let home = crate::kontekst::hermes_home();
    let korzen = crate::sciezki::korzen_danych(&home);
    let korzen_tekst = tekst_sciezki(&korzen);
    let sejfy = bez_powtorzen(crate::klucze::sejfy(Some(&korzen_tekst)));
    let klucz = (domy, sejfy);
    let mut cache = MIEJSCA_KLUCZY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = cache.get(&klucz) {
        return Arc::clone(m);
    }
    if cache.len() > 16 {
        cache.clear();
    }
    let m = Arc::new(Miejsca::new(klucz.0.clone(), klucz.1.clone()));
    cache.insert(klucz, Arc::clone(&m));
    m
}

fn ma_odglob(s: &str) -> bool {
    s.chars().any(|ch| ODGLOB.iter().any(|pair| pair.0 == ch))
}

fn bez_koncowych_ukosnikow(s: &str) -> &str {
    s.trim_end_matches(['\\', '/'])
}

fn ostatni_skladnik(s: &str) -> String {
    s.rsplit(['\\', '/']).next().unwrap_or("").to_owned()
}

fn przytnij_wnetrze(t: &str, od: usize) -> String {
    let znaki: Vec<char> = t.chars().collect();
    let koniec = znaki.len().saturating_sub(1);
    if od >= koniec {
        String::new()
    } else {
        znaki[od..koniec].iter().collect()
    }
}

fn wycinek<T: Clone>(v: &[T], od: usize, do_: usize) -> Vec<T> {
    let od = od.min(v.len());
    let do_ = do_.min(v.len());
    if od >= do_ { Vec::new() } else { v[od..do_].to_vec() }
}

fn zglos(wynik: &mut Vec<Odczyt>, kto: &str, miejsca: Vec<(String, String)>) {
    for (miejsce, pokaz) in miejsca {
        wynik.push(Odczyt {
            program: kto.to_owned(),
            miejsce,
            pokaz,
        });
    }
}

fn podmien_home(s: &str, dom: &str) -> String {
    let reszta = if let Some(r) = s.strip_prefix("$HOME") {
        r
    } else if let Some(r) = s.strip_prefix("${HOME}") {
        r
    } else {
        return s.to_owned();
    };
    if reszta.is_empty() || reszta == "\n" || reszta.starts_with('/') || reszta.starts_with('\\') {
        format!("{dom}{reszta}")
    } else {
        s.to_owned()
    }
}

pub(crate) fn kl_literaly(tekst: &str) -> Vec<&str> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = Vec::new();
    let mut p = 0usize;
    while p < znaki.len() {
        let (b0, otwarcie) = znaki[p];
        if otwarcie != '\'' && otwarcie != '"' && otwarcie != '`' {
            p += 1;
            continue;
        }
        let mut q = p + 1;
        let mut sukces: Option<(usize, usize)> = None;
        while q < znaki.len() {
            let dlugosc = q - p - 1;
            if dlugosc > 300 {
                break;
            }
            let ch = znaki[q].1;
            if ch == '\'' || ch == '"' || ch == '`' || ch == '\n' {
                if ch == otwarcie && (1..=300).contains(&dlugosc) {
                    sukces = Some((q, znaki[q].0));
                }
                break;
            }
            q += 1;
        }
        if let Some((q_end, b1)) = sukces {
            wynik.push(&tekst[b0 + 1..b1]);
            p = q_end + 1;
        } else {
            p += 1;
        }
    }
    wynik
}

pub(crate) fn kl_sciezki(arg: &Arg, cwd: Option<&str>, dom: &str) -> Vec<String> {
    let Some(tekst) = arg.tekst.as_deref() else {
        return Vec::new();
    };
    if tekst.is_empty() {
        return Vec::new();
    }
    if ma_odglob(tekst) {
        return match crate::powloka::sciezki_celu(tekst, cwd, dom) {
            Some(sc) if !sc.is_empty() => sc.into_iter().skip(1).collect(),
            _ => Vec::new(),
        };
    }
    match crate::sciezki::realna(tekst, cwd, true, Some(dom)) {
        Some(r) if !r.is_empty() => vec![r],
        _ => Vec::new(),
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Filtr<'a> {
    pub drzewo: bool,
    pub ukryte: bool,
    pub wyklucz: &'a [String],
    pub wyklucz_kat: &'a [String],
    pub tylko: &'a [String],
}

impl<'a> Filtr<'a> {
    fn pliki() -> Self {
        Self {
            drzewo: false,
            ukryte: true,
            wyklucz: &[],
            wyklucz_kat: &[],
            tylko: &[],
        }
    }

    fn drzewo() -> Self {
        Self {
            drzewo: true,
            ukryte: true,
            wyklucz: &[],
            wyklucz_kat: &[],
            tylko: &[],
        }
    }
}

pub(crate) fn kl_poufne(arg: &Arg, cwd: Option<&str>, dom: &str, mk: &Miejsca, filtr: &Filtr) -> Vec<(String, String)> {
    let mut wynik = Vec::new();
    let sciezki = kl_sciezki(arg, cwd, dom);
    if sciezki.is_empty()
        && let Some(p) = arg.plaski().filter(|s| !s.is_empty())
    {
        let tekst = arg.tekst.as_deref().unwrap_or("");
        if !ma_odglob(tekst) {
            let nazwa = ostatni_skladnik(bez_koncowych_ukosnikow(&p));
            if nazwa_poufna(&nazwa) {
                wynik.push((format!("plik {nazwa}"), p));
            }
        }
    }
    for s in sciezki {
        let mut opis = mk.poufna(&s).filter(|x| !x.is_empty());
        if opis.is_none()
            && filtr.drzewo
            && Path::new(&s).is_dir()
            && let Some(w) = mk
                .zawiera(&s, filtr.ukryte, filtr.wyklucz, filtr.wyklucz_kat, filtr.tylko)
                .filter(|x| !x.is_empty())
        {
            opis = Some(format!("{w} {DRZEWO}"));
        }
        if let Some(opis) = opis {
            wynik.push((opis, s));
        }
    }
    wynik
}

pub(crate) fn kl_krotkie(teksty: &[Option<String>]) -> String {
    let mut wynik = String::new();
    for t in teksty {
        if let Some(t) = t
            && !t.is_empty()
            && t.starts_with('-')
            && !t.starts_with("--")
            && t.chars().count() > 1
        {
            wynik.push_str(&t[1..]);
        }
    }
    wynik
}

pub(crate) fn kl_wartosci(argi: &[Arg], nazwy: &[&str]) -> Vec<String> {
    let mut wynik = Vec::new();
    for (i, a) in argi.iter().enumerate() {
        let t = a.plaski().unwrap_or_default();
        for &n in nazwy {
            let nast = argi.get(i + 1).and_then(|x| x.plaski());
            if t.as_str() == n
                && let Some(nast) = nast
            {
                wynik.push(nast);
            } else if n.starts_with("--") {
                let pref = format!("{n}=");
                if t.starts_with(pref.as_str()) {
                    wynik.push(t[pref.len()..].to_owned());
                }
            } else if n.chars().count() == 2 && t.starts_with(n) && t.chars().count() > 2 && !t.starts_with("--") {
                wynik.push(t.chars().skip(n.chars().count()).collect());
            }
        }
    }
    wynik
}

pub(crate) fn kl_podstawienia(
    slowo: &Slowo,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
    do_zmiennej: bool,
) {
    for (rodzaj, t) in &slowo.czesci {
        if *rodzaj != 'x' || t.starts_with("$'") || t.starts_with("$\"") {
            continue;
        }
        let wnetrze = if t.starts_with('`') {
            przytnij_wnetrze(t, 1)
        } else {
            przytnij_wnetrze(t, 2)
        };
        kl_terminal(
            &wnetrze,
            cwd,
            dom,
            mk,
            wynik,
            gl + 1,
            do_zmiennej && !t.starts_with(">("),
        );
    }
}

pub(crate) fn kl_terminal(
    polecenie: &str,
    cwd0: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
    do_zmiennej: bool,
) {
    kl_kod((polecenie, Jezyk::Powloka), cwd0, dom, mk, wynik, gl, do_zmiennej);
}

fn kl_kod(
    (polecenie, jezyk): (&str, Jezyk),
    cwd0: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
    do_zmiennej: bool,
) {
    if gl > MAX_ZAGNIEZDZEN || polecenie.chars().count() > MAX_POLECENIA {
        return;
    }
    let w_powloce = jezyk == Jezyk::Powloka;
    let rozebrane = match jezyk {
        Jezyk::Powloka => crate::powloka::rozbierz(polecenie).map(|(p, _)| p),
        Jezyk::Cmd => windows::rozbierz_cmd(polecenie),
        Jezyk::PowerShell => {
            kl_metody_ps(polecenie, cwd0, dom, mk, wynik);
            windows::rozbierz_powershell(polecenie)
        }
    };
    let Ok(polecenia) = rozebrane else {
        return;
    };
    let mut cwd: Option<String> = cwd0.map(str::to_owned);
    let mut zmienne: Zmienne = HashMap::new();
    zmienne.insert("PWD".to_owned(), cwd.clone());
    let jedno_slowo = |slowo: &Slowo, wartosci: &[&str]| -> bool {
        slowo.czesci.len() == 1 && slowo.czesci[0].0 == 'u' && wartosci.contains(&slowo.czesci[0].1.as_str())
    };
    for p in &polecenia {
        let do_zmiennej = do_zmiennej || p.do_zmiennej;
        let mut slowa = p.slowa.clone();
        let mut przypisania: Vec<Slowo> = Vec::new();
        while w_powloce && !slowa.is_empty() {
            let przypisanie = {
                let cz = &slowa[0].czesci;
                !cz.is_empty() && cz[0].0 == 'u' && PRZYPISANIE.is_match(&cz[0].1)
            };
            if !przypisanie {
                break;
            }
            przypisania.push(slowa.remove(0));
        }
        while !slowa.is_empty() && (jedno_slowo(&slowa[0], KLUCZOWE) || jedno_slowo(&slowa[0], &["{", "}"][..])) {
            if jedno_slowo(&slowa[0], NAGLOWKI) {
                slowa.clear();
                break;
            }
            slowa.remove(0);
        }
        for s in &przypisania {
            kl_podstawienia(s, cwd.as_deref(), dom, mk, wynik, gl, true);
        }
        let mut prog = String::new();
        if slowa.is_empty() {
            for s in &przypisania {
                let Some(cz0) = s.czesci.first() else {
                    continue;
                };
                let surowy = cz0.1.as_str();
                if let Some(caps) = PRZYPISANIE.captures(surowy) {
                    let c0 = caps.get(0).unwrap();
                    let c1 = caps.get(1).unwrap();
                    let end = c0.end();
                    let plus = c0.as_str().ends_with("+=");
                    let mut czesci: Vec<(char, String)> = vec![('u', surowy[end..].to_owned())];
                    czesci.extend(s.czesci.iter().skip(1).cloned());
                    let reszta = Slowo { czesci };
                    let wartosc = if plus {
                        None
                    } else {
                        crate::powloka::plaski(&reszta, &zmienne, dom)
                    };
                    zmienne.insert(c1.as_str().to_owned(), wartosc);
                }
            }
        } else {
            let nazwa = crate::powloka::plaski(&slowa[0], &zmienne, dom);
            let nazwa_ok = nazwa.as_deref().filter(|s| !s.is_empty());
            prog = match nazwa_ok {
                Some(n) => crate::kasowanie::nazwa_programu(n),
                None => "?".to_owned(),
            };
            let do_zm = do_zmiennej
                || matches!(
                    prog.as_str(),
                    "export" | "declare" | "local" | "readonly" | "typeset" | "env" | "eval" | "source" | "."
                );
            // cmd i PowerShell oddają treść nawiasów jako osobne polecenia
            for s in slowa.iter().filter(|_| w_powloce) {
                kl_podstawienia(s, cwd.as_deref(), dom, mk, wynik, gl, do_zm);
            }
            let mut argi: Vec<Arg> = Vec::new();
            for s in slowa.iter().skip(1) {
                argi.extend(crate::powloka::argumenty(s, &zmienne, dom));
            }
            windows::przejscie(jezyk, &mut prog, &mut argi);
            if nazwa_ok.is_some() {
                kl_polecenie(
                    Wejscie {
                        prog: &prog,
                        argi: &argi,
                        p,
                    },
                    cwd.as_deref(),
                    dom,
                    mk,
                    wynik,
                    gl,
                    do_zmiennej,
                );
            }
            if matches!(prog.as_str(), "cd" | "pushd") && matches!(p.lacznik.as_str(), "" | ";" | "&&" | "||" | "\n") {
                if argi.is_empty() {
                    // `cd` bez celu w cmd tylko wypisuje katalog
                    if jezyk != Jezyk::Cmd {
                        cwd = crate::sciezki::realna(dom, None, false, None);
                    }
                } else {
                    cwd = match crate::powloka::sciezki_arg(&argi[0], cwd.as_deref(), dom) {
                        Some(v) if v.len() == 1 => Some(v[0].clone()),
                        _ => None,
                    };
                }
                zmienne.insert("PWD".to_owned(), cwd.clone());
                if jezyk == Jezyk::PowerShell && cwd.is_some() {
                    // metoda .NET może czytać plik z nowego katalogu: `cd ~/.ssh; [IO.File]::ReadAllText("$PWD/x")`
                    kl_metody_ps(polecenie, cwd.as_deref(), dom, mk, wynik);
                }
            } else if matches!(prog.as_str(), "export" | "declare" | "typeset" | "local" | "readonly")
                || (jezyk == Jezyk::Cmd && prog == "set")
            {
                for x in &argi {
                    let p_tekst = x.plaski().unwrap_or_default();
                    if let Some(caps) = PRZYPISANIE.captures(&p_tekst) {
                        let c0 = caps.get(0).unwrap();
                        let c1 = caps.get(1).unwrap();
                        let end = c0.end();
                        let plus = c0.as_str().ends_with("+=");
                        let wartosc = if plus { None } else { Some(p_tekst[end..].to_owned()) };
                        zmienne.insert(c1.as_str().to_owned(), wartosc);
                    }
                }
            }
        }
        for (op, cel) in &p.przekierowania {
            if w_powloce {
                kl_podstawienia(
                    cel,
                    cwd.as_deref(),
                    dom,
                    mk,
                    wynik,
                    gl,
                    do_zmiennej || prog == "source" || prog == ".",
                );
            }
            if !(op.as_str() == "<" || op.as_str() == "<>")
                || do_zmiennej
                || KL_WEJSCIE_DOZWOLONE.contains(&prog.as_str())
            {
                continue;
            }
            for x in crate::powloka::argumenty(cel, &zmienne, dom) {
                for (miejsce, pokaz) in kl_poufne(&x, cwd.as_deref(), dom, mk, &Filtr::pliki()) {
                    let kto = system::py_strip(&format!("{} <", prog)).to_owned();
                    wynik.push(Odczyt {
                        program: kto,
                        miejsce,
                        pokaz,
                    });
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Wejscie<'a> {
    pub prog: &'a str,
    pub argi: &'a [Arg],
    pub p: &'a Polecenie,
}

pub(crate) fn kl_polecenie(
    wejscie: Wejscie,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
    do_zmiennej: bool,
) {
    let Wejscie { prog, argi, p } = wejscie;
    let (prog, argi, cwd, _) = crate::kasowanie::bez_owijek(prog, argi, cwd, dom);
    if prog.is_empty() || prog == "source" || prog == "." {
        return;
    }
    if let Some((jezyk, kody)) = kod_powloki_windows(&prog, &argi, p, &mut Vec::new()) {
        for kod in kody {
            kl_kod((&kod, jezyk), cwd.as_deref(), dom, mk, wynik, gl + 1, do_zmiennej);
        }
        return;
    }
    if p.jezyk != Jezyk::Powloka {
        let wejscie = Wejscie {
            prog: &prog,
            argi: &argi,
            p,
        };
        if kl_windows(wejscie, cwd.as_deref(), dom, mk, wynik, do_zmiennej) {
            return;
        }
    }
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();

    if POWLOKI.contains(&prog.as_str()) {
        let kody = match kod_powloki(&argi) {
            KodPowloki::Argument(kod) => kod.plaski().into_iter().collect(),
            KodPowloki::Wejscie => crate::kasowanie::kod_z_wejscia(p),
            KodPowloki::Skrypt => Vec::new(),
        };
        for kod in kody {
            kl_terminal(&kod, cwd.as_deref(), dom, mk, wynik, gl + 1, do_zmiennej);
        }
        return;
    }
    if prog == "eval" {
        if teksty.iter().all(|t| t.is_some()) {
            let czesci: Vec<&str> = teksty.iter().filter_map(|t| t.as_deref()).collect();
            kl_terminal(&czesci.join(" "), cwd.as_deref(), dom, mk, wynik, gl + 1, do_zmiennej);
        }
        return;
    }
    if PYTHON.is_match(&prog) || INNE_JEZYKI.contains_key(prog.as_str()) {
        kl_interpreter(
            Wejscie {
                prog: &prog,
                argi: &argi,
                p,
            },
            cwd.as_deref(),
            dom,
            mk,
            wynik,
            gl,
        );
        return;
    }
    if prog == "git" {
        kl_git(&argi, cwd.as_deref(), dom, mk, wynik);
        return;
    }
    if prog == "gh" {
        let auth_token =
            teksty.len() >= 2 && teksty[0].as_deref() == Some("auth") && teksty[1].as_deref() == Some("token");
        let auth_status =
            teksty.len() >= 2 && teksty[0].as_deref() == Some("auth") && teksty[1].as_deref() == Some("status");
        let show_token = teksty
            .iter()
            .any(|t| matches!(t.as_deref(), Some("-t") | Some("--show-token")));
        if !do_zmiennej && (auth_token || (auth_status && show_token)) {
            zglos(wynik, &prog, vec![("token gh".to_owned(), "gh auth".to_owned())]);
        } else if (!teksty.is_empty() && teksty[0].as_deref() == Some("gist"))
            || (teksty.len() >= 2 && teksty[0].as_deref() == Some("release") && teksty[1].as_deref() == Some("upload"))
        {
            let mut miejsca = Vec::new();
            for a in argi.iter().skip(1) {
                let pl = a.plaski();
                let s = pl.as_deref().filter(|s| !s.is_empty()).unwrap_or("-");
                if !s.starts_with('-') {
                    miejsca.extend(kl_poufne(a, cwd.as_deref(), dom, mk, &Filtr::pliki()));
                }
            }
            zglos(wynik, &prog, miejsca);
        }
        return;
    }
    if prog == "secret-tool" && teksty.first().and_then(|t| t.as_deref()) == Some("lookup") && !do_zmiennej {
        zglos(
            wynik,
            &prog,
            vec![("pęk kluczy systemu".to_owned(), "secret-tool lookup".to_owned())],
        );
        return;
    }
    if prog == "security"
        && teksty
            .first()
            .and_then(|t| t.as_deref())
            .is_some_and(|t| !t.is_empty() && t.starts_with("find-"))
        && teksty.iter().any(|t| matches!(t.as_deref(), Some("-w") | Some("-g")))
        && !do_zmiennej
    {
        zglos(
            wynik,
            &prog,
            vec![("pęk kluczy systemu".to_owned(), "security find".to_owned())],
        );
        return;
    }
    if matches!(prog.as_str(), "gpg" | "gpg2")
        && teksty.iter().any(|t| {
            matches!(
                t.as_deref(),
                Some("--export-secret-keys") | Some("--export-secret-subkeys")
            )
        })
    {
        zglos(
            wynik,
            &prog,
            vec![("klucze gpg".to_owned(), "gpg --export-secret-keys".to_owned())],
        );
        return;
    }
    if prog == "curl" {
        kl_curl(&argi, cwd.as_deref(), dom, mk, wynik);
        return;
    }
    if prog == "wget" {
        for v in kl_wartosci(&argi, &["--post-file", "--body-file"]) {
            let arg = Arg {
                tekst: Some(v.clone()),
                pokaz: v,
            };
            zglos(wynik, &prog, kl_poufne(&arg, cwd.as_deref(), dom, mk, &Filtr::pliki()));
        }
        return;
    }
    if prog == "socat" {
        for t in &teksty {
            let s = t.as_deref().unwrap_or("");
            if let Some(caps) = SOCAT.captures(s)
                && let Some(m) = caps.get(1)
            {
                let g = m.as_str().to_owned();
                let arg = Arg {
                    tekst: Some(g.clone()),
                    pokaz: g,
                };
                zglos(wynik, &prog, kl_poufne(&arg, cwd.as_deref(), dom, mk, &Filtr::pliki()));
            }
        }
        return;
    }
    if prog == "find" {
        kl_find(&argi, cwd.as_deref(), dom, mk, wynik, do_zmiennej);
        return;
    }
    if KL_KOPIUJACE.contains(&prog.as_str()) {
        kl_kopia(&prog, &argi, cwd.as_deref(), dom, mk, wynik);
    } else if KL_WYPISUJACE.contains(&prog.as_str()) && !do_zmiennej {
        kl_czytnik(&prog, &argi, cwd.as_deref(), dom, mk, wynik);
    }
}

/// Metody .NET, które w PowerShellu czytają plik podany w napisie: `[IO.File]::ReadAllBytes('.env')`.
static KL_PS_CZYTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)::(?:ReadAll(?:Text|Lines|Bytes)|ReadLines|Open(?:Read|Text)?|Copy|Move)\s*\(|StreamReader|FileStream|\.UploadFile\(")
        .expect("wzór odczytu metodą .NET")
});
static DOM_PS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\$(?:env:USERPROFILE|\{env:USERPROFILE\}|env:HOME|\{env:HOME\}|HOME|\{HOME\})([/\\]|$)")
        .expect("wzór domu w PowerShellu")
});
static BIEZACY_PS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\$(?:PWD|\{PWD\})([/\\]|$)").expect("wzór bieżącego katalogu w PowerShellu"));

fn kl_metody_ps(kod: &str, cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>) {
    if !KL_PS_CZYTA.is_match(kod) {
        return;
    }
    // w katalogu z kluczami także goła nazwa (`hosts.yml`) jest ścieżką
    let w_poufnym = cwd.is_some_and(|k| mk.poufna(k).is_some());
    let trafienie = kl_literaly(kod).into_iter().find_map(|t| {
        let t = podmien_home(&DOM_PS.replace(t, "$$HOME$1"), dom);
        let t = BIEZACY_PS.replace(&t, ".$1");
        let gola = w_poufnym && t.contains(char::is_alphanumeric) && !t.contains(['/', '\\', '~']);
        let t = if gola { format!("./{t}").into() } else { t };
        kl_literal_poufny(&t, cwd, dom, mk)
    });
    zglos(wynik, "powershell", trafienie.into_iter().collect());
}

/// Odczyt i kopia poleceniem cmd albo PowerShella; `false`, gdy `prog` nie jest z Windows.
fn kl_windows(
    wejscie: Wejscie,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    do_zmiennej: bool,
) -> bool {
    let Wejscie { prog, argi, p } = wejscie;
    let ps = p.jezyk == Jezyk::PowerShell;
    let szuka = match prog {
        "findstr" => true,
        "find" => !ps,
        "select-string" | "sls" => ps,
        _ => false,
    };
    let kopiuje = match prog {
        "copy" | "move" | "xcopy" | "robocopy" => true,
        "cp" | "mv" | "copy-item" | "cpi" | "move-item" | "mi" | "compress-archive" => ps,
        _ => false,
    };
    let czyta = match prog {
        "type" | "certutil" => true,
        "cat" | "get-content" | "gc" | "format-hex" | "fhx" | "import-csv" | "ipcsv" => ps,
        _ => szuka,
    };
    if !czyta && !kopiuje {
        return false;
    }
    // osobne programy mają opcje z ukośnikiem także w PowerShellu
    let parametry = ps && !matches!(prog, "findstr" | "certutil" | "xcopy" | "robocopy");
    let mut nazwane: Vec<Arg> = Vec::new();
    let mut slowa: Vec<Arg> = Vec::new();
    let mut cel: Option<Arg> = None;
    let mut wzor = false;
    let mut rek = matches!(prog, "robocopy" | "compress-archive");
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        i += 1;
        if !parametry {
            let t = a.plaski().unwrap_or_default().to_lowercase();
            // myślnik zaczyna opcję tylko w tych dwóch programach, a `type -x.env` czyta plik
            if t.starts_with('/') || (t.starts_with('-') && matches!(prog, "findstr" | "certutil")) {
                wzor = wzor || t[1..].starts_with("c:") || t[1..].starts_with("g:");
                rek = rek || t.split('/').any(|o| matches!(o, "s" | "e"));
                // `/s` to opcja, a `/home/…` ścieżka
                if !t[1..].contains('/') {
                    continue;
                }
            }
        } else if let Some((o, po_dwukropku)) = parametr_ps(a) {
            let doslownie = o == "lp" || "literalpath".starts_with(&o);
            if doslownie || "path".starts_with(&o) || o == "pspath" {
                let wartosc = wartosc_opcji(po_dwukropku, argi, &mut i);
                nazwane.extend(wartosc.iter().flat_map(|v| cele_windows(v, p.jezyk, doslownie)));
            } else if kopiuje && "destinationpath".starts_with(&o) {
                cel = wartosc_opcji(po_dwukropku, argi, &mut i);
            } else if "recurse".starts_with(&o) {
                rek = true;
            } else if (szuka && "pattern".starts_with(&o)) || skrot_ps(&o, PS_Z_WARTOSCIA) {
                wzor = wzor || "pattern".starts_with(&o);
                i += usize::from(po_dwukropku.is_none());
            }
            continue;
        }
        slowa.extend(cele_windows(a, p.jezyk, false));
    }
    if szuka && !wzor && !slowa.is_empty() {
        slowa.remove(0);
    }
    if czyta {
        if !do_zmiennej {
            let filtr = Filtr {
                drzewo: rek,
                ..Filtr::pliki()
            };
            for a in nazwane.iter().chain(&slowa) {
                zglos(wynik, prog, kl_poufne(a, cwd, dom, mk, &filtr));
            }
        }
        return true;
    }
    let slowo = |t: &str| Arg {
        tekst: Some(t.to_owned()),
        pokaz: t.to_owned(),
    };
    if prog == "robocopy" && slowa.len() > 2 {
        // `robocopy skąd dokąd plik…`
        let pliki = slowa.split_off(2);
        let skad = slowa[0].plaski().unwrap_or_default();
        slowa = pliki
            .iter()
            .filter_map(|a| {
                Some(slowo(&format!(
                    "{skad}{}{}",
                    std::path::MAIN_SEPARATOR,
                    a.tekst.as_deref()?
                )))
            })
            .chain(slowa.pop())
            .collect();
    }
    nazwane.append(&mut slowa);
    let cel = match cel {
        None if nazwane.len() > 1 => nazwane.pop(),
        cel => cel,
    };
    // bez celu kopia ląduje w bieżącym katalogu
    let cel = cel.unwrap_or_else(|| slowo("."));
    let zrodla = nazwane.into_iter().flat_map(|a| match a.tekst.as_deref() {
        // `copy .env+b.txt c.txt` skleja pliki
        Some(t) if prog == "copy" && !ps && t.contains('+') => t.split('+').map(slowo).collect(),
        _ => vec![a],
    });
    let opcje = [rek.then_some("-r"), Some("--")].into_iter().flatten().map(slowo);
    let przed = wynik.len();
    if prog == "compress-archive" {
        let argi: Vec<Arg> = opcje.chain([cel]).chain(zrodla).collect();
        kl_kopia("zip", &argi, cwd, dom, mk, wynik);
    } else {
        let argi: Vec<Arg> = opcje.chain(zrodla).chain([cel]).collect();
        kl_kopia("cp", &argi, cwd, dom, mk, wynik);
    }
    for o in &mut wynik[przed..] {
        prog.clone_into(&mut o.program);
    }
    true
}

pub(crate) fn kl_czytnik(
    prog: &str,
    argi: &[Arg],
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
) {
    let puste: &[&str] = &[];
    let (krotkie, dlugie): (&str, &[&str]) = match KL_OPCJE.get(prog) {
        Some((k, d)) => (*k, d.as_slice()),
        None => ("", puste),
    };
    let (mut poz, wart, _) = crate::powloka::opcje(argi, krotkie, dlugie);
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    let litery = kl_krotkie(&teksty);
    if KL_GREPY.contains(&prog) {
        let bez_tresci = [
            "--count",
            "--quiet",
            "--silent",
            "--files-with-matches",
            "--files-without-match",
            "--files",
            "--count-matches",
        ];
        if teksty
            .iter()
            .any(|t| t.as_deref().is_some_and(|s| bez_tresci.contains(&s)))
            || litery.chars().any(|c| matches!(c, 'c' | 'l' | 'q' | 'L'))
        {
            return;
        }
        if !["e", "f", "--regexp", "--file"]
            .iter()
            .any(|k| wart.get(*k).is_some_and(|v| !v.is_empty()))
            && !poz.is_empty()
        {
            poz.remove(0);
        }
        let rek = matches!(prog, "rgrep" | "rg" | "ag" | "ack")
            || litery.chars().any(|c| matches!(c, 'r' | 'R'))
            || teksty
                .iter()
                .any(|t| matches!(t.as_deref(), Some("--recursive") | Some("--dereference-recursive")))
            || kl_wartosci(argi, &["-d", "--directories"])
                .iter()
                .any(|t| t.as_str() == "recurse");
        if rek {
            let ukryte = !matches!(prog, "rg" | "ag")
                || teksty
                    .iter()
                    .any(|t| matches!(t.as_deref(), Some("--hidden") | Some("--unrestricted")))
                || litery.contains('.')
                || litery.contains("uu");
            let globy = kl_wartosci(argi, &["-g", "--glob", "--iglob"]);
            let mut wyklucz = kl_wartosci(argi, &["--exclude", "--ignore"]);
            for g in &globy {
                if let Some(reszta) = g.strip_prefix('!') {
                    wyklucz.push(reszta.to_owned());
                }
            }
            let mut wyklucz_kat = kl_wartosci(argi, &["--exclude-dir", "--ignore-dir"]);
            for g in &globy {
                if let Some(reszta) = g.strip_prefix('!') {
                    wyklucz_kat.push(reszta.trim_end_matches('/').to_owned());
                }
            }
            let mut tylko = kl_wartosci(argi, &["--include"]);
            for g in &globy {
                if !g.starts_with('!') {
                    tylko.push(g.clone());
                }
            }
            let domyslny = [Arg {
                tekst: Some(".".to_owned()),
                pokaz: ".".to_owned(),
            }];
            let lista: &[Arg] = if poz.is_empty() { &domyslny[..] } else { &poz[..] };
            for a in lista {
                zglos(
                    wynik,
                    prog,
                    kl_poufne(
                        a,
                        cwd,
                        dom,
                        mk,
                        &Filtr {
                            ukryte,
                            wyklucz: &wyklucz,
                            wyklucz_kat: &wyklucz_kat,
                            tylko: &tylko,
                            ..Filtr::drzewo()
                        },
                    ),
                );
            }
            return;
        }
    } else if prog == "cut" {
        let separator = wart
            .get("d")
            .filter(|v| !v.is_empty())
            .or_else(|| wart.get("--delimiter").filter(|v| !v.is_empty()))
            .and_then(|v| v.last());
        let pola = wart
            .get("f")
            .filter(|v| !v.is_empty())
            .or_else(|| wart.get("--fields").filter(|v| !v.is_empty()))
            .and_then(|v| v.last());
        if separator.is_some_and(|a| a.plaski().is_some_and(|s| s.as_str() == "="))
            && pola.is_some_and(|a| a.plaski().is_some_and(|s| s.as_str() == "1"))
            && poz.iter().all(|a| CUT_ENV.is_match(&a.plaski().unwrap_or_default()))
        {
            return;
        }
    } else if matches!(prog, "sed" | "awk" | "gawk" | "mawk" | "nawk") {
        let ma_skrypt = ["e", "f", "--expression", "--file"]
            .iter()
            .any(|k| wart.get(*k).is_some_and(|v| !v.is_empty()));
        if !ma_skrypt && !poz.is_empty() {
            poz.remove(0);
        }
    } else if prog == "jq"
        && !["f", "--from-file"]
            .iter()
            .any(|k| wart.get(*k).is_some_and(|v| !v.is_empty()))
    {
        if !poz.is_empty() {
            poz.remove(0);
        }
    } else if prog == "dd" {
        poz = argi
            .iter()
            .filter_map(|a| {
                let t = a.tekst.as_deref()?;
                if !t.is_empty() && t.starts_with("if=") {
                    Some(Arg {
                        tekst: Some(t[3..].to_owned()),
                        pokaz: a.pokaz.clone(),
                    })
                } else {
                    None
                }
            })
            .collect();
    } else if prog == "openssl" {
        for v in wart.values() {
            poz.extend(v.iter().cloned());
        }
    }
    for a in poz {
        zglos(wynik, prog, kl_poufne(&a, cwd, dom, mk, &Filtr::pliki()));
    }
}

pub(crate) fn kl_kopia(prog: &str, argi: &[Arg], cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>) {
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    let litery = kl_krotkie(&teksty);
    let wyklucz = kl_wartosci(argi, &["--exclude"]);
    if matches!(prog, "cp" | "mv" | "install" | "scp" | "rsync" | "rclone") {
        let krotkie = match prog {
            "cp" => "tS",
            "mv" => "tS",
            "install" => "tSmogb",
            "scp" => "cFiloPSJ",
            "rsync" => "efT",
            "rclone" => "",
            _ => "",
        };
        let dlugie = [
            "--target-directory",
            "--suffix",
            "--exclude",
            "--exclude-from",
            "--include",
            "--rsh",
            "--filter",
            "--temp-dir",
            "--files-from",
            "--mode",
            "--owner",
            "--group",
            "--backup-dir",
            "--partial-dir",
            "--compare-dest",
            "--copy-dest",
            "--link-dest",
            "--chmod",
            "--log-file",
            "--password-file",
        ];
        let (mut poz, wart, _) = crate::powloka::opcje(argi, krotkie, &dlugie);
        if prog == "rclone" && !poz.is_empty() {
            poz.remove(0);
        }
        let mut katalog: Vec<Arg> = Vec::new();
        if let Some(v) = wart.get("t") {
            katalog.extend(v.iter().cloned());
        }
        if let Some(v) = wart.get("--target-directory") {
            katalog.extend(v.iter().cloned());
        }
        let cele: Vec<Arg> = if !katalog.is_empty() {
            katalog.clone()
        } else if let Some(last) = poz.last() {
            vec![last.clone()]
        } else {
            Vec::new()
        };
        let zrodla: Vec<Arg> = if !katalog.is_empty() {
            poz.clone()
        } else if poz.is_empty() {
            Vec::new()
        } else {
            poz[..poz.len() - 1].to_vec()
        };
        let zdalny = |t: Option<&str>| -> bool {
            match t {
                Some(s) if !s.is_empty() => ZDALNY1.is_match(s) && !ZDALNY2.is_match(s),
                _ => false,
            }
        };
        if !cele.is_empty()
            && cele.iter().all(|c| {
                let pl = c.plaski();
                !zdalny(pl.as_deref()) && kl_sciezki(c, cwd, dom).iter().any(|s| mk.w_sejfie(s))
            })
        {
            return;
        }
        let rek = prog == "rclone"
            || litery.chars().any(|c| matches!(c, 'r' | 'R' | 'a'))
            || teksty
                .iter()
                .any(|t| matches!(t.as_deref(), Some("--recursive") | Some("--archive")));
        let lokalnie = !cele.is_empty()
            && prog != "scp"
            && cele.iter().all(|c| {
                let pl = c.plaski();
                !zdalny(pl.as_deref())
            });
        for a in &zrodla {
            let pl = a.plaski();
            if zdalny(pl.as_deref()) {
                continue;
            }
            let mut trafienia = kl_poufne(
                a,
                cwd,
                dom,
                mk,
                &Filtr {
                    drzewo: rek,
                    wyklucz: &wyklucz,
                    wyklucz_kat: &wyklucz,
                    ..Filtr::pliki()
                },
            );
            if lokalnie {
                trafienia.retain(|(miejsce, _)| !(miejsce.starts_with("plik ") && miejsce.ends_with(DRZEWO)));
            }
            zglos(wynik, prog, trafienia);
        }
        return;
    }
    if matches!(prog, "tar" | "bsdtar") {
        let (mut poz, wart, _) = crate::powloka::opcje(
            argi,
            "fCTXbH",
            &[
                "--file",
                "--directory",
                "--files-from",
                "--exclude-from",
                "--exclude",
                "--transform",
                "--owner",
                "--group",
                "--format",
            ],
        );
        let mut tryb = litery.clone();
        let p0_plaski = poz.first().and_then(|a| a.plaski());
        let t0 = teksty.first().and_then(|t| t.as_deref()).unwrap_or("");
        if !poz.is_empty()
            && p0_plaski
                .as_deref()
                .is_some_and(|s| !s.is_empty() && TAR_TRYB.is_match(s))
            && !t0.starts_with('-')
        {
            let p0 = p0_plaski.as_deref().unwrap_or("");
            tryb.push_str(p0);
            let ma_f = p0.contains('f');
            let skip = if ma_f { 2 } else { 1 };
            poz = if skip >= poz.len() {
                Vec::new()
            } else {
                poz[skip..].to_vec()
            };
        }
        if !tryb.chars().any(|c| matches!(c, 'c' | 'r' | 'u'))
            && !teksty
                .iter()
                .any(|t| matches!(t.as_deref(), Some("--create") | Some("--append") | Some("--update")))
        {
            return;
        }
        let mut baza: Option<String> = cwd.map(str::to_owned);
        let mut katalogi: Vec<Arg> = Vec::new();
        if let Some(v) = wart.get("C") {
            katalogi.extend(v.iter().cloned());
        }
        if let Some(v) = wart.get("--directory") {
            katalogi.extend(v.iter().cloned());
        }
        for c in &katalogi {
            let sc = crate::powloka::sciezki_arg(c, cwd, dom);
            if let Some(v) = sc
                && v.len() == 1
            {
                baza = Some(v[0].clone());
            }
        }
        for a in &poz {
            zglos(
                wynik,
                prog,
                kl_poufne(
                    a,
                    baza.as_deref(),
                    dom,
                    mk,
                    &Filtr {
                        wyklucz: &wyklucz,
                        wyklucz_kat: &wyklucz,
                        ..Filtr::drzewo()
                    },
                ),
            );
        }
        return;
    }
    if matches!(prog, "zip" | "7z" | "7za") {
        let krotkie = if prog == "zip" { "bnPtx" } else { "" };
        let (mut poz, _, _) = crate::powloka::opcje(argi, krotkie, &[]);
        let wykl = kl_wartosci(argi, &["-x"]);
        let skip = if prog == "zip" { 1 } else { 2 };
        poz = if skip >= poz.len() {
            Vec::new()
        } else {
            poz[skip..].to_vec()
        };
        let rek =
            prog != "zip" || litery.contains('r') || teksty.iter().any(|t| t.as_deref() == Some("--recurse-paths"));
        for a in &poz {
            zglos(
                wynik,
                prog,
                kl_poufne(
                    a,
                    cwd,
                    dom,
                    mk,
                    &Filtr {
                        drzewo: rek,
                        wyklucz: &wykl,
                        wyklucz_kat: &wykl,
                        ..Filtr::pliki()
                    },
                ),
            );
        }
        return;
    }
    let (poz, _, _) = crate::powloka::opcje(argi, if prog == "gzip" { "S" } else { "" }, &["--suffix"]);
    for a in &poz {
        zglos(wynik, prog, kl_poufne(a, cwd, dom, mk, &Filtr::pliki()));
    }
}

pub(crate) fn kl_curl(argi: &[Arg], cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>) {
    let mut pliki: Vec<String> = Vec::new();
    for v in kl_wartosci(argi, &["-d", "--data", "--data-binary", "--data-ascii", "--json"]) {
        if v.starts_with('@') && v.as_str() != "@-" {
            pliki.push(v[1..].to_owned());
        }
    }
    for v in kl_wartosci(argi, &["--data-urlencode"]) {
        if let Some(caps) = CURL_URLENC.captures(&v)
            && let Some(m) = caps.get(1)
            && m.as_str() != "-"
        {
            pliki.push(m.as_str().to_owned());
        }
    }
    for v in kl_wartosci(argi, &["-F", "--form"]) {
        if let Some(caps) = CURL_FORM.captures(&v)
            && let Some(m) = caps.get(1)
            && m.as_str() != "-"
        {
            pliki.push(m.as_str().to_owned());
        }
    }
    for v in kl_wartosci(argi, &["-T", "--upload-file"]) {
        if v.as_str() != "-" {
            pliki.push(v);
        }
    }
    for p in pliki {
        let arg = Arg {
            tekst: Some(p.clone()),
            pokaz: p,
        };
        zglos(wynik, "curl", kl_poufne(&arg, cwd, dom, mk, &Filtr::pliki()));
    }
}

pub(crate) fn kl_git(argi: &[Arg], cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>) {
    let mut cwd: Option<String> = cwd.map(str::to_owned);
    let mut i = 0usize;
    while i < argi.len() {
        let t = argi[i].plaski();
        let t_str = t.as_deref();
        if matches!(
            t_str,
            Some("-C") | Some("-c") | Some("--git-dir") | Some("--work-tree") | Some("--namespace")
        ) {
            if t_str == Some("-C") && i + 1 < argi.len() {
                cwd = match crate::powloka::sciezki_arg(&argi[i + 1], cwd.as_deref(), dom) {
                    Some(v) if v.len() == 1 => Some(v[0].clone()),
                    _ => None,
                };
            }
            i += 2;
            continue;
        }
        if t_str.is_some_and(|s| s.starts_with('-')) {
            i += 1;
            continue;
        }
        break;
    }
    if i >= argi.len() {
        return;
    }
    let pod = argi[i].plaski();
    let reszta = &argi[i + 1..];
    let teksty: Vec<Option<String>> = reszta.iter().map(|a| a.plaski()).collect();
    let pod_s = pod.as_deref();
    if matches!(
        pod_s,
        Some("credential") | Some("credential-store") | Some("credential-cache")
    ) && teksty
        .iter()
        .any(|t| matches!(t.as_deref(), Some("fill") | Some("get")))
    {
        zglos(
            wynik,
            "git",
            vec![("dane logowania git".to_owned(), format!("git {}", pod_s.unwrap_or("")))],
        );
        return;
    }
    if !matches!(
        pod_s,
        Some("add")
            | Some("show")
            | Some("diff")
            | Some("log")
            | Some("blame")
            | Some("cat-file")
            | Some("annotate")
            | Some("stage")
            | Some("difftool")
            | Some("archive")
    ) {
        return;
    }
    let pod_nazwa = pod_s.unwrap_or("");
    let kto = format!("git {pod_nazwa}");
    for a in reszta {
        let Some(t) = a.plaski() else {
            continue;
        };
        if t.starts_with('-') {
            continue;
        }
        if t.contains(':')
            && matches!(pod_s, Some("show") | Some("cat-file") | Some("diff") | Some("archive"))
            && !ZDALNY2.is_match(&t)
        {
            let sciezka = t.split_once(':').map(|(_, b)| b.to_owned()).unwrap_or_default();
            let nazwa = ostatni_skladnik(bez_koncowych_ukosnikow(&sciezka));
            let r = if !sciezka.is_empty() {
                crate::sciezki::realna(&sciezka, cwd.as_deref(), true, Some(dom))
            } else {
                None
            };
            let mut opis: Option<String> = None;
            if let Some(rr) = r.as_deref().filter(|x| !x.is_empty()) {
                opis = mk.poufna(rr).filter(|x| !x.is_empty());
            }
            if opis.is_none() && nazwa_poufna(&nazwa) {
                opis = Some(format!("plik {nazwa}"));
            }
            if let Some(opis) = opis {
                zglos(wynik, &kto, vec![(opis, t)]);
            }
            continue;
        }
        zglos(wynik, &kto, kl_poufne(a, cwd.as_deref(), dom, mk, &Filtr::pliki()));
    }
}

pub(crate) fn kl_find(
    argi: &[Arg],
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    do_zmiennej: bool,
) {
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    let mut i = 0usize;
    while i < teksty.len() {
        let Some(t) = teksty[i].as_deref() else {
            break;
        };
        if t.starts_with('-') || t.starts_with('(') || t.starts_with('!') || t.starts_with(')') {
            break;
        }
        i += 1;
    }
    let korzenie: Vec<Arg> = if i == 0 {
        vec![Arg {
            tekst: Some(".".to_owned()),
            pokaz: ".".to_owned(),
        }]
    } else {
        argi[..i].to_vec()
    };
    let mut tylko: Vec<String> = Vec::new();
    let mut wyklucz: Vec<String> = Vec::new();
    let mut programy: Vec<(String, Vec<Arg>)> = Vec::new();
    let mut j = i;
    while j < teksty.len() {
        let t = teksty[j].as_deref();
        if matches!(t, Some("-name") | Some("-iname")) && j + 1 < teksty.len() && teksty[j + 1].is_some() {
            let neg = j > 0 && matches!(teksty[j - 1].as_deref(), Some("!") | Some("-not"));
            let wartosc = teksty[j + 1].clone().unwrap();
            if neg {
                wyklucz.push(wartosc);
            } else {
                tylko.push(wartosc);
            }
            j += 2;
            continue;
        }
        if matches!(t, Some("-exec") | Some("-execdir") | Some("-ok") | Some("-okdir")) && j + 1 < teksty.len() {
            let mut k = j + 1;
            while k < teksty.len() && !matches!(teksty[k].as_deref(), Some(";") | Some("+") | Some("\\;")) {
                k += 1;
            }
            if let Some(p1) = teksty[j + 1].as_deref() {
                let pargi = wycinek(argi, j + 2, k);
                programy.push((crate::kasowanie::nazwa_programu(p1), pargi));
            }
            j = k + 1;
            continue;
        }
        j += 1;
    }
    for (prog, pargi) in programy {
        let (prog, pargi, _, _) = crate::kasowanie::bez_owijek(&prog, &pargi, cwd, dom);
        let pteksty: Vec<Option<String>> = pargi.iter().map(|a| a.plaski()).collect();
        let krotkie = kl_krotkie(&pteksty);
        if KL_GREPY.contains(&prog.as_str())
            && (krotkie.chars().any(|c| matches!(c, 'c' | 'l' | 'q' | 'L'))
                || pteksty.iter().any(|t| {
                    matches!(
                        t.as_deref(),
                        Some("--count") | Some("--files-with-matches") | Some("--quiet")
                    )
                }))
        {
            continue;
        }
        if KL_KOPIUJACE.contains(&prog.as_str()) || (KL_WYPISUJACE.contains(&prog.as_str()) && !do_zmiennej) {
            for a in &korzenie {
                zglos(
                    wynik,
                    &format!("find -exec {prog}"),
                    kl_poufne(
                        a,
                        cwd,
                        dom,
                        mk,
                        &Filtr {
                            wyklucz: &wyklucz,
                            tylko: &tylko,
                            ..Filtr::drzewo()
                        },
                    ),
                );
            }
        }
    }
}

pub(crate) fn kl_interpreter(
    wejscie: Wejscie,
    cwd: Option<&str>,
    dom: &str,
    mk: &Miejsca,
    wynik: &mut Vec<Odczyt>,
    gl: usize,
) {
    let Wejscie { prog, argi, p } = wejscie;
    let python = PYTHON.is_match(prog);
    let mut kody: Vec<String> = Vec::new();
    let mut po_kodzie: Vec<Arg> = Vec::new();
    let puste: &[&str] = &[];
    let flagi: &[&str] = if python {
        &["-c"][..]
    } else {
        match INNE_JEZYKI.get(prog) {
            Some(f) => f,
            None => puste,
        }
    };
    let mut skrypt = false;
    for (i, a) in argi.iter().enumerate() {
        let Some(t) = a.plaski() else {
            skrypt = true;
            break;
        };
        let pasuje_flaga = flagi.contains(&t.as_str())
            || (python && FLAGA_C.is_match(&t))
            || ((prog == "perl" || prog == "ruby") && FLAGA_E.is_match(&t));
        if pasuje_flaga && i + 1 < argi.len() {
            if let Some(kod) = argi[i + 1].plaski() {
                kody.push(kod);
            }
            po_kodzie = wycinek(argi, i + 2, argi.len());
            break;
        }
        if t == "-" {
            break;
        }
        if !t.starts_with('-') || (python && t == "-m") {
            skrypt = true;
            break;
        }
    }
    if !kody.is_empty() {
        let mut miejsca = Vec::new();
        for a in &po_kodzie {
            let pl = a.plaski();
            let s = pl.as_deref().filter(|s| !s.is_empty()).unwrap_or("-");
            if !s.starts_with('-') {
                miejsca.extend(kl_poufne(a, cwd, dom, mk, &Filtr::pliki()));
            }
        }
        zglos(wynik, prog, miejsca);
    } else if !skrypt {
        kody = crate::kasowanie::kod_z_wejscia(p);
    }
    for kod in kody {
        if python {
            crate::python::kl_python(&kod, cwd, dom, mk, wynik, gl, prog);
        } else {
            kl_obcy(&kod, prog, cwd, dom, mk, wynik);
        }
    }
}

pub(crate) fn kl_literal_poufny(tekst: &str, cwd: Option<&str>, dom: &str, mk: &Miejsca) -> Option<(String, String)> {
    let t = system::py_strip(tekst);
    if t.is_empty() || t.chars().count() > 300 || t.contains('\n') {
        return None;
    }
    let nazwa = ostatni_skladnik(bez_koncowych_ukosnikow(t));
    if (t.contains('\\') || t.contains('/') || t.starts_with('~') || t.starts_with('.'))
        && let Some(r) = crate::sciezki::realna(t, cwd, true, Some(dom)).filter(|x| !x.is_empty())
        && let Some(opis) = mk.poufna(&r).filter(|x| !x.is_empty())
    {
        return Some((opis, r));
    }
    if nazwa_poufna(&nazwa) {
        return Some((format!("plik {nazwa}"), t.to_owned()));
    }
    None
}

pub(crate) fn kl_obcy(kod: &str, prog: &str, cwd: Option<&str>, dom: &str, mk: &Miejsca, wynik: &mut Vec<Odczyt>) {
    if !KL_OBCY_CZYTA.is_match(kod) {
        return;
    }
    for m in kl_literaly(kod) {
        if let Some((miejsce, pokaz)) = kl_literal_poufny(m, cwd, dom, mk) {
            wynik.push(Odczyt {
                program: prog.to_owned(),
                miejsce,
                pokaz,
            });
            return;
        }
    }
}

pub(crate) fn kl_narzedzie(tool_name: &str, args: &Value, task_id: &str, mk: &Miejsca) -> Vec<Odczyt> {
    let mut wynik: Vec<Odczyt> = Vec::new();
    let dom = crate::kontekst::dom();
    if matches!(tool_name, "read_file" | "search_files" | "patch") {
        let baza = crate::kontekst::baza(task_id);
        let sciezki: Vec<String> = if tool_name == "patch" {
            let latka = wartosc_lub(args.get("patch"), "");
            let mut dodane: HashSet<String> = HashSet::new();
            for caps in ADD_FILE.captures_iter(&latka) {
                if let Some(m) = caps.get(1) {
                    dodane.insert(system::py_strip(m.as_str()).to_owned());
                }
            }
            let path_s = system::py_strip(&wartosc_lub(args.get("path"), "")).to_owned();
            crate::sciezki_latki(args)
                .into_iter()
                .filter(|s| !dodane.contains(s) || s.as_str() == path_s.as_str())
                .collect()
        } else {
            match args.get("path").and_then(|v| v.as_str()) {
                Some(s) if !system::py_strip(s).is_empty() => vec![s.to_owned()],
                _ => {
                    if tool_name == "search_files" {
                        vec![".".to_owned()]
                    } else {
                        Vec::new()
                    }
                }
            }
        };
        for s in sciezki {
            let s = podmien_home(&s, &dom);
            let r = crate::sciezki::realna(&s, baza.as_deref(), false, Some(&dom));
            let nazwa = ostatni_skladnik(bez_koncowych_ukosnikow(&s));
            let mut opis: Option<String> = match r.as_deref().filter(|x| !x.is_empty()) {
                Some(rr) => mk.poufna(rr).filter(|x| !x.is_empty()),
                None => {
                    if nazwa_poufna(&nazwa) {
                        Some(format!("plik {nazwa}"))
                    } else {
                        None
                    }
                }
            };
            if tool_name == "search_files" {
                let tylko_nazwy = wartosc_lub(args.get("target"), "content") == "files"
                    || matches!(
                        wartosc_lub(args.get("output_mode"), "content").as_str(),
                        "files_only" | "count"
                    );
                if tylko_nazwy {
                    continue;
                }
                if opis.is_none()
                    && let Some(rr) = r.as_deref().filter(|x| !x.is_empty())
                    && Path::new(rr).is_dir()
                {
                    let glob_ = system::py_strip(&wartosc_lub(args.get("file_glob"), "")).to_owned();
                    let tylko: Vec<String> = if glob_.is_empty() { Vec::new() } else { vec![glob_] };
                    if let Some(w) = mk.zawiera(rr, false, &[], &[], &tylko).filter(|x| !x.is_empty()) {
                        opis = Some(format!("{w} {DRZEWO}"));
                    }
                }
            }
            if let Some(opis) = opis.filter(|x| !x.is_empty()) {
                let pokaz = r.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| s.clone());
                wynik.push(Odczyt {
                    program: tool_name.to_owned(),
                    miejsce: opis,
                    pokaz,
                });
            }
        }
    } else if tool_name == "terminal" && args.get("command").is_some_and(|v| v.is_string()) {
        if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
            let mut baza = crate::kontekst::baza(task_id);
            if let Some(wd) = args.get("workdir").and_then(|v| v.as_str())
                && !system::py_strip(wd).is_empty()
            {
                baza = crate::sciezki::realna(wd, baza.as_deref(), false, None);
            }
            kl_terminal(cmd, baza.as_deref(), &dom, mk, &mut wynik, 0, false);
        }
    } else if KOD_PYTHONA.contains(&tool_name) && args.get("code").is_some_and(|v| v.is_string()) {
        if let Some(code) = args.get("code").and_then(|v| v.as_str()) {
            let baza = crate::kontekst::baza(task_id);
            crate::python::kl_python(code, baza.as_deref(), &dom, mk, &mut wynik, 0, tool_name);
        }
    } else if tool_name == "process_manage"
        && args.get("data").is_some_and(|v| v.is_string())
        && let Some(data) = args.get("data").and_then(|v| v.as_str())
    {
        kl_terminal(data, None, &dom, mk, &mut wynik, 0, false);
    }
    let tekst = if tool_name == "send_message" || tool_name.contains("browser") || tool_name.contains("navigate") {
        dumps(args, false, false, None)
    } else {
        String::new()
    };
    if !tekst.is_empty() {
        let mut baza_mediow: Option<Option<String>> = None;
        for caps in MEDIA.captures_iter(&tekst) {
            if let Some(m) = caps.get(1) {
                let kandydat = m.as_str().replace("\\\\", "\\");
                let baza = baza_mediow.get_or_insert_with(|| crate::kontekst::baza(task_id));
                let r = crate::sciezki::realna(&kandydat, baza.as_deref(), false, None);
                if let Some(rr) = r.as_deref().filter(|x| !x.is_empty())
                    && let Some(opis) = mk.poufna(rr).filter(|x| !x.is_empty())
                {
                    wynik.push(Odczyt {
                        program: tool_name.to_owned(),
                        miejsce: opis,
                        pokaz: rr.to_owned(),
                    });
                }
            }
        }
    }
    wynik
}

pub(crate) fn straznik_kluczy(tool_name: &str, args: &Value, task_id: &str) -> Option<Value> {
    let mk = miejsca_kluczy();
    let odczyty = kl_narzedzie(tool_name, args, task_id, &mk);
    if odczyty.is_empty() {
        return None;
    }
    let o = &odczyty[0];
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowany odczyt klucza ({tool_name}, {}, {})",
            o.program, o.miejsce
        )]),
    );
    let rada = if o.miejsce.ends_with(DRZEWO) {
        format!(
            "wyklucz to miejsce z polecenia (np. `--exclude=.env`, `--exclude-dir`, `file_glob` albo rg, który pomija pliki ukryte) albo {RADA_KLUCZA}"
        )
    } else {
        RADA_KLUCZA.to_owned()
    };
    let tresc = format!(
        "`{}` czyta {} ({}), a wartości kluczy nie mogą trafić do wyniku narzędzia, więc {}.",
        o.program.as_str(),
        o.miejsce.as_str(),
        crate::sciezki::pokaz(&o.pokaz, 80),
        rada
    );
    Some(crate::blok(&tresc))
}
