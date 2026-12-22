//! Skarbiec wiedzy w instalacji floty: zasiew (`wiedza.py zasiej`), lint (`wiedza.py lint --json`) i lustro pamięci
//! profili. Korzysta z publicznych modułów `jarvo-wiedza-cli` (`skarbiec`, `indeks`, `wektory`) oraz z przeniesionych
//! tu modułów prywatnych tamtej skrzyni (`lint`, `pamiec`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::lint as wiedza_lint;
use jarvo_skarbiec::pamiec as wiedza_pamiec;
use jarvo_skarbiec::skarbiec::{
    self, ARCHIWUM, DATA_RE, FOLDERY_SKARBCA, HUB_AGENTA_RE, KOLEJNOSC_TOZSAMOSCI, KSIEGA, LUSTRO_REPO,
    PROFIL_TOZSAMOSCI, SKILLE, Skarbiec, TOZSAMOSC, czytaj_tekst_zastepczo, dzis, hub_folder, nazwa_pliku, podziel,
    sklej, zastap_blok,
};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::json_python;

use jarvo_build::mapa;

const FOLDERY_DODATKOWE: [&str; 7] = [
    "zrodla/rozmowy",
    "zrodla/karty",
    "zrodla/pliki",
    LUSTRO_REPO,
    "skrzynka/zrobione",
    "inspiracje/strony",
    "orzeczenia/marki",
];
const LUSTRO_KATALOGI: [&str; 3] = ["profiles", "shared", "vendor"];
const ZASIANE_BLEDY: &str = "bledy-zasiane.json";

static MARKA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9-]*\z").expect("MARKA_RE"));
static TYTUL_HUB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(# .+\n\n)\*\*(.+)\*\*$").expect("TYTUL_HUB_RE"));
static NAGLOWEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,5}) ").expect("NAGLOWEK_RE"));
static HUB_LINIA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(- hub: )\[\[([^\]\|#]+)(#[^\]\|]*)?(?:\|([^\]]*))?\]\][ \t]*$").expect("HUB_LINIA_RE")
});
static POWIAZANE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## Powiązane[ \t]*\n").expect("POWIAZANE_RE"));

const NOTATKI_TOZSAMOSCI: [(&str, &str, &str, &str, &str); 3] = [
    (
        "jarvo/kim jest jarvo",
        "SOUL.md",
        "profiles/jarvo/SOUL.md",
        "Kim jest Jarvo",
        "Postać Jarva z `profiles/jarvo/SOUL.md`: kim jest, charakter i głos. Jarvo ma ten tekst w prompcie każdej rozmowy",
    ),
    (
        "jarvo/zasady pracy",
        "ZASADY.md",
        "profiles/jarvo/ZASADY.md",
        "Zasady pracy",
        "Jak Jarvo pracuje (`profiles/jarvo/ZASADY.md`): zasady, mapa skilli, formaty raportów. W prompcie każdej rozmowy, po postaci",
    ),
    (
        "jarvo/zasady krytyczne",
        "KRYTYCZNE.md",
        "profiles/jarvo/ZASADY.md",
        "Zasady krytyczne",
        "Najważniejsze zasady na samym końcu promptu Jarva (ostatni blok `<critical>` z `profiles/jarvo/ZASADY.md`), powtórka zasad z początku, żeby model ich nie zgubił",
    ),
];

const NOTATKI_TOZSAMOSCI_AGENTA: [(&str, &str, &str, &str); 3] = [
    (
        "kim jest {k}",
        "SOUL.md",
        "Kim jest {s}",
        "Postać agenta {s} (`{plik}`): kim jest, dla kogo pracuje, charakter i głos. {s} ma ten tekst w prompcie każdej rozmowy",
    ),
    (
        "zasady pracy {k}",
        "ZASADY.md",
        "Zasady pracy: {s}",
        "Jak {s} pracuje (`{plik}`): zakres, zasady, mapa skilli, formaty. W prompcie każdej rozmowy, po postaci",
    ),
    (
        "zasady krytyczne {k}",
        "KRYTYCZNE.md",
        "Zasady krytyczne: {s}",
        "Najważniejsze zasady na samym końcu promptu agenta {s} (zamykający blok `<critical>` z `{plik}`)",
    ),
];

fn blad_wiedzy(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn lustro(rel_repo: &str) -> String {
    let bez = rel_repo.strip_suffix(".md").unwrap_or(rel_repo);
    format!("{LUSTRO_REPO}/{bez}")
}

fn hub_marki(marka: &str) -> String {
    format!("brands/{marka}/_hub-{marka}")
}

fn tytul_huba_agenta(a: &Map<String, Value>) -> String {
    let emoji = a.get("emoji").and_then(Value::as_str).unwrap_or("");
    let name = a.get("name").and_then(Value::as_str).unwrap_or("");
    let srodek = a
        .get("short")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| a.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or(name);
    let czesci: Vec<String> = [emoji.to_owned(), srodek.to_owned(), format!("({name})")]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect();
    czesci.join(" ")
}

fn sprawdz_marke(marka: Option<&Value>) -> Result<String, Blad> {
    match marka {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.is_empty() => Ok(String::new()),
        Some(Value::String(s)) if MARKA_RE.is_match(s) => Ok(s.clone()),
        _ => Err(blad_wiedzy(
            "Nieprawidłowa marka agenta. Sprawdź przypisanie marki w konfiguracji floty.",
        )),
    }
}

fn hub_agenta(a: &Map<String, Value>) -> Result<(String, String), Blad> {
    let name = a
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| blad_wiedzy("agent bez nazwy"))?;
    let baza = match a.get("short").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(s) => s.to_owned(),
        None => {
            let po = name.replace("jarvo-", "");
            if po.is_empty() { name.to_owned() } else { po }
        }
    };
    let krotki = nazwa_pliku(&baza).replace(' ', "-");
    Ok((format!("agenci/{name}/_hub-{krotki}"), krotki))
}

fn zbierz_md(katalog: &Path, baza: &Path, out: &mut Vec<String>) -> Result<(), Blad> {
    let czytanie = match fs::read_dir(katalog) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Blad::systemu(e, katalog)),
    };
    let mut wpisy: Vec<(OsString, PathBuf)> = Vec::new();
    for w in czytanie {
        let w = w.map_err(|e| Blad::systemu(e, katalog))?;
        wpisy.push((w.file_name(), w.path()));
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa_os, p) in wpisy {
        if p.is_dir() {
            zbierz_md(&p, baza, out)?;
        } else if nazwa_os.to_string_lossy().ends_with(".md") {
            let rel = p
                .strip_prefix(baza)
                .map(|x| skarbiec::as_posix(x))
                .unwrap_or_else(|_| skarbiec::as_posix(&p));
            out.push(rel);
        }
    }
    Ok(())
}

fn zasiej_lustro(sk: &Skarbiec, repo: &Path) -> Result<(usize, HashSet<String>), Blad> {
    let cel = sk.root.join(LUSTRO_REPO);
    let mut pliki = Vec::new();
    zbierz_md(repo, repo, &mut pliki)?;
    pliki.sort();
    let mut nowe: HashSet<String> = HashSet::new();
    let mut zmienione = 0usize;
    for rel in pliki {
        if !LUSTRO_KATALOGI.contains(&rel.split('/').next().unwrap_or("")) {
            continue;
        }
        nowe.insert(rel.clone());
        let src = repo.join(&rel);
        let dst = cel.join(&rel);
        let dane = fs::read(&src).map_err(|e| Blad::systemu(e, &src))?;
        let rozne = match fs::read(&dst) {
            Ok(obecne) => obecne != dane,
            Err(_) => true,
        };
        if rozne {
            if let Some(rodzic) = dst.parent() {
                fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
            }
            fs::write(&dst, &dane).map_err(|e| Blad::systemu(e, &dst))?;
            zmienione += 1;
        }
    }
    for katalog in LUSTRO_KATALOGI {
        let baza = cel.join(katalog);
        if !baza.is_dir() {
            continue;
        }
        let mut stare_md = Vec::new();
        zbierz_md(&baza, &cel, &mut stare_md)?;
        stare_md.sort();
        for rel in stare_md {
            if !nowe.contains(&rel) {
                let p = cel.join(&rel);
                fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
                zmienione += 1;
            }
        }
        let mut katalogi = Vec::new();
        zbierz_katalogi(&baza, &cel, &mut katalogi)?;
        katalogi.sort_by(|a, b| b.cmp(a));
        for rel in katalogi {
            let p = cel.join(&rel);
            if p.is_dir() && fs::read_dir(&p).is_ok_and(|mut r| r.next().is_none()) {
                let _ = fs::remove_dir(&p);
            }
        }
    }
    let w_lustrze: HashSet<String> = nowe.iter().map(|r| lustro(r)).collect();
    Ok((zmienione, w_lustrze))
}

fn zbierz_katalogi(katalog: &Path, baza: &Path, out: &mut Vec<String>) -> Result<(), Blad> {
    let czytanie = match fs::read_dir(katalog) {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };
    let mut wpisy: Vec<(OsString, PathBuf)> = Vec::new();
    for w in czytanie {
        let w = w.map_err(|e| Blad::systemu(e, katalog))?;
        wpisy.push((w.file_name(), w.path()));
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, p) in wpisy {
        if p.is_dir() {
            let rel = p.strip_prefix(baza).map(|x| skarbiec::as_posix(x)).unwrap_or_default();
            out.push(rel);
            zbierz_katalogi(&p, baza, out)?;
        }
    }
    Ok(())
}

fn notatka_skilla(
    s: &Map<String, Value>,
    agenci: &[(String, String, String)],
    znane: &HashSet<String>,
    w_lustrze: &HashSet<String>,
) -> String {
    let nazwa_s = s.get("name").and_then(Value::as_str).unwrap_or("");
    let mut powiazane: Vec<String> = Vec::new();
    for klucz in ["related", "mentions"] {
        if let Some(Value::Array(a)) = s.get(klucz) {
            for v in a {
                if let Some(n) = v.as_str()
                    && znane.contains(n)
                    && n != nazwa_s
                    && !powiazane.iter().any(|x| x == n)
                {
                    powiazane.push(n.to_owned());
                }
            }
        }
    }
    let obce: Vec<String> = match s.get("related") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter(|n| !znane.contains(*n))
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    let mut wiersze: Vec<String> = vec![format!(
        "- agent: {}",
        agenci
            .iter()
            .map(|(hub, nazwa, _)| format!("[[{hub}|{nazwa}]]"))
            .collect::<Vec<_>>()
            .join(", ")
    )];
    let wersja = [
        s.get("version")
            .filter(|v| prawdziwa(*v))
            .map(|v| format!("wersja {}", tekst_pythona(v))),
        s.get("reviewed")
            .filter(|v| prawdziwa(*v))
            .map(|v| format!("przejrzany {}", tekst_pythona(v))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let plik = s
        .get("path")
        .filter(|v| prawdziwa(*v))
        .map(|v| format!("plik w repo: `{}`", tekst_pythona(v)))
        .unwrap_or_default();
    if !wersja.is_empty() || !plik.is_empty() {
        wiersze.push(format!(
            "- {}",
            [wersja, plik]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    if let Some(Value::Array(skrypty)) = s.get("scripts")
        && !skrypty.is_empty()
    {
        wiersze.push(format!(
            "- skrypty: {}",
            skrypty
                .iter()
                .map(|x| format!("`{}`", tekst_pythona(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !powiazane.is_empty() || !obce.is_empty() {
        let mut czesci: Vec<String> = powiazane.iter().map(|n| format!("[[{SKILLE}/{n}|{n}]]")).collect();
        czesci.extend(obce.iter().map(|n| format!("`{n}`")));
        wiersze.push(format!("- powiązane skille: {}", czesci.join(", ")));
    }
    if let Some(Value::Array(sekcje)) = s.get("sections")
        && !sekcje.is_empty()
    {
        wiersze.push(format!(
            "- sekcje: {}",
            sekcje.iter().map(tekst_pythona).collect::<Vec<_>>().join(" · ")
        ));
    }
    let sciezka_s = s.get("path").and_then(Value::as_str).unwrap_or("");
    let katalog = sciezka_s.rsplit_once('/').map_or(sciezka_s, |(a, _)| a);
    if let Some(Value::Array(referencje)) = s.get("references") {
        let materialy: Vec<String> = referencje
            .iter()
            .filter_map(Value::as_str)
            .map(|r| {
                let l = lustro(&format!("{katalog}/references/{r}"));
                if w_lustrze.contains(&l) {
                    format!("[[{l}|{r}]]")
                } else {
                    String::new()
                }
            })
            .filter(|x| !x.is_empty())
            .collect();
        if !materialy.is_empty() {
            wiersze.push(format!("- materiały (references): {}", materialy.join(", ")));
        }
    }
    let opis = s
        .get("description")
        .filter(|v| prawdziwa(*v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "(skill bez opisu)".to_owned());
    let blok = zastap_blok(
        "",
        "skill",
        &format!("## Z repo (SKILL.md i fleet.yaml)\n{}", wiersze.join("\n")),
    );
    format!("# {nazwa_s}\n\n**{opis}**\n\n{}\n", blok.trim())
}

fn zasiej_skille(
    sk: &Skarbiec,
    skille: &BTreeMap<String, (Map<String, Value>, Vec<(String, String, String)>)>,
    w_lustrze: &HashSet<String>,
) -> Result<usize, Blad> {
    let katalog = sk.root.join(SKILLE);
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let znane: HashSet<String> = skille.keys().cloned().collect();
    let mut zmienione = 0usize;
    for (nazwa, (s, agenci)) in skille {
        let rel = format!("{SKILLE}/{nazwa}");
        let tresc = notatka_skilla(s, agenci, &znane, w_lustrze);
        let (stare_fm, stara) = if sk.istnieje(&rel)? {
            let p = sk.plik(&rel)?;
            let tekst = czytaj_tekst_zastepczo(&p)?;
            let (fm, body) = podziel(&tekst);
            (fm, Some(body))
        } else {
            (Map::new(), None)
        };
        if stara.as_ref().is_some_and(|b| b.trim() == tresc.trim()) {
            continue;
        }
        let zrodlo = s
            .get("path")
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "fleet.yaml".to_owned());
        let mut fm = wiedza_pamiec::hub_frontmatter("skill", &zrodlo);
        fm.insert("tagi".to_owned(), Value::Array(vec![Value::String("skill".to_owned())]));
        let utworzono = stare_fm
            .get("utworzono")
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(dzis);
        fm.insert("utworzono".to_owned(), Value::String(utworzono));
        fm.insert("status".to_owned(), Value::String("generowane".to_owned()));
        if agenci.len() == 1 {
            fm.insert("agent".to_owned(), Value::String(agenci[0].2.clone()));
        }
        sk.zapisz_plik(&rel, &sklej(&fm, &tresc))?;
        zmienione += 1;
    }
    if let Ok(czy) = fs::read_dir(&katalog) {
        for wpis in czy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if let Some(stem) = nazwa.strip_suffix(".md")
                && !skille.contains_key(stem)
            {
                let p = wpis.path();
                fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
                zmienione += 1;
            }
        }
    }
    Ok(zmienione)
}

fn nietknieta_ze_starego_zasiewu(obecna: &str, nowa: &str) -> bool {
    let (fm, _) = podziel(obecna);
    let (fm_nowa, _) = podziel(nowa);
    let utworzono = fm.get("utworzono");
    let zmieniono = fm.get("zmieniono");
    let zrodlo = fm.get("zrodlo");
    let wystapienia = fm.get("wystapienia");
    utworzono.is_some_and(prawdziwa)
        && zmieniono == utworzono
        && zrodlo == fm_nowa.get("zrodlo")
        && wystapienia == fm_nowa.get("wystapienia")
}

fn zasiej_bledy(sk: &Skarbiec, katalog: Option<&Path>) -> Result<usize, Blad> {
    let Some(katalog) = katalog.filter(|k| k.is_dir()) else {
        return Ok(0);
    };
    let plik = sk.stan.join(ZASIANE_BLEDY);
    let mut zasiane: Map<String, Value> = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            Ok(Value::Array(a)) => {
                let mut m = Map::new();
                for v in a {
                    if let Value::String(k) = v {
                        m.insert(k, Value::Null);
                    }
                }
                m
            }
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut zmienione = 0usize;
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(czy) = fs::read_dir(katalog) {
        for wpis in czy.flatten() {
            let p = wpis.path();
            if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md") {
                pliki.push(p);
            }
        }
    }
    pliki.sort();
    for p in pliki {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = format!("{KSIEGA}/{}", nfc(&stem));
        let nowa = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let skrot = sha256_hex(nowa.as_bytes());
        if !zasiane.contains_key(&rel) {
            if sk.istnieje(&rel)? {
                zasiane.insert(rel, Value::String(String::new()));
                continue;
            }
        } else {
            let zapisany_val = zasiane.get(&rel).cloned().unwrap_or(Value::Null);
            let zapisany = match &zapisany_val {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            };
            let pusty = matches!(&zapisany_val, Value::String(s) if s.is_empty());
            if pusty || zapisany.as_deref() == Some(skrot.as_str()) || !sk.istnieje(&rel)? {
                continue;
            }
            let obecna = czytaj_tekst_zastepczo(&sk.plik(&rel)?)?;
            if obecna == nowa {
                zasiane.insert(rel, Value::String(skrot));
                continue;
            }
            let nietknieta = if zapisany_val.is_string() {
                match &zapisany {
                    Some(z) => sha256_hex(obecna.as_bytes()) == *z,
                    None => false,
                }
            } else if prawdziwa(&zapisany_val) {
                false
            } else {
                nietknieta_ze_starego_zasiewu(&obecna, &nowa)
            };
            if !nietknieta {
                continue;
            }
        }
        sk.zapisz_plik(&rel, &nowa)?;
        zasiane.insert(rel, Value::String(skrot));
        zmienione += 1;
    }
    let mut posortowane: Vec<(&String, &Value)> = zasiane.iter().collect();
    posortowane.sort_by(|a, b| a.0.cmp(b.0));
    let mut m = Map::new();
    for (k, v) in posortowane {
        m.insert(k.clone(), v.clone());
    }
    let tresc = format!("{}\n", dumps(&Value::Object(m), false, false, Some(1)));
    let zapisana = przenosne_czytaj(&plik).unwrap_or_default();
    if !plik.is_file() || zapisana != tresc {
        fs::create_dir_all(&sk.stan).map_err(|e| Blad::systemu(e, &sk.stan))?;
        fs::write(&plik, tresc.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
    }
    Ok(zmienione)
}

fn przenosne_czytaj(p: &Path) -> Option<String> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 1).ok()
}

fn zasiej_marke(sk: &Skarbiec, marka: &str, a: &Map<String, Value>, hub_agenta_rel: &str) -> Result<(), Blad> {
    let name = a.get("name").and_then(Value::as_str).unwrap_or("");
    let hub = hub_marki(marka);
    let orz = format!("orzeczenia/marki/{marka}");
    if !sk.istnieje(&hub)? {
        let mut fm = wiedza_pamiec::hub_frontmatter("hub", "fleet.yaml");
        fm.insert("agent".to_owned(), Value::String(name.to_owned()));
        let short = a
            .get("short")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(name);
        let body = format!(
            "# Marka {marka}\n\n**Wiedza marki `{marka}`: brand kit i notatki z pracy agenta `{name}`; kompilacja kładzie tu notatki z jego szkiców.**\n\n## Powiązane\n- hub: [[brands/_hub-marki|Marki]]\n- [[{hub_agenta_rel}|{short}]]\n- [[{orz}|Orzeczenia marki {marka}]]\n"
        );
        sk.zapisz_plik(&hub, &sklej(&fm, &body))?;
    }
    if !sk.istnieje(&orz)? {
        let fm = wiedza_pamiec::hub_frontmatter("orzeczenia", "człowiek");
        let body = format!(
            "# Orzeczenia: {marka}\n\n**Korekty od użytkownika dla marki `{marka}`, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[{hub}|Marka {marka}]]\n\n## Linie\n"
        );
        sk.zapisz_plik(&orz, &sklej(&fm, &body))?;
    }
    Ok(())
}

fn dla_czytelnika(tekst: &str) -> String {
    let tekst = tekst.trim_matches('\n');
    let mut out: Vec<String> = Vec::new();
    let mut w_kodzie = false;
    let mut w_krytycznym = false;
    for linia in tekst.lines() {
        let s = linia.trim();
        if s.starts_with("```") {
            w_kodzie = !w_kodzie;
        }
        if !w_kodzie && (s == "<critical>" || s == "</critical>") {
            w_krytycznym = s == "<critical>";
            continue;
        }
        let mut linia_out = linia.to_owned();
        if !w_kodzie && NAGLOWEK_RE.is_match(linia) {
            linia_out = format!("#{linia_out}");
        }
        if w_krytycznym {
            if linia_out.is_empty() {
                out.push(">".to_owned());
            } else {
                out.push(format!("> {linia_out}"));
            }
        } else {
            out.push(linia_out);
        }
    }
    out.join("\n")
}

fn data_pliku(p: &Path) -> String {
    use chrono::{Local, TimeZone};
    let Ok(meta) = fs::metadata(p) else {
        return dzis();
    };
    let Ok(czas) = meta.modified() else {
        return dzis();
    };
    let Ok(od) = czas.duration_since(std::time::UNIX_EPOCH) else {
        return dzis();
    };
    Local
        .timestamp_opt(od.as_secs() as i64, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(dzis)
}

fn zasiej_tozsamosc(sk: &Skarbiec, katalog: Option<&Path>) -> Result<usize, Blad> {
    let Some(katalog) = katalog.filter(|k| k.is_dir()) else {
        return Ok(0);
    };
    let daty: Map<String, Value> = match przenosne::czytaj_tekst(&katalog.join("zrodla.json"), Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut out = 0usize;
    for (rel, nazwa, plik_repo, tytul, opis) in NOTATKI_TOZSAMOSCI {
        let src = katalog.join(nazwa);
        if !src.is_file() {
            continue;
        }
        let info = daty.get(nazwa).and_then(Value::as_object);
        let zmieniono_info = info
            .and_then(|m| m.get("zmieniono"))
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let zmieniono = if DATA_RE.is_match(&zmieniono_info) {
            zmieniono_info
        } else {
            data_pliku(&src)
        };
        let plik = info
            .and_then(|m| m.get("plik"))
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_else(|| plik_repo.to_owned());
        let tresc = przenosne::czytaj_tekst(&src, Kodowanie::Utf8, 10)
            .unwrap_or_else(|_| String::from_utf8_lossy(&fs::read(&src).unwrap_or_default()).into_owned());
        let body = format!(
            "# {tytul}\n\n**{opis}. Zmiana przez repo: w Mózgu „Edytuj”.**\n\n{}\n\n## Powiązane\n- hub: [[jarvo/_hub-jarvo|Jarvo]]\n",
            dla_czytelnika(&tresc)
        );
        if wiedza_pamiec::zapisz_tozsamosc(sk, rel, &body, &zmieniono, &plik, "repo", "", false, "")? {
            out += 1;
        }
    }
    Ok(out)
}

fn nazwy_agenta(agent: &str, meta: &Map<String, Value>) -> (String, String, String) {
    let mut hub = meta
        .get("hub")
        .filter(|v| prawdziwa(*v))
        .map(tekst_pythona)
        .unwrap_or_default();
    if !HUB_AGENTA_RE.is_match(&hub) || hub.split('/').nth(1) != Some(agent) {
        let krotka = nazwa_pliku(agent.strip_prefix("jarvo-").unwrap_or(agent)).replace(' ', "-");
        hub = format!("agenci/{agent}/_hub-{krotka}");
    }
    let k = hub.rsplit_once("/_hub-").map_or(hub.as_str(), |(_, k)| k).to_owned();
    let s = meta
        .get("short")
        .filter(|v| prawdziwa(*v))
        .map(tekst_pythona)
        .unwrap_or_else(|| {
            let mut znaki = k.chars();
            match znaki.next() {
                Some(p) => format!("{}{}", p.to_uppercase(), znaki.as_str().to_lowercase()),
                None => String::new(),
            }
        });
    (hub, k, s)
}

fn sciezki_jarva(sk: &Skarbiec, profil: Option<&Path>) -> Vec<(String, String)> {
    let dane = sk.root.parent().unwrap_or(sk.root.as_path());
    let mut kandydaci: Vec<(&str, PathBuf)> = vec![
        ("dane Jarva", dane.to_path_buf()),
        ("skarbiec", sk.root.clone()),
        ("misje", dane.join("missions")),
        ("robocze", dane.join("workspaces")),
        ("od właściciela", dane.join("inbox")),
        ("stan (indeks, rozmowy panelu, raporty)", sk.stan.clone()),
    ];
    if let Some(p) = profil {
        kandydaci.push(("mój profil", p.to_path_buf()));
        kandydaci.push(("pamięć (MEMORY.md, USER.md)", p.join("memories")));
        kandydaci.push(("skrypty", p.join("scripts")));
        kandydaci.push(("rutyny (jobs.json, raporty)", p.join("cron")));
    }
    kandydaci
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(k, p)| (k.to_owned(), skarbiec::as_posix(&p)))
        .collect()
}

fn zasiej_mape(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    fleet: Option<&Map<String, Value>>,
    profile: Option<&Path>,
    agenci_meta: Option<&Map<String, Value>>,
) -> Result<bool, Blad> {
    let Some(katalog) = katalog.filter(|k| k.join("MAPA.md").is_file()) else {
        return Ok(false);
    };
    let repo = czytaj_tekst_zastepczo(&katalog.join("MAPA.md"))?;
    let nakl_path = katalog.join("MAPA-nakladka.md");
    let nakl = if nakl_path.is_file() {
        czytaj_tekst_zastepczo(&nakl_path)?
    } else {
        String::new()
    };
    let mut agenci: Vec<Map<String, Value>> = Vec::new();
    if let Some(fleet) = fleet
        && let Some(Value::Array(lista)) = fleet.get("agents")
    {
        for a in lista {
            if let Some(obj) = a.as_object() {
                let mut kopia = obj.clone();
                let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
                let hub = agenci_meta
                    .and_then(|m| m.get(name))
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("hub"))
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                kopia.insert("hub".to_owned(), hub);
                agenci.push(kopia);
            }
        }
    }
    let profil = profile.map(|p| p.join(PROFIL_TOZSAMOSCI));
    let cron = match profile {
        Some(p) if p.is_dir() => mapa::zadania_cron_profili(p),
        _ => Vec::new(),
    };
    let arsenal = if sk.istnieje("fleet/arsenal")? {
        czytaj_tekst_zastepczo(&sk.plik("fleet/arsenal")?)?
    } else {
        String::new()
    };
    let d = dzis();
    let mut generowane: BTreeMap<String, String> = BTreeMap::new();
    generowane.insert("agenci".to_owned(), mapa::render_agenci(&agenci));
    generowane.insert("skille".to_owned(), mapa::render_skille(&agenci));
    generowane.insert("arsenal".to_owned(), mapa::render_arsenal(&arsenal));
    let profil_dir = profil.as_deref().filter(|p| p.is_dir());
    generowane.insert(
        "sciezki".to_owned(),
        mapa::render_sciezki(&sciezki_jarva(sk, profil_dir), false),
    );
    let timery = mapa::timery_systemd(None);
    generowane.insert(
        "harmonogram".to_owned(),
        mapa::render_harmonogram(&cron, Some(timery.as_slice()), false),
    );
    let mut zrodla: BTreeMap<String, String> = BTreeMap::new();
    zrodla.insert("agenci".to_owned(), format!("fleet.yaml, {d}"));
    zrodla.insert("skille".to_owned(), format!("fleet.yaml i skille profili, {d}"));
    zrodla.insert("arsenal".to_owned(), format!("`fleet/arsenal`, {d}"));
    zrodla.insert("sciezki".to_owned(), format!("tej instalacji, {d}"));
    zrodla.insert(
        "harmonogram".to_owned(),
        format!("rutyn Hermesa (cron/jobs.json) i timerów systemd, {d}"),
    );
    let daty: Map<String, Value> = match przenosne::czytaj_tekst(&katalog.join("zrodla.json"), Kodowanie::Utf8, 10) {
        Ok(t) => match json_python::parsuj(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut zmiany: Vec<String> = Vec::new();
    for nazwa in ["MAPA.md", "MAPA-nakladka.md"] {
        let zmiana = daty
            .get(nazwa)
            .and_then(Value::as_object)
            .and_then(|m| m.get("zmieniono"))
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_default();
        zmiany.push(zmiana);
    }
    let mut daty_zmian: Vec<String> = zmiany.into_iter().filter(|z| DATA_RE.is_match(z)).collect();
    let zmieniono = if daty_zmian.is_empty() {
        data_pliku(&katalog.join("MAPA.md"))
    } else {
        daty_zmian.sort();
        daty_zmian.pop().unwrap_or_default()
    };
    let hub_jarvo = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
    let body = format!(
        "{}\n## Powiązane\n- hub: [[{TOZSAMOSC}/{hub_jarvo}|Jarvo]]\n",
        mapa::notatka(&repo, Some(nakl.as_str()), &generowane, Some(&zrodla), mapa::TYTUL)
    );
    wiedza_pamiec::zapisz_tozsamosc(
        sk,
        "jarvo/jak działa jarvo",
        &body,
        &zmieniono,
        "profiles/jarvo/MAPA.md",
        "repo",
        "",
        true,
        "",
    )
}

fn zasiej_tozsamosc_agentow(
    sk: &Skarbiec,
    katalog: Option<&Path>,
    profile: Option<&Path>,
    agenci_meta: &Map<String, Value>,
) -> Result<usize, Blad> {
    let Some(baza) = katalog.map(|k| k.join("agenci")).filter(|p| p.is_dir()) else {
        return Ok(0);
    };
    let profile_dir = profile.filter(|p| p.is_dir());
    let cron = profile_dir.map(mapa::zadania_cron_profili).unwrap_or_default();
    let mut out = 0usize;
    let mut katalogi: Vec<PathBuf> = Vec::new();
    if let Ok(czy) = fs::read_dir(&baza) {
        for w in czy.flatten() {
            let p = w.path();
            if p.is_dir() {
                katalogi.push(p);
            }
        }
    }
    katalogi.sort();
    for kat in katalogi {
        let agent = kat
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if agent == PROFIL_TOZSAMOSCI {
            continue;
        }
        let Some(meta) = agenci_meta.get(&agent).and_then(Value::as_object) else {
            continue;
        };
        let (hub, k, s) = nazwy_agenta(&agent, meta);
        let folder = hub.rsplit_once('/').map_or("", |(a, _)| a);
        let powiazane = format!("\n## Powiązane\n- hub: [[{hub}|{s}]]\n");
        let daty: Map<String, Value> = match przenosne::czytaj_tekst(&kat.join("zrodla.json"), Kodowanie::Utf8, 10) {
            Ok(t) => match serde_json::from_str::<Value>(&t) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
        for (wzor, nazwa, tytul, opis) in NOTATKI_TOZSAMOSCI_AGENTA {
            if !kat.join(nazwa).is_file() {
                continue;
            }
            let info = daty.get(nazwa).and_then(Value::as_object);
            let zmieniono_info = info
                .and_then(|m| m.get("zmieniono"))
                .filter(|v| prawdziwa(*v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let zmieniono = if DATA_RE.is_match(&zmieniono_info) {
                zmieniono_info
            } else {
                data_pliku(&kat.join(nazwa))
            };
            let plik = info
                .and_then(|m| m.get("plik"))
                .filter(|v| prawdziwa(*v))
                .map(tekst_pythona)
                .unwrap_or_else(|| format!("profiles/{agent}/{nazwa}"));
            let tytul_f = tytul.replace("{s}", &s);
            let opis_f = opis.replace("{s}", &s).replace("{plik}", &plik);
            let tresc = przenosne::czytaj_tekst(&kat.join(nazwa), Kodowanie::Utf8, 10).unwrap_or_else(|_| {
                String::from_utf8_lossy(&fs::read(&kat.join(nazwa)).unwrap_or_default()).into_owned()
            });
            let body = format!(
                "# {tytul_f}\n\n**{opis_f}. Zmiana przez repo: w Mózgu „Edytuj”.**\n\n{}\n{powiazane}",
                dla_czytelnika(&tresc)
            );
            let rel = format!("{folder}/{}", wzor.replace("{k}", &k));
            if wiedza_pamiec::zapisz_tozsamosc(sk, &rel, &body, &zmieniono, &plik, "repo", "", false, "")? {
                out += 1;
            }
        }
        if !kat.join("MAPA.md").is_file() {
            continue;
        }
        let nakl_path = kat.join("MAPA-nakladka.md");
        let nakl = if nakl_path.is_file() {
            czytaj_tekst_zastepczo(&nakl_path)?
        } else {
            String::new()
        };
        let profil = profile_dir.map(|p| p.join(&agent)).filter(|p| p.is_dir());
        let d = dzis();
        let mut generowane: BTreeMap<String, String> = BTreeMap::new();
        generowane.insert(
            "sciezki".to_owned(),
            mapa::render_sciezki(&sciezki_jarva(sk, profil.as_deref()), false),
        );
        let cron_agenta: Vec<Map<String, Value>> = cron
            .iter()
            .filter(|z| z.get("agent").and_then(Value::as_str) == Some(agent.as_str()))
            .cloned()
            .collect();
        generowane.insert(
            "harmonogram".to_owned(),
            mapa::render_harmonogram(&cron_agenta, None, false),
        );
        let mut zrodla: BTreeMap<String, String> = BTreeMap::new();
        zrodla.insert("sciezki".to_owned(), format!("tej instalacji, {d}"));
        zrodla.insert("harmonogram".to_owned(), format!("rutyn Hermesa (cron/jobs.json), {d}"));
        let info = daty.get("MAPA.md").and_then(Value::as_object);
        let zmieniono_info = info
            .and_then(|m| m.get("zmieniono"))
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let zmieniono = if DATA_RE.is_match(&zmieniono_info) {
            zmieniono_info
        } else {
            data_pliku(&kat.join("MAPA.md"))
        };
        let plik = info
            .and_then(|m| m.get("plik"))
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_else(|| format!("profiles/{agent}/MAPA.md"));
        let repo = czytaj_tekst_zastepczo(&kat.join("MAPA.md"))?;
        let tytul = format!("{s} od A do Z");
        let body = format!(
            "{}{powiazane}",
            mapa::notatka(&repo, Some(nakl.as_str()), &generowane, Some(&zrodla), &tytul)
        );
        let rel = format!("{folder}/jak działa {k}");
        if wiedza_pamiec::zapisz_tozsamosc(sk, &rel, &body, &zmieniono, &plik, "repo", "", true, "")? {
            out += 1;
        }
    }
    Ok(out)
}

fn norm(rel: &str) -> String {
    let s = system::py_strip(rel);
    let s = s.trim_matches('/');
    let s = s.strip_suffix(".md").unwrap_or(s);
    nfc(s)
}

fn przepisz_linki<F: Fn(&str) -> Option<String>>(
    text: &str,
    cele: &HashMap<String, String>,
    rozwiaz: F,
    znane_po: &HashMap<String, String>,
) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut ostatni = 0usize;
    let mut ile = 0usize;
    for caps in skarbiec::LINK_RE.captures_iter(text) {
        let Some(cale) = caps.get(0) else {
            continue;
        };
        out.push_str(&text[ostatni..cale.start()]);
        let cel_raw = system::py_strip(caps.get(1).map_or("", |m| m.as_str()));
        let cel = cel_raw.strip_suffix(".md").unwrap_or(cel_raw);
        let stara = rozwiaz(cel);
        let nowa = stara.as_ref().and_then(|s| cele.get(s));
        let mut zmieniono = false;
        if let Some(nowa) = nowa {
            let zostaw = !cel.contains('/') && znane_po.get(cel) == Some(nowa);
            if !zostaw {
                ile += 1;
                let anchor = caps.get(2).map_or("", |m| m.as_str());
                let etykieta = match caps.get(3) {
                    Some(m) => format!("|{}", m.as_str()),
                    None => String::new(),
                };
                out.push_str(&format!("[[{nowa}{anchor}{etykieta}]]"));
                zmieniono = true;
            }
        }
        if !zmieniono {
            out.push_str(cale.as_str());
        }
        ostatni = cale.end();
    }
    out.push_str(&text[ostatni..]);
    (out, ile)
}

fn hub_notatki(sk: &Skarbiec, rel: &str) -> Result<Option<String>, Blad> {
    let Some((katalog, _)) = rel.rsplit_once('/') else {
        return Ok(None);
    };
    let gora = rel.split('/').next().unwrap_or(rel);
    let d = sk.root.join(katalog);
    if d.is_dir()
        && let Ok(wpisy) = fs::read_dir(&d)
    {
        let mut huby: Vec<String> = wpisy
            .flatten()
            .filter_map(|w| {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with("_hub-") && nazwa.ends_with(".md") {
                    Some(nazwa[..nazwa.len() - 3].to_owned())
                } else {
                    None
                }
            })
            .collect();
        huby.sort();
        if let Some(h) = huby.first() {
            return Ok(Some(format!("{katalog}/{h}")));
        }
    }
    if let Some((hub, _)) = hub_folder(gora) {
        let rel_hub = format!("{gora}/{hub}");
        if sk.istnieje(&rel_hub)? {
            return Ok(Some(rel_hub));
        }
    }
    Ok(None)
}

fn popraw_hub(
    sk: &Skarbiec,
    rel: &str,
    tekst: &str,
    znane: Option<&HashMap<String, String>>,
    zbior: Option<&HashSet<String>>,
    stary_hub: &str,
) -> Result<String, Blad> {
    let gora = rel.split('/').next().unwrap_or(rel);
    if rel.rsplit('/').next().unwrap_or(rel).starts_with("_hub-")
        || skarbiec::SUROWE.iter().any(|p| rel.starts_with(p))
        || rel.starts_with(&format!("{TOZSAMOSC}/"))
        || KOLEJNOSC_TOZSAMOSCI.contains(&rel)
    {
        return Ok(tekst.to_owned());
    }
    let Some(hub) = hub_notatki(sk, rel)? else {
        return Ok(tekst.to_owned());
    };
    let (_fm, body) = podziel(tekst);
    let naglowek = &tekst[..tekst.len() - body.len()];
    let lokalne = if zbior.is_none() || znane.is_none() {
        Some(sk.mapa())
    } else {
        None
    };
    let (zb, zn) = match (zbior, znane, lokalne.as_ref()) {
        (Some(z), Some(k), _) => (z, k),
        (_, _, Some((z, k))) => (z, k),
        _ => unreachable!(),
    };
    let rozw = |c: &str| -> String {
        let cel = system::py_strip(c);
        let cel_bez = cel.strip_suffix(".md").unwrap_or(cel);
        sk.rozwiaz(cel_bez, Some(zn), Some(zb))
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cel.to_owned())
    };
    let body_bez_gen = skarbiec::bez_gen(&body);
    let reczne: Vec<String> = skarbiec::LINK_RE
        .captures_iter(&body_bez_gen)
        .map(|c| rozw(c.get(1).map_or("", |m| m.as_str())))
        .collect();
    if reczne
        .iter()
        .any(|c| c.starts_with(&format!("{gora}/")) && c.rsplit('/').next().unwrap_or(c.as_str()).starts_with("_hub-"))
    {
        return Ok(tekst.to_owned());
    }
    let linie: Vec<(usize, usize, String, String, Option<String>, Option<String>)> = HUB_LINIA_RE
        .captures_iter(&body)
        .filter_map(|c| {
            let m = c.get(0)?;
            Some((
                m.start(),
                m.end(),
                c.get(1).map_or("", |x| x.as_str()).to_owned(),
                c.get(2).map_or("", |x| x.as_str()).to_owned(),
                c.get(3).map(|x| x.as_str().to_owned()),
                c.get(4).map(|x| x.as_str().to_owned()),
            ))
        })
        .collect();
    let wybrany = (if !stary_hub.is_empty() {
        linie.iter().find(|x| rozw(&x.3).as_str() == stary_hub)
    } else {
        None
    })
    .or_else(|| linie.first());
    let Some(m) = wybrany else {
        if let Some(pow) = POWIAZANE_RE.find(&body) {
            let mut out = String::new();
            out.push_str(naglowek);
            out.push_str(&body[..pow.end()]);
            out.push_str(&format!("- hub: [[{hub}]]\n"));
            out.push_str(&body[pow.end()..]);
            return Ok(out);
        }
        return Ok(tekst.to_owned());
    };
    let dawny = rozw(&m.3);
    let etykieta = if m.5.is_some() {
        format!("|{}", sk.wczytaj(&hub)?.tytul)
    } else {
        String::new()
    };
    let anchor = m.4.as_deref().unwrap_or("");
    let mut linia = format!("{}[[{hub}{anchor}{etykieta}]]", m.2);
    let inne = reczne
        .iter()
        .filter(|c| c.split('/').next() != Some(gora) && c.as_str() != dawny.as_str())
        .count();
    if inne == 0 && dawny.split('/').next() != Some(gora) {
        linia.push_str(&format!("\n- [[{dawny}]]"));
    }
    let mut out = String::new();
    out.push_str(naglowek);
    out.push_str(&body[..m.0]);
    out.push_str(&linia);
    out.push_str(&body[m.1..]);
    Ok(out)
}

fn przenies_notatki(
    sk: &Skarbiec,
    mapa: &[(String, String)],
    fm_dodaj: Option<&HashMap<String, Map<String, Value>>>,
    przekieruj: Option<&HashMap<String, String>>,
    pliki: Option<&HashMap<String, String>>,
) -> Result<(), Blad> {
    let (zbior, znane) = sk.mapa();
    let mut bledy: Vec<String> = Vec::new();
    let mut liczba_nowych: HashMap<&str, usize> = HashMap::new();
    for (_, nowa) in mapa {
        *liczba_nowych.entry(nowa.as_str()).or_insert(0) += 1;
    }
    for (stara, nowa) in mapa {
        if !zbior.contains(stara) {
            bledy.push(format!("nie ma notatki `{stara}`"));
        } else if sk.istnieje(nowa)? || liczba_nowych.get(nowa.as_str()).copied().unwrap_or(0) > 1 {
            bledy.push(format!("`{nowa}` już istnieje"));
        } else if let Err(e) = sk.plik(nowa) {
            bledy.push(format!("{e}"));
        }
    }
    if !bledy.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nic nie przeniesione: {}", bledy.join("; ")),
        ));
    }
    let mut cele: HashMap<String, String> = HashMap::new();
    for (stara, nowa) in mapa {
        let cel = przekieruj
            .and_then(|p| p.get(stara))
            .cloned()
            .unwrap_or_else(|| nowa.clone());
        cele.insert(stara.clone(), cel);
    }
    let mut stare_huby: HashMap<String, String> = HashMap::new();
    for (stara, nowa) in mapa {
        stare_huby.insert(nowa.clone(), hub_notatki(sk, stara)?.unwrap_or_default());
    }
    for (stara, nowa) in mapa {
        let p = sk.plik(stara)?;
        let mut tekst = czytaj_tekst_zastepczo(&p)?;
        if let Some(dodaj) = fm_dodaj.and_then(|m| m.get(stara))
            && !dodaj.is_empty()
        {
            let (mut fm, body) = podziel(&tekst);
            for (k, v) in dodaj {
                fm.insert(k.clone(), v.clone());
            }
            tekst = sklej(&fm, &body);
        }
        sk.zapisz_plik(nowa, &tekst)?;
    }
    if let Some(pliki) = pliki {
        for (stara, nowa) in pliki {
            let cel = sk.root.join(nowa);
            if let Some(parent) = cel.parent() {
                fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
            }
            skarbiec::zamien_plik(&sk.root.join(stara), &cel)?;
        }
    }
    let mut katalogi: HashSet<PathBuf> = HashSet::new();
    let mut stare_nazwy: Vec<&String> = mapa.iter().map(|(s, _)| s).collect();
    if let Some(pliki) = pliki {
        stare_nazwy.extend(pliki.keys());
    }
    for stara in stare_nazwy {
        let baza = stara.strip_suffix(".md").unwrap_or(stara.as_str());
        let p = sk.root.join(format!("{baza}.md"));
        if p.is_file() {
            let _ = fs::remove_file(&p);
        }
        if let Some(parent) = p.parent() {
            katalogi.insert(parent.to_path_buf());
        }
    }
    let mut kats: Vec<PathBuf> = katalogi.into_iter().collect();
    kats.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for mut d in kats {
        while d != sk.root && d.is_dir() && fs::read_dir(&d).map(|mut it| it.next().is_none()).unwrap_or(false) {
            if fs::remove_dir(&d).is_err() {
                break;
            }
            match d.parent() {
                Some(p) => d = p.to_path_buf(),
                None => break,
            }
        }
    }
    let klucze: HashSet<&str> = mapa.iter().map(|(s, _)| s.as_str()).collect();
    let mut po: BTreeSet<String> = zbior.iter().filter(|r| !klucze.contains(r.as_str())).cloned().collect();
    for (_, nowa) in mapa {
        po.insert(nowa.clone());
    }
    let mut znane_po: HashMap<String, String> = HashMap::new();
    for rel in &po {
        let nazwa = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
        znane_po.entry(nazwa).or_insert_with(|| rel.clone());
    }
    let mapa_lookup: HashMap<&str, &str> = mapa.iter().map(|(s, n)| (s.as_str(), n.as_str())).collect();
    let po_zbior: HashSet<String> = po.iter().cloned().collect();
    let rozwiaz = |c: &str| -> Option<String> {
        if mapa_lookup.contains_key(c) {
            Some(c.to_owned())
        } else {
            sk.rozwiaz(c, Some(&znane), Some(&zbior)).ok().flatten()
        }
    };
    let przeniesione: HashSet<&str> = mapa.iter().map(|(_, n)| n.as_str()).collect();
    for rel in &po {
        if rel.starts_with(&format!("{LUSTRO_REPO}/")) {
            continue;
        }
        let p = sk.plik(rel)?;
        let tekst = czytaj_tekst_zastepczo(&p)?;
        let (mut nowy, _) = przepisz_linki(&tekst, &cele, &rozwiaz, &znane_po);
        if przeniesione.contains(rel.as_str()) {
            let stary_hub = stare_huby.get(rel).cloned().unwrap_or_default();
            let stary_hub_cel = cele.get(&stary_hub).cloned().unwrap_or(stary_hub);
            let poprawiona = popraw_hub(sk, rel, &nowy, Some(&znane_po), Some(&po_zbior), &stary_hub_cel)?;
            if poprawiona != nowy {
                nowy = poprawiona;
            }
        }
        let (mut fm, body) = podziel(&nowy);
        let zast = norm(&skarbiec::wartosc_str_or_empty(&fm, "zastapiona_przez"));
        if let Some(nowa_cel) = cele.get(&zast) {
            fm.insert("zastapiona_przez".to_owned(), Value::String(nowa_cel.clone()));
            nowy = sklej(&fm, &body);
        }
        if nowy != tekst {
            sk.zapisz_plik(rel, &nowy)?;
        }
    }
    Ok(())
}

fn chronione(rel: &str) -> Option<&'static str> {
    let gora = rel.split('/').next().unwrap_or(rel);
    if skarbiec::folder_info(rel).is_some()
        || hub_folder(gora).is_some_and(|(hub, _)| format!("{gora}/{hub}").as_str() == rel)
        || rel == "_hub-skarbiec"
    {
        return Some("folderu skarbca ani jego huba nie ruszam (zmień FOLDERY_SKARBCA w wiedza.py)");
    }
    if rel.starts_with("zrodla/") || rel.starts_with("skrzynka/") || gora == "zrodla" || gora == "skrzynka" {
        return Some("źródła i szkice nie są wiedzą (archiwizuję notatki)");
    }
    if gora == TOZSAMOSC {
        return Some("tożsamość Jarva generuje zasiew (zmiana przez repo albo pamięć)");
    }
    if gora == ARCHIWUM {
        return Some("już w archiwum");
    }
    None
}

fn zbierz_pliki(katalog: &Path, out: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Ok(());
    };
    for w in wpisy.flatten() {
        let p = w.path();
        let Ok(ft) = w.file_type() else {
            continue;
        };
        if ft.is_dir() {
            zbierz_pliki(&p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn archiwizuj(sk: &Skarbiec, sciezki: &[String], powod: &str, zastapiona_przez: &str) -> Result<(), Blad> {
    let powod = system::py_split(powod).collect::<Vec<_>>().join(" ");
    if powod.is_empty() {
        return Err(blad_wiedzy("podaj powód (--powod)"));
    }
    let nastepca = norm(zastapiona_przez);
    let mut notatki: Vec<String> = Vec::new();
    let mut zalaczniki: HashMap<String, String> = HashMap::new();
    let wszystkie = sk.pliki();
    let mut bledy: Vec<String> = Vec::new();
    for s_raw in sciezki {
        let s = norm(s_raw);
        if let Some(blad) = chronione(&s) {
            bledy.push(format!("`{s}`: {blad}"));
            continue;
        }
        let katalog = sk.root.join(&s);
        if katalog.is_dir() {
            let prefiks = format!("{s}/");
            for r in &wszystkie {
                if r.starts_with(&prefiks) {
                    notatki.push(r.clone());
                }
            }
            let mut pliki = Vec::new();
            zbierz_pliki(&katalog, &mut pliki)?;
            pliki.sort_by_key(|p| jarvo_rdzen::fundament::sciezka::tekst_sciezki(p));
            for p in pliki {
                if p.extension().and_then(|e| e.to_str()) == Some("md") {
                    continue;
                }
                let r = skarbiec::as_posix(p.strip_prefix(&sk.root).unwrap_or(p.as_path()));
                zalaczniki.insert(r.clone(), format!("{ARCHIWUM}/{r}"));
            }
        } else if sk.istnieje(&s)? {
            notatki.push(s);
        } else {
            bledy.push(format!("`{s}`: nie ma takiej notatki ani katalogu"));
        }
    }
    let mut widziane: HashSet<String> = HashSet::new();
    notatki.retain(|n| widziane.insert(n.clone()));
    if !nastepca.is_empty()
        && (notatki.contains(&nastepca) || nastepca.starts_with(&format!("{ARCHIWUM}/")) || !sk.istnieje(&nastepca)?)
    {
        bledy.push(format!(
            "następca `{nastepca}` musi być istniejącą notatką spoza archiwum i spoza archiwizowanych"
        ));
    }
    if !bledy.is_empty() {
        let razem = sciezki.len() + usize::from(!nastepca.is_empty());
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "nic nie zarchiwizowane, popraw {} z {razem}: {}",
                bledy.len(),
                bledy.join("; ")
            ),
        ));
    }
    if notatki.is_empty() {
        return Err(blad_wiedzy("nic do archiwizacji (katalog bez notatek)"));
    }
    let mut fm = Map::new();
    fm.insert("status".to_owned(), Value::String("wycofana".to_owned()));
    fm.insert("wycofano".to_owned(), Value::String(dzis()));
    fm.insert("powod".to_owned(), Value::String(powod));
    if !nastepca.is_empty() {
        fm.insert("zastapiona_przez".to_owned(), Value::String(nastepca.clone()));
    }
    let mapa: Vec<(String, String)> = notatki.iter().map(|s| (s.clone(), format!("{ARCHIWUM}/{s}"))).collect();
    let mut fm_dodaj: HashMap<String, Map<String, Value>> = HashMap::new();
    for s in &notatki {
        fm_dodaj.insert(s.clone(), fm.clone());
    }
    let przekieruj: Option<HashMap<String, String>> = if nastepca.is_empty() {
        None
    } else {
        let mut m = HashMap::new();
        for s in &notatki {
            m.insert(s.clone(), nastepca.clone());
        }
        Some(m)
    };
    przenies_notatki(sk, &mapa, Some(&fm_dodaj), przekieruj.as_ref(), Some(&zalaczniki))
}

fn odswiez_hub_jarva(sk: &Skarbiec, orzeczenia_jarva: &str) -> Result<(), Blad> {
    wiedza_pamiec::zapewnij_hub(sk, TOZSAMOSC)?;
    let hub = hub_folder(TOZSAMOSC).map(|(h, _)| h).unwrap_or("_hub-jarvo");
    let rel = format!("{TOZSAMOSC}/{hub}");
    let mut linie: Vec<String> = Vec::new();
    for s in KOLEJNOSC_TOZSAMOSCI {
        if sk.istnieje(s)? {
            let n = sk.wczytaj(s)?;
            let s_krotkie: String = n.streszczenie.chars().take(110).collect();
            linie.push(format!(
                "- [[{s}|{}]]{}",
                n.tytul,
                if s_krotkie.is_empty() {
                    String::new()
                } else {
                    format!(" · {s_krotkie}")
                }
            ));
        }
    }
    for (s, etykieta) in [
        (orzeczenia_jarva, "Twoje poprawki dla Jarva (orzeczenia)"),
        ("orzeczenia/wszyscy", "Poprawki dla całej floty (orzeczenia)"),
    ] {
        if !s.is_empty() && sk.istnieje(s)? {
            linie.push(format!("- [[{s}|{etykieta}]]"));
        }
    }
    let p = sk.plik(&rel)?;
    let tekst = czytaj_tekst_zastepczo(&p)?;
    let nowy = zastap_blok(
        &tekst,
        "tozsamosc",
        &format!(
            "## Tożsamość i pamięć\n{}",
            if linie.is_empty() {
                "_jeszcze pusto_".to_owned()
            } else {
                linie.join("\n")
            }
        ),
    );
    if nowy != tekst {
        sk.zapisz_plik(&rel, &nowy)?;
    }
    Ok(())
}

/// Zasiew skarbca (`wiedza.py zasiej`): zwraca linie wyjścia (bez wcięcia instalatora).
pub fn zasiej(jd: &Path, build: &Path, repo_app: &Path, dane: &Path) -> Result<Vec<String>, Blad> {
    let root = jd.join("knowledge");
    let stan = jd.join("state");
    fs::create_dir_all(&root).map_err(|e| Blad::systemu(e, &root))?;
    fs::create_dir_all(&stan).map_err(|e| Blad::systemu(e, &stan))?;
    let sk = Skarbiec::nowy(&root, &stan)?;
    for f in FOLDERY_SKARBCA
        .iter()
        .map(|f| f.nazwa)
        .filter(|n| !n.is_empty())
        .chain(FOLDERY_DODATKOWE)
    {
        let d = root.join(f);
        fs::create_dir_all(&d).map_err(|e| Blad::systemu(e, &d))?;
    }
    let fleet_path = build.join("wiedza").join("fleet.json");
    let fleet_tekst = przenosne::czytaj_tekst(&fleet_path, Kodowanie::Utf8, 10)?;
    let fleet_val: Value =
        json_python::parsuj(&fleet_tekst).map_err(|e| blad_wiedzy(format!("{}: {e}", fleet_path.display())))?;
    let fleet = match &fleet_val {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    let fleet_agenci: Vec<Map<String, Value>> = fleet
        .get("agents")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_object).cloned().collect())
        .unwrap_or_default();
    for a in &fleet_agenci {
        sprawdz_marke(a.get("marka"))?;
    }
    let mut huby = 0usize;
    let mut agenci_utworzeni = 0usize;
    let mut repo_zmienione = 0usize;
    let mut w_lustrze: HashSet<String> = HashSet::new();
    let repo_buildu = build.join("wiedza").join("repo");
    if repo_buildu.is_dir() {
        let (ile, zbior) = zasiej_lustro(&sk, &repo_buildu)?;
        repo_zmienione = ile;
        w_lustrze = zbior;
    }
    let schema = repo_app.join("wiedza").join("SCHEMA.md");
    if schema.exists() {
        let cel = root.join("SCHEMA.md");
        fs::copy(&schema, &cel).map_err(|e| Blad::systemu(e, &schema))?;
    }
    for folder in FOLDERY_SKARBCA.iter().map(|f| f.nazwa) {
        if hub_folder(folder).is_some() && wiedza_pamiec::zapewnij_hub(&sk, folder)? {
            huby += 1;
        }
    }
    let mut linie: Vec<String> = Vec::new();
    for f in FOLDERY_SKARBCA.iter() {
        if !f.nazwa.is_empty() && !f.hub.is_empty() {
            linie.push(format!("- [[{}/{}|{}]] · {}", f.nazwa, f.hub, f.tytul, f.opis));
        }
    }
    linie.push("- [[INDEX|Indeks]] · każda notatka jedną linią".to_owned());
    linie.push("- [[LOG|Dziennik]] · co się działo ze skarbcem".to_owned());
    linie.push("- [[LINT|Lint]] · ostatni raport zdrowia".to_owned());
    linie.push("- [[SCHEMA|Schemat]] · zasady skarbca".to_owned());
    let hub_main = hub_folder("").map(|(h, _)| h).unwrap_or("_hub-skarbiec");
    let p_main = sk.plik(hub_main)?;
    let tekst_main = czytaj_tekst_zastepczo(&p_main)?;
    let nowy_main = zastap_blok(&tekst_main, "huby", &format!("## Foldery\n{}", linie.join("\n")));
    sk.zapisz_plik(hub_main, &nowy_main)?;

    let poprzednie: Map<String, Value> =
        match przenosne::czytaj_tekst(&stan.join("wiedza-agenci.json"), Kodowanie::Utf8, 10) {
            Ok(t) => match serde_json::from_str::<Value>(&t) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            },
            Err(_) => Map::new(),
        };
    let mut agenci_meta = Map::new();
    let mut skille_floty: BTreeMap<String, (Map<String, Value>, Vec<(String, String, String)>)> = BTreeMap::new();
    for a in &fleet_agenci {
        let name = a
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| blad_wiedzy("agent bez nazwy w fleet.json"))?
            .to_owned();
        let (hub, krotki) = hub_agenta(a)?;
        let orz = format!("orzeczenia/{krotki}");
        let description = a.get("description").and_then(Value::as_str).unwrap_or("");
        let opis = system::py_split(description).collect::<Vec<_>>().join(" ");
        let marka = sprawdz_marke(a.get("marka"))?;
        let mut meta = Map::new();
        meta.insert("hub".to_owned(), Value::String(hub.clone()));
        meta.insert("orzeczenia".to_owned(), Value::String(orz.clone()));
        let short = a
            .get("short")
            .filter(|v| prawdziwa(*v))
            .cloned()
            .unwrap_or_else(|| Value::String(krotki.clone()));
        meta.insert("short".to_owned(), short.clone());
        meta.insert(
            "title".to_owned(),
            a.get("title").cloned().unwrap_or_else(|| Value::String(String::new())),
        );
        meta.insert("opis".to_owned(), Value::String(opis.clone()));
        if !marka.is_empty() {
            meta.insert("marka".to_owned(), Value::String(marka.clone()));
        }
        agenci_meta.insert(name.clone(), Value::Object(meta));
        if !sk.istnieje(&hub)? {
            let tytul = tytul_huba_agenta(a);
            let body = format!(
                "# {tytul}\n\n**{}**\n\n## Powiązane\n- hub: [[agenci/_hub-agenci|Agenci]]\n- [[{orz}|Orzeczenia: {}]]\n- [[fleet/lekcje|Księga lekcji floty]]\n",
                system::py_strip(description),
                short.as_str().map(str::to_owned).unwrap_or_else(|| krotki.clone())
            );
            let mut fm = wiedza_pamiec::hub_frontmatter("agent", "fleet.yaml");
            fm.insert("agent".to_owned(), Value::String(name.clone()));
            sk.zapisz_plik(&hub, &sklej(&fm, &body))?;
            agenci_utworzeni += 1;
        }
        let skille_lista: Vec<Map<String, Value>> = a
            .get("skills")
            .and_then(Value::as_array)
            .map(|x| x.iter().filter_map(Value::as_object).cloned().collect())
            .unwrap_or_default();
        let skille_txt = if skille_lista.is_empty() {
            "_brak_".to_owned()
        } else {
            skille_lista
                .iter()
                .map(|s| {
                    let ns = s.get("name").and_then(Value::as_str).unwrap_or("");
                    let ds = s.get("description").and_then(Value::as_str).unwrap_or("");
                    format!("- [[{SKILLE}/{ns}|{ns}]]: {}", system::py_strip(ds))
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let skrypty = a
            .get("scripts")
            .and_then(Value::as_array)
            .map(|x| {
                x.iter()
                    .map(|v| format!("`{}`", tekst_pythona(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "_brak_".to_owned());
        let mut mcp_linia = String::new();
        let mcp: Vec<String> = a
            .get("mcp")
            .and_then(Value::as_array)
            .map(|x| x.iter().filter_map(Value::as_object).map(serwer_mcp).collect())
            .unwrap_or_default();
        if !mcp.is_empty() {
            mcp_linia.push_str(&format!("\n- serwery MCP: {}", mcp.join("; ")));
        }
        if let Some(env) = a.get("env").and_then(Value::as_array)
            && !env.is_empty()
        {
            mcp_linia.push_str(&format!(
                "\n- zmienne środowiska (same nazwy, wartości w .env): {}",
                env.iter()
                    .map(|e| format!("`{}`", tekst_pythona(e)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(tools) = a.get("tools").and_then(Value::as_array)
            && !tools.is_empty()
        {
            mcp_linia.push_str(&format!(
                "\n- narzędzia (toolbox.yaml, {}): {}",
                tools.len(),
                tools
                    .iter()
                    .map(|x| format!("`{}`", tekst_pythona(x)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(evals) = a.get("evals").and_then(Value::as_array)
            && !evals.is_empty()
        {
            mcp_linia.push_str(&format!(
                "\n- evals ({}): {}",
                evals.len(),
                evals
                    .iter()
                    .filter_map(Value::as_object)
                    .map(|e| format!("`{}`", e.get("id").map(tekst_pythona).unwrap_or_default()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let pliki_repo = [
            ("SOUL.md", "postać (SOUL)"),
            ("ZASADY.md", "zasady pracy"),
            ("README.md", "README"),
            ("quality/rubric.md", "rubryka"),
            ("CHANGELOG.md", "wszystkie zmiany"),
        ];
        let z_repo: Vec<String> = pliki_repo
            .iter()
            .filter_map(|(r, etykieta)| {
                let l = lustro(&format!("profiles/{name}/{r}"));
                w_lustrze.contains(&l).then(|| format!("[[{l}|{etykieta}]]"))
            })
            .collect();
        if !z_repo.is_empty() {
            mcp_linia.push_str(&format!("\n- z repo: {}", z_repo.join(" · ")));
        }
        let zewn = a
            .get("external_skills")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut zewn_linia = if zewn.is_empty() {
            String::new()
        } else {
            format!(
                "\n- skille zewnętrzne ({}): {}",
                zewn.len(),
                zewn.iter()
                    .map(|s| format!("`{}`", tekst_pythona(s)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let wsp = a
            .get("shared_skills")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !wsp.is_empty() {
            zewn_linia = format!(
                "\n- skille wspólne floty ({}): {}{}",
                wsp.len(),
                wsp.iter()
                    .filter_map(Value::as_object)
                    .map(|s| {
                        let ns = s.get("name").and_then(Value::as_str).unwrap_or("");
                        format!("[[{SKILLE}/{ns}|{ns}]]")
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                zewn_linia
            );
        }
        for s in skille_lista.iter().chain(wsp.iter().filter_map(Value::as_object)) {
            let ns = s.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            let wejscie = skille_floty.entry(ns).or_insert_with(|| ((*s).clone(), Vec::new()));
            wejscie.1.push((
                hub.clone(),
                short.as_str().map(str::to_owned).unwrap_or_else(|| krotki.clone()),
                name.clone(),
            ));
        }
        let zmiany_linia = match a.get("changes").and_then(Value::as_array) {
            Some(z) if !z.is_empty() => {
                let sekcja = a
                    .get("changes_section")
                    .filter(|v| prawdziwa(*v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "najnowsze".to_owned());
                let mut s = format!("\n- ostatnie zmiany (CHANGELOG profilu, {sekcja}):");
                for x in z {
                    s.push_str(&format!("\n  - {}", tekst_pythona(x)));
                }
                s
            }
            _ => String::new(),
        };
        let mut uchwyt = if let Some(h) = a.get("handle").filter(|v| prawdziwa(*v)) {
            format!("uchwyt: @{} · ", tekst_pythona(h))
        } else {
            String::new()
        };
        if !marka.is_empty() {
            uchwyt.push_str(&format!("marka: [[{}|{marka}]] · ", hub_marki(&marka)));
        }
        let rozmowa = if name == "jarvo" || !marka.is_empty() || a.get("wlasny").is_some_and(prawdziwa) {
            " · rozmowa w panelu"
        } else {
            ""
        };
        let rola = a.get("kind").map(tekst_pythona).unwrap_or_default();
        let autonomia = a.get("autonomy_max").map(tekst_pythona).unwrap_or_default();
        let pokoj = a
            .get("label")
            .or_else(|| a.get("room"))
            .map(tekst_pythona)
            .unwrap_or_default();
        let room = a.get("room").map(tekst_pythona).unwrap_or_default();
        let generuj = format!(
            "## Z rejestru floty (fleet.yaml)\n- rola: {rola} · autonomia: {autonomia} · {uchwyt}pokój HQ: {pokoj} (`{room}`){rozmowa}\n- skille ({}):\n{skille_txt}{zewn_linia}\n- skrypty: {skrypty}{mcp_linia}{zmiany_linia}",
            skille_lista.len()
        );
        let mut tekst = czytaj_tekst_zastepczo(&sk.plik(&hub)?)?;
        let stary = poprzednie
            .get(&name)
            .and_then(Value::as_object)
            .and_then(|m| m.get("opis"))
            .and_then(Value::as_str);
        if let Some(m) = TYTUL_HUB_RE.captures(&tekst) {
            let obecny = m.get(2).map_or("", |x| x.as_str());
            if !opis.is_empty() && obecny != opis && (stary.is_none() || stary == Some(obecny)) {
                let start = m.get(2).map_or(0, |x| x.start());
                let end = m.get(2).map_or(0, |x| x.end());
                tekst = format!("{}**{opis}**{}", &tekst[..start.saturating_sub(2)], &tekst[end + 2..]);
            }
        }
        let tytul = tytul_huba_agenta(a);
        let wzor_tytul = Regex::new(&format!(r"(?m)^# .*\({}\)[ \t]*$", regex::escape(&name))).expect("tytul huba");
        tekst = wzor_tytul
            .replacen(&tekst, 1, |_: &regex::Captures<'_>| format!("# {tytul}"))
            .into_owned();
        tekst = zastap_blok(&tekst, "fleet", &generuj);
        sk.zapisz_plik(&hub, &tekst)?;
        if !sk.istnieje(&orz)? {
            let short_label = short.as_str().map(str::to_owned).unwrap_or_else(|| krotki.clone());
            let mut fm = wiedza_pamiec::hub_frontmatter("orzeczenia", "człowiek");
            fm.insert("agent".to_owned(), Value::String(name.clone()));
            let body = format!(
                "# Orzeczenia: {short_label}\n\n**Korekty od użytkownika dla `{name}`, jedna datowana linia każda; agent czyta je przed każdą turą.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[{hub}|{short_label}]]\n\n## Linie\n"
            );
            sk.zapisz_plik(&orz, &sklej(&fm, &body))?;
        }
        if !marka.is_empty() {
            zasiej_marke(&sk, &marka, a, &hub)?;
        }
    }
    let w_flocie: HashSet<String> = fleet_agenci
        .iter()
        .filter_map(|a| a.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut archiwum: Vec<String> = Vec::new();
    let agenci_dir = root.join("agenci");
    if agenci_dir.is_dir() {
        let mut huby_agentow: Vec<PathBuf> = Vec::new();
        if let Ok(czy) = fs::read_dir(&agenci_dir) {
            for w in czy.flatten() {
                let p = w.path();
                if p.is_dir()
                    && let Ok(czy2) = fs::read_dir(&p)
                {
                    for w2 in czy2.flatten() {
                        let nazwa = w2.file_name().to_string_lossy().into_owned();
                        if nazwa.starts_with("_hub-") && nazwa.ends_with(".md") {
                            huby_agentow.push(w2.path());
                        }
                    }
                }
            }
        }
        huby_agentow.sort();
        for hub_path in huby_agentow {
            let rel_h = sk.rel(&hub_path);
            let agent = sk
                .wczytaj(&rel_h)
                .ok()
                .and_then(|n| n.fm.get("agent").cloned())
                .filter(prawdziwa)
                .map(|v| tekst_pythona(&v))
                .unwrap_or_default();
            if agent.is_empty() || w_flocie.contains(&agent) || rel_h.split('/').nth(1) != Some(agent.as_str()) {
                continue;
            }
            let tekst = czytaj_tekst_zastepczo(&hub_path)?;
            let nowy = zastap_blok(
                &tekst,
                "fleet",
                &format!(
                    "## Z rejestru floty (fleet.yaml)\n- `{agent}` nie ma już we flocie (zasiew {}): hub i notatki to historia w archiwum",
                    dzis()
                ),
            );
            sk.zapisz_plik(&rel_h, &nowy)?;
            let stem = hub_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let krotki = stem.strip_prefix("_hub-").unwrap_or(&stem).to_owned();
            let orz = format!("orzeczenia/{krotki}");
            let mut sciezki = vec![format!("agenci/{agent}")];
            if sk.istnieje(&orz)? && orz != "orzeczenia/wszyscy" {
                sciezki.push(orz);
            }
            archiwizuj(&sk, &sciezki, "agent wycofany z floty", "")?;
            archiwum.extend(sciezki);
        }
    }
    let tresc_meta = dumps(&Value::Object(agenci_meta.clone()), false, false, Some(1));
    przenosne::zapisz_tekst(&stan.join("wiedza-agenci.json"), &tresc_meta, None)?;
    let mut znane_skrypty: Vec<String> = fleet_agenci
        .iter()
        .flat_map(|a| {
            a.get("scripts")
                .and_then(Value::as_array)
                .map(|x| x.iter().map(tekst_pythona).collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .collect();
    if let Some(Value::Array(a)) = fleet.get("repo_scripts") {
        znane_skrypty.extend(a.iter().map(tekst_pythona));
    }
    znane_skrypty.sort();
    znane_skrypty.dedup();
    let mut kod_m = Map::new();
    kod_m.insert(
        "skrypty".to_owned(),
        Value::Array(znane_skrypty.into_iter().map(Value::String).collect()),
    );
    przenosne::zapisz_tekst(
        &stan.join("wiedza-kod.json"),
        &dumps(&Value::Object(kod_m), false, false, Some(1)),
        None,
    )?;
    let skille_zmienione = zasiej_skille(&sk, &skille_floty, &w_lustrze)?;
    if !sk.istnieje("orzeczenia/wszyscy")? {
        let fm = wiedza_pamiec::hub_frontmatter("orzeczenia", "człowiek");
        let body = "# Orzeczenia: wszyscy\n\n**Korekty od użytkownika dla całej floty, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n\n## Linie\n";
        sk.zapisz_plik("orzeczenia/wszyscy", &sklej(&fm, body))?;
    }
    if !sk.istnieje("fleet/lekcje")? {
        let fm = wiedza_pamiec::hub_frontmatter("lekcja", "przegląd tygodnia (skill fleet-improvement)");
        let body = "# Księga lekcji floty\n\n**Obserwacje z pracy floty: jedna linia = jedna sprawdzalna reguła z licznikiem potwierdzeń.**\n\n## Powiązane\n- hub: [[agenci/_hub-agenci|Agenci]]\n";
        sk.zapisz_plik("fleet/lekcje", &sklej(&fm, body))?;
    }
    let bledy_zmienione = zasiej_bledy(&sk, Some(&repo_app.join("wiedza").join("bledy")))?;
    let docs_path = repo_app.join("docs");
    let katalog_docs = root.join(LUSTRO_REPO);
    let mut docs_skopiowane = 0usize;
    if docs_path.is_dir() {
        let mut pliki: Vec<(String, PathBuf)> = Vec::new();
        if let Ok(czy) = fs::read_dir(&docs_path) {
            for w in czy.flatten() {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if nazwa.ends_with(".md") && w.path().is_file() {
                    pliki.push((nazwa, w.path()));
                }
            }
        }
        pliki.sort();
        let mut nazwy: HashSet<String> = HashSet::new();
        for (nazwa, src) in pliki {
            let cel = katalog_docs.join(&nazwa);
            fs::copy(&src, &cel).map_err(|e| Blad::systemu(e, &src))?;
            nazwy.insert(nazwa);
            docs_skopiowane += 1;
        }
        if let Ok(czy) = fs::read_dir(&katalog_docs) {
            for w in czy.flatten() {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if nazwa.ends_with(".md") && !nazwy.contains(&nazwa) {
                    let p = w.path();
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
    let mut docs_w: Vec<String> = Vec::new();
    if let Ok(czy) = fs::read_dir(&katalog_docs) {
        for w in czy.flatten() {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".md") {
                docs_w.push(nazwa.trim_end_matches(".md").to_owned());
            }
        }
    }
    docs_w.sort();
    let mut linie_repo: Vec<String> = docs_w.iter().map(|n| format!("- [[{LUSTRO_REPO}/{n}|{n}]]")).collect();
    if w_lustrze.contains(&format!("{LUSTRO_REPO}/vendor/zrodla")) {
        linie_repo.push(format!(
            "- [[{LUSTRO_REPO}/vendor/zrodla|Źródła zewnętrzne]] · repo, z których bierzemy, i ich status"
        ));
    }
    if !linie_repo.is_empty() {
        let p = sk.plik(hub_main)?;
        let tekst = czytaj_tekst_zastepczo(&p)?;
        let nowy = zastap_blok(
            &tekst,
            "repo",
            &format!("## Z repo (kopia przy wdrożeniu)\n{}", linie_repo.join("\n")),
        );
        sk.zapisz_plik(hub_main, &nowy)?;
    }
    // `wiedza.py`: bez `--profile` katalog profili to `sk.root.parent.parent / "profiles"`, czyli po `resolve()`
    // skarbca (na macOS `/var` do `/private/var`, na Windows krótka nazwa 8.3 i dowiązania).
    let profile = sk
        .root
        .parent()
        .map(|p| p.parent().unwrap_or(p).join("profiles"))
        .unwrap_or_else(|| dane.join("profiles"));
    let tozsamosc_dir = build.join("wiedza").join("tozsamosc");
    let tozsamosc_katalog = tozsamosc_dir.is_dir().then_some(tozsamosc_dir);
    let mut tozsamosc = zasiej_tozsamosc(&sk, tozsamosc_katalog.as_deref())?;
    if zasiej_mape(
        &sk,
        tozsamosc_katalog.as_deref(),
        Some(&fleet),
        Some(profile.as_path()),
        Some(&agenci_meta),
    )? {
        tozsamosc += 1;
    }
    tozsamosc += zasiej_tozsamosc_agentow(&sk, tozsamosc_katalog.as_deref(), Some(profile.as_path()), &agenci_meta)?;
    let mut pamiec_wpisow = 0usize;
    if profile.is_dir() {
        let lista: Vec<String> = if fleet_agenci.is_empty() {
            vec![PROFIL_TOZSAMOSCI.to_owned()]
        } else {
            fleet_agenci
                .iter()
                .filter_map(|a| a.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        };
        for agent in lista {
            let marka = agenci_meta
                .get(&agent)
                .and_then(Value::as_object)
                .and_then(|m| m.get("marka"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let wynik = wiedza_pamiec::synchronizuj_pamiec(&sk, &profile.join(&agent), &agent, marka)?;
            pamiec_wpisow += wynik.get("wpisow").and_then(Value::as_i64).unwrap_or(0) as usize;
            tozsamosc += wynik.get("notatki").and_then(Value::as_array).map_or(0, |a| a.len());
        }
    }
    let orzeczenia_jarva = agenci_meta
        .get("jarvo")
        .and_then(Value::as_object)
        .and_then(|m| m.get("orzeczenia"))
        .and_then(Value::as_str)
        .unwrap_or("");
    odswiez_hub_jarva(&sk, orzeczenia_jarva)?;
    for (nazwa, tresc) in [
        (
            "INDEX",
            "# Indeks skarbca\n\n_Pusty do pierwszego `wiedza.py indeksuj`._\n",
        ),
        (
            "LINT",
            "# Lint skarbca\n\n_Jeszcze nie uruchomiono `wiedza.py lint`._\n",
        ),
    ] {
        if !root.join(format!("{nazwa}.md")).exists() {
            sk.zapisz_plik(nazwa, tresc)?;
        }
    }
    let archiwum_txt = if archiwum.is_empty() {
        "nic".to_owned()
    } else {
        archiwum.join(", ")
    };
    sk.dopisz_log(
        "zasiew",
        &format!(
            "huby: {huby} folderów, {agenci_utworzeni} agentów; skille: {skille_zmienione} zmienionych; docs repo: {docs_skopiowane} plików; pliki profili: {repo_zmienione} zmienionych; księga błędów: {bledy_zmienione} nowych albo wymienionych; tożsamość: {tozsamosc} notatek zmienionych; pamięć: {pamiec_wpisow} nowych wpisów do kompilacji{}",
            if archiwum.is_empty() {
                String::new()
            } else {
                format!("; do archiwum (agent wycofany z floty): {archiwum_txt}")
            }
        ),
    )?;
    let git = sk.git_init()? && sk.punkt_zapisu("zasiew skarbca");
    let mut ix = Indeks::nowy(sk.clone())?;
    let mut ostrzezenia: Vec<String> = Vec::new();
    ix.odswiez(true, &mut |t| ostrzezenia.push(t.to_owned()))?;
    let n = indeks::zbuduj_index(&sk, &mut ix)?;
    let _ = indeks::odswiez_listy_hubow(&sk, &mut ix)?;
    ix.odswiez(false, &mut |_| {})?;
    let _ = sk.punkt_zapisu("zasiew skarbca: indeks");
    let mut wyjscie = ostrzezenia;
    wyjscie.push(format!(
        "✓ zasiew: {huby} hubów folderów, {agenci_utworzeni} hubów agentów, {skille_zmienione} skilli zmienionych, {docs_skopiowane} docs, księga błędów {bledy_zmienione} nowych albo wymienionych, tożsamość {tozsamosc} notatek, pamięć {pamiec_wpisow} nowych wpisów, do archiwum: {archiwum_txt}, indeks {n} notatek, git: {}",
        if git { "tak" } else { "nie" }
    ));
    let klient = KlientWektorow::nowy(&sk.stan, Some(120.0));
    let w = ix.odswiez_wektory(&klient, Some(120.0), 0.0)?;
    wyjscie.push(indeks::opis_wektorow(&w));
    ix.zamknij();
    Ok(wyjscie)
}

fn serwer_mcp(m: &Map<String, Value>) -> String {
    let nazwa = m.get("name").map(tekst_pythona).unwrap_or_default();
    let mut czesci: Vec<String> = Vec::new();
    if let Some(trust) = m.get("trust").filter(|v| prawdziwa(*v)) {
        czesci.push(format!("trust: {}", tekst_pythona(trust)));
    }
    if let Some(tools) = m.get("tools").filter(|v| prawdziwa(*v)) {
        let lista: Vec<String> = match tools {
            Value::Array(a) => a.iter().map(tekst_pythona).collect(),
            inne => vec![tekst_pythona(inne)],
        };
        czesci.push(lista.join(", "));
    }
    let podstawa = format!("`{nazwa}`");
    if czesci.is_empty() {
        podstawa
    } else {
        format!("{podstawa} ({})", czesci.join(" · "))
    }
}

/// Lint skarbca (`wiedza.py lint --json`): raport z pól `lint`, albo `None`, gdy skarbca nie ma.
pub fn lint_json(jd: &Path, _dane: &Path) -> Result<Option<Map<String, Value>>, Blad> {
    let root = jd.join("knowledge");
    let stan = jd.join("state");
    if !root.is_dir() {
        return Ok(None);
    }
    let sk = Skarbiec::nowy(&root, &stan)?;
    let mut ix = Indeks::nowy(sk.clone())?;
    let wynik = wiedza_lint::lint(&sk, &mut ix)?;
    ix.zamknij();
    match wynik {
        Value::Object(m) => Ok(Some(m)),
        _ => Ok(Some(Map::new())),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering as AtOrdering};

    static LICZNIK: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn nowy(nazwa: &str) -> Self {
            let n = LICZNIK.fetch_add(1, AtOrdering::SeqCst);
            let p = std::env::temp_dir().join(format!(
                "jarvo-wiedza-{}-{}-{}-{}",
                nazwa,
                std::process::id(),
                n,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            fs::create_dir_all(&p).expect("katalog testowy");
            // jak pytest `tmp_path` i `Skarbiec::nowy`: realpath, żeby na macOS (`/var`) i Windows (8.3)
            // ścieżki testowe zgadzały się z rozwiązaniem skarbca.
            let p = system::realpath(p.as_os_str()).unwrap_or(p);
            Self(p)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn skarbiec_testowy(jd: &Path) -> Skarbiec {
        let root = jd.join("knowledge");
        let stan = jd.join("state");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&stan).unwrap();
        Skarbiec::nowy(&root, &stan).unwrap()
    }

    fn zapisz_plik(root: &Path, rel: &str, tekst: &str) {
        let p = root.join(rel);
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(&p, tekst).unwrap();
    }

    fn objekt(pary: &[(&str, Value)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        m
    }

    #[test]
    fn sciezki_jarva_istniejace_katalogi() {
        let temp = Temp::nowy("sciezki");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        for rel in ["missions", "workspaces", "inbox"] {
            fs::create_dir_all(jd.join(rel)).unwrap();
        }
        let profil = jd.join("profiles").join("jarvo");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil.join(rel)).unwrap();
        }
        let sciezki = sciezki_jarva(&sk, Some(profil.as_path()));
        let etykiety: Vec<&str> = sciezki.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(
            etykiety,
            vec![
                "dane Jarva",
                "skarbiec",
                "misje",
                "robocze",
                "od właściciela",
                "stan (indeks, rozmowy panelu, raporty)",
                "mój profil",
                "pamięć (MEMORY.md, USER.md)",
                "skrypty",
                "rutyny (jobs.json, raporty)",
            ]
        );
        assert!(
            sciezki
                .iter()
                .any(|(e, p)| e.as_str() == "skarbiec" && p == &skarbiec::as_posix(&sk.root))
        );
        let bez_profilu = sciezki_jarva(&sk, None);
        assert_eq!(bez_profilu.len(), 6);
    }

    #[test]
    fn zasiej_mape_jarva_i_idempotencja() {
        let temp = Temp::nowy("mapa-jarvo");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        for rel in ["missions", "workspaces", "inbox"] {
            fs::create_dir_all(jd.join(rel)).unwrap();
        }
        fs::create_dir_all(jd.join("inbox")).unwrap();
        let profil = jd.join("profiles").join("jarvo");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil.join(rel)).unwrap();
        }
        zapisz_plik(
            jd,
            "profiles/jarvo/cron/jobs.json",
            r#"{"jobs":[{"name":"Jarvo job","schedule":{"kind":"cron","expr":"50 7 * * *"},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            jd,
            "profiles/web/cron/jobs.json",
            r#"{"jobs":[{"name":"Web job","schedule":{"kind":"interval","minutes":10},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            &sk.root,
            "fleet/arsenal.md",
            "## Zasoby\n- GPU\n- Konto\n\n## Inne\n- Nie\n",
        );
        let katalog = jd.join("build/wiedza/tozsamosc");
        zapisz_plik(
            &katalog,
            "MAPA.md",
            "# Mapa\n## Kim jestem\n<!-- Jarvo:RDZEN -->\n- rdzeń Jarva\n<!-- /Jarvo:RDZEN -->\ntekst repo\n\
## Zespół\nopis zespołu\n## Co mogę\nopis\n## Gdzie co jest\nopis\n## Kiedy\nopis\n",
        );
        zapisz_plik(&katalog, "MAPA-nakladka.md", "## Kim jestem\nnakładka Jarva\n");
        zapisz_plik(
            &katalog,
            "zrodla.json",
            r#"{"MAPA.md":{"zmieniono":"2026-01-02"},"MAPA-nakladka.md":{"zmieniono":"2026-01-03"}}"#,
        );
        let fleet = objekt(&[(
            "agents",
            json!([{
                "name": "jarvo-web",
                "short": "Web",
                "handle": "web",
                "description": "  Agent   web ",
                "emoji": "🌐",
                "skills": [{"name": "intake"}],
                "shared_skills": [{"name": "graf"}],
                "external_skills": ["ext"]
            }]),
        )]);
        let agenci_meta = objekt(&[("jarvo-web", json!({"hub": "agenci/jarvo-web/_hub-web", "short": "Web"}))]);
        let profile = jd.join("profiles");
        assert!(
            zasiej_mape(
                &sk,
                Some(katalog.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
        let n = sk.wczytaj("jarvo/jak działa jarvo").unwrap();
        assert_eq!(n.fm.get("typ"), Some(&Value::String("tozsamosc".to_owned())));
        assert_eq!(n.fm.get("sekcje"), Some(&Value::Bool(true)));
        assert_eq!(
            n.fm.get("plik"),
            Some(&Value::String("profiles/jarvo/MAPA.md".to_owned()))
        );
        assert_eq!(n.fm.get("zmieniono"), Some(&Value::String("2026-01-03".to_owned())));
        let d = dzis();
        let tresc = &n.tresc;
        assert!(tresc.starts_with("# Jarvo od A do Z\n"));
        assert!(tresc.contains("- rdzeń Jarva"));
        assert!(!tresc.contains("Jarvo:RDZEN"));
        assert!(tresc.contains("tekst repo\n\nnakładka Jarva"));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN agenci -->\n_Stan z fleet.yaml, {d}._\n- 🌐 [[agenci/jarvo-web/_hub-web|Web]] (`jarvo-web`, `@web`): Agent web\n<!-- /Jarvo:GEN agenci -->"
        )));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN skille -->\n_Stan z fleet.yaml i skille profili, {d}._\n- Web (3): własne: `intake`; wspólne: `graf`; zewnętrzne: `ext`\n<!-- /Jarvo:GEN skille -->"
        )));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN arsenal -->\n_Stan z `fleet/arsenal`, {d}._\n- GPU\n- Konto\n<!-- /Jarvo:GEN arsenal -->"
        )));
        assert!(tresc.contains(&format!("_Stan z tej instalacji, {d}._")));
        assert!(tresc.contains(&format!("- skarbiec: `{}`", skarbiec::as_posix(&sk.root))));
        let profil_rzecz = sk.root.parent().unwrap().join("profiles").join("jarvo");
        assert!(tresc.contains(&format!("- mój profil: `{}`", skarbiec::as_posix(&profil_rzecz))));
        assert!(tresc.contains(&format!(
            "<!-- Jarvo:GEN harmonogram -->\n_Stan z rutyn Hermesa (cron/jobs.json) i timerów systemd, {d}._\n- co 10 min: Web job (`web`, panel)\n- codziennie 07:50: Jarvo job (`jarvo`, panel)\n"
        )));
        assert!(tresc.ends_with("\n## Powiązane\n- hub: [[jarvo/_hub-jarvo|Jarvo]]\n"));
        assert!(
            !zasiej_mape(
                &sk,
                Some(katalog.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
        let brak = jd.join("brak");
        assert!(
            !zasiej_mape(
                &sk,
                Some(brak.as_path()),
                Some(&fleet),
                Some(profile.as_path()),
                Some(&agenci_meta)
            )
            .unwrap()
        );
    }

    #[test]
    fn zasiej_mape_agentow_i_pomijanie_spoza_floty() {
        let temp = Temp::nowy("mapa-agent");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        let katalog = jd.join("build/wiedza/tozsamosc");
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/MAPA.md",
            "## Kim jestem\n<!-- Jarvo:RDZEN -->\n- rdzeń web\n<!-- /Jarvo:RDZEN -->\n## Gdzie co jest\nopis\n## Kiedy\nopis\n",
        );
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/MAPA-nakladka.md",
            "## Kim jestem\nnakładka web\n",
        );
        zapisz_plik(
            &katalog,
            "agenci/jarvo-web/zrodla.json",
            r#"{"MAPA.md":{"zmieniono":"2026-02-03","plik":"profiles/jarvo-web/MAPA.md"}}"#,
        );
        zapisz_plik(&katalog, "agenci/jarvo-inny/MAPA.md", "## Kim jestem\nobcy\n");
        let profil_web = jd.join("profiles/jarvo-web");
        for rel in ["memories", "scripts", "cron"] {
            fs::create_dir_all(profil_web.join(rel)).unwrap();
        }
        zapisz_plik(
            jd,
            "profiles/jarvo-web/cron/jobs.json",
            r#"{"jobs":[{"name":"Web job","schedule":{"kind":"interval","minutes":5},"enabled":true,"deliver":"local"}]}"#,
        );
        zapisz_plik(
            jd,
            "profiles/jarvo-inny/cron/jobs.json",
            r#"{"jobs":[{"name":"Inny job","schedule":{"kind":"interval","minutes":1},"enabled":true,"deliver":"local"}]}"#,
        );
        let agenci_meta = objekt(&[("jarvo-web", json!({"hub": "agenci/jarvo-web/_hub-web", "short": "Web"}))]);
        let profile = jd.join("profiles");
        assert_eq!(
            zasiej_tozsamosc_agentow(&sk, Some(katalog.as_path()), Some(profile.as_path()), &agenci_meta).unwrap(),
            1
        );
        let n = sk.wczytaj("agenci/jarvo-web/jak działa web").unwrap();
        assert_eq!(n.fm.get("sekcje"), Some(&Value::Bool(true)));
        assert_eq!(
            n.fm.get("plik"),
            Some(&Value::String("profiles/jarvo-web/MAPA.md".to_owned()))
        );
        assert_eq!(n.fm.get("zmieniono"), Some(&Value::String("2026-02-03".to_owned())));
        let d = dzis();
        assert!(n.tresc.starts_with("# Web od A do Z\n"));
        assert!(n.tresc.contains("- rdzeń web\n\nnakładka web"));
        assert!(n.tresc.contains(&format!("_Stan z tej instalacji, {d}._")));
        let profil_web_rzecz = sk.root.parent().unwrap().join("profiles").join("jarvo-web");
        assert!(
            n.tresc
                .contains(&format!("- mój profil: `{}`", skarbiec::as_posix(&profil_web_rzecz)))
        );
        assert!(n.tresc.contains(&format!(
            "<!-- Jarvo:GEN harmonogram -->\n_Stan z rutyn Hermesa (cron/jobs.json), {d}._\n- co 5 min: Web job (`jarvo-web`, panel)\n<!-- /Jarvo:GEN harmonogram -->"
        )));
        assert!(!n.tresc.contains("Inny job"));
        assert!(n.tresc.ends_with("- hub: [[agenci/jarvo-web/_hub-web|Web]]\n"));
        assert!(!sk.istnieje("agenci/jarvo-inny/jak działa inny").unwrap());
        assert_eq!(
            zasiej_tozsamosc_agentow(&sk, Some(katalog.as_path()), Some(profile.as_path()), &agenci_meta).unwrap(),
            0
        );
    }

    #[test]
    fn przepisz_linki_przypadki_brzegowe() {
        let mut cele = HashMap::new();
        cele.insert("stara/notatka".to_owned(), "archiwum/stara/notatka".to_owned());
        cele.insert("stara/zastepca".to_owned(), "nowa/zastepca".to_owned());
        let rozwiaz = |c: &str| -> Option<String> {
            match c {
                "stara/notatka" | "stara/zastepca" => Some(c.to_owned()),
                "plik" => Some("stara/notatka".to_owned()),
                "inny" => Some("gdzie/indziej".to_owned()),
                _ => None,
            }
        };
        let mut znane_po = HashMap::new();
        znane_po.insert("plik".to_owned(), "archiwum/stara/notatka".to_owned());
        let tekst = "A [[stara/notatka]] B [[stara/notatka#Sekcja|Etykieta]] C [[stara/notatka.md|Z .md]] D [[ stara/notatka ]] E [[stara/notatka|]] F [[plik]] G [[inny]] H [[stara/notatka#]] I [[zgoda-platnosc: 5 zł | a.pl]] J [[#kotwica]] K [[|etykieta]] L [[stara/zastepca|Następca]]";
        let (nowy, ile) = przepisz_linki(tekst, &cele, &rozwiaz, &znane_po);
        assert_eq!(
            nowy,
            "A [[archiwum/stara/notatka]] B [[archiwum/stara/notatka#Sekcja|Etykieta]] C [[archiwum/stara/notatka|Z .md]] D [[archiwum/stara/notatka]] E [[archiwum/stara/notatka|]] F [[plik]] G [[inny]] H [[archiwum/stara/notatka#]] I [[zgoda-platnosc: 5 zł | a.pl]] J [[#kotwica]] K [[|etykieta]] L [[nowa/zastepca|Następca]]"
        );
        assert_eq!(ile, 7);
    }

    #[test]
    fn archiwizuj_przepisuje_linki_i_zalaczniki() {
        let temp = Temp::nowy("archiwum-linki");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "archiwum/_hub-archiwum.md", "# Archiwum\n");
        zapisz_plik(&sk.root, "agenci/_hub-agenci.md", "# Agenci\n");
        zapisz_plik(&sk.root, "orzeczenia/_hub-orzeczenia.md", "# Orzeczenia\n");
        zapisz_plik(
            &sk.root,
            "agenci/stary/_hub-stary.md",
            "# Stary (jarvo-stary)\n\n**Był agent.** Ręczny opis zostaje.\n\n## Powiązane\n\
- hub: [[agenci/_hub-agenci|Agenci]]\n\
- [[orzeczenia/stary|Orzeczenia: Stary]]\n\n\
- pełny: [[agenci/stary/stary na serwerze]]\n\
- nazwa: [[stary na serwerze]]\n\
- zrodlo: [[zrodla/jarvo-repo/profiles/jarvo-stary/SOUL|zasady (SOUL)]]\n\
- md: [[agenci/stary/stary na serwerze.md|z .md]]\n\
- kotwica: [[agenci/stary/stary na serwerze#Sekcja|Etykieta]]\n\
- spacje: [[ agenci/stary/stary na serwerze ]]\n\
- panel: [[zgoda-platnosc: 5 zł | a.pl]]\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/stary/stary na serwerze.md",
            "# Stary na serwerze\n\nPracował: [[agenci/stary/_hub-stary|Stary]] i [[agenci/stary/drugi#H|Drugi]].\n",
        );
        zapisz_plik(&sk.root, "agenci/stary/drugi.md", "# Drugi\n\nTreść.\n");
        let zalacznik = sk.root.join("agenci/stary/obraz.png");
        fs::create_dir_all(zalacznik.parent().unwrap()).unwrap();
        fs::write(&zalacznik, b"\x89PNG\r\n").unwrap();
        zapisz_plik(
            &sk.root,
            "orzeczenia/stary.md",
            "# Orzeczenia: stary\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n- [[agenci/stary/_hub-stary|Stary]]\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/jarvo/notatka.md",
            "# Notatka\n\n- pełny: [[agenci/stary/stary na serwerze]]\n\
- nazwa: [[stary na serwerze]]\n\
- md: [[agenci/stary/stary na serwerze.md]]\n\
- kotwica: [[agenci/stary/stary na serwerze#S|E]]\n\
- spacje: [[ agenci/stary/stary na serwerze ]]\n\
- orz: [[orzeczenia/stary|Orzeczenia: Stary]]\n\
- panel: [[zgoda-platnosc: 5 zł | a.pl]]\n\
- zal: [[agenci/stary/obraz.png]]\n",
        );
        zapisz_plik(
            &sk.root,
            "zrodla/jarvo-repo/profiles/jarvo-stary/SOUL.md",
            "# SOUL\n\n[[agenci/stary/stary na serwerze]]\n",
        );
        archiwizuj(
            &sk,
            &["agenci/stary".to_owned(), "orzeczenia/stary".to_owned()],
            "agent wycofany z floty",
            "",
        )
        .unwrap();
        assert!(!sk.root.join("agenci/stary").exists());
        assert!(!sk.root.join("orzeczenia/stary.md").exists());
        assert!(sk.istnieje("archiwum/agenci/stary/_hub-stary").unwrap());
        assert!(sk.istnieje("archiwum/orzeczenia/stary").unwrap());
        assert!(sk.istnieje("archiwum/agenci/stary/stary na serwerze").unwrap());
        assert!(sk.istnieje("archiwum/agenci/stary/drugi").unwrap());
        let tekst = czytaj_tekst_zastepczo(&sk.plik("archiwum/agenci/stary/_hub-stary").unwrap()).unwrap();
        let (fm, body) = podziel(&tekst);
        assert_eq!(fm.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert_eq!(
            fm.get("powod"),
            Some(&Value::String("agent wycofany z floty".to_owned()))
        );
        assert_eq!(fm.get("wycofano"), Some(&Value::String(dzis())));
        for oczekiwane in [
            "- hub: [[agenci/_hub-agenci|Agenci]]",
            "- [[archiwum/orzeczenia/stary|Orzeczenia: Stary]]",
            "- pełny: [[archiwum/agenci/stary/stary na serwerze]]",
            "- nazwa: [[stary na serwerze]]",
            "- zrodlo: [[zrodla/jarvo-repo/profiles/jarvo-stary/SOUL|zasady (SOUL)]]",
            "- md: [[archiwum/agenci/stary/stary na serwerze|z .md]]",
            "- kotwica: [[archiwum/agenci/stary/stary na serwerze#Sekcja|Etykieta]]",
            "- spacje: [[archiwum/agenci/stary/stary na serwerze]]",
            "- panel: [[zgoda-platnosc: 5 zł | a.pl]]",
        ] {
            assert!(body.contains(oczekiwane), "brak: {oczekiwane}\n{body}");
        }
        let tekst2 = czytaj_tekst_zastepczo(&sk.plik("archiwum/agenci/stary/stary na serwerze").unwrap()).unwrap();
        let (fm2, body2) = podziel(&tekst2);
        assert_eq!(fm2.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert!(body2.contains("[[archiwum/agenci/stary/_hub-stary|Stary]]"));
        assert!(body2.contains("[[archiwum/agenci/stary/drugi#H|Drugi]]"));
        let tekst3 = czytaj_tekst_zastepczo(&sk.plik("archiwum/orzeczenia/stary").unwrap()).unwrap();
        let (fm3, body3) = podziel(&tekst3);
        assert_eq!(fm3.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert!(body3.contains("[[archiwum/agenci/stary/_hub-stary|Stary]]"));
        assert!(body3.contains("[[orzeczenia/_hub-orzeczenia|Orzeczenia]]"));
        let tekst4 = czytaj_tekst_zastepczo(&sk.plik("agenci/jarvo/notatka").unwrap()).unwrap();
        for oczekiwane in [
            "- pełny: [[archiwum/agenci/stary/stary na serwerze]]",
            "- nazwa: [[stary na serwerze]]",
            "- md: [[archiwum/agenci/stary/stary na serwerze]]",
            "- kotwica: [[archiwum/agenci/stary/stary na serwerze#S|E]]",
            "- spacje: [[archiwum/agenci/stary/stary na serwerze]]",
            "- orz: [[archiwum/orzeczenia/stary|Orzeczenia: Stary]]",
            "- panel: [[zgoda-platnosc: 5 zł | a.pl]]",
            "- zal: [[agenci/stary/obraz.png]]",
        ] {
            assert!(tekst4.contains(oczekiwane), "brak: {oczekiwane}\n{tekst4}");
        }
        let zrodlo = czytaj_tekst_zastepczo(&sk.plik("zrodla/jarvo-repo/profiles/jarvo-stary/SOUL").unwrap()).unwrap();
        assert!(zrodlo.contains("[[agenci/stary/stary na serwerze]]"));
        assert!(!zrodlo.contains("archiwum/"));
        assert_eq!(
            fs::read(sk.root.join("archiwum/agenci/stary/obraz.png")).unwrap(),
            b"\x89PNG\r\n".to_vec()
        );
        assert!(!sk.root.join("agenci/stary/obraz.png").exists());
        assert!(archiwizuj(&sk, &["jarvo/notatka".to_owned()], "x", "").is_err());
        assert!(archiwizuj(&sk, &["nie/ma".to_owned()], "x", "").is_err());
        assert!(archiwizuj(&sk, &[], "x", "").is_err());
        assert!(archiwizuj(&sk, &["agenci/jarvo/notatka".to_owned()], "   ", "").is_err());
    }

    #[test]
    fn archiwizuj_nazwa_pliku_niejednoznaczna_po_przeniesieniu() {
        let temp = Temp::nowy("linki-nazwa");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "0/dup.md", "# Dup\n");
        zapisz_plik(&sk.root, "A/dup.md", "# Dup A\n");
        zapisz_plik(&sk.root, "agenci/notatka.md", "# Notatka\n\n[[dup]]\n");
        archiwizuj(&sk, &["0/dup".to_owned()], "test", "").unwrap();
        let tekst = czytaj_tekst_zastepczo(&sk.plik("agenci/notatka").unwrap()).unwrap();
        assert!(tekst.contains("[[archiwum/0/dup]]"), "{tekst}");
        assert!(sk.istnieje("A/dup").unwrap());
        assert!(sk.istnieje("archiwum/0/dup").unwrap());
    }

    #[test]
    fn archiwizuj_ze_stepcem_przepisuje_linki_i_pole() {
        let temp = Temp::nowy("linki-stepca");
        let jd = temp.sciezka();
        let sk = skarbiec_testowy(jd);
        zapisz_plik(&sk.root, "a/nowa.md", "# Nowa\n");
        zapisz_plik(
            &sk.root,
            "a/stara.md",
            "# Stara\n\nWraca do [[a/stara]] i [[a/nowa]].\n",
        );
        zapisz_plik(
            &sk.root,
            "agenci/notatka.md",
            "---\ntyp: fakt\nzastapiona_przez: a/stara\n---\n# Notatka\n\nLink: [[a/stara#S|E]].\n",
        );
        archiwizuj(&sk, &["a/stara".to_owned()], "zastąpiona", "a/nowa").unwrap();
        let (fm_starej, body_starej) = podziel(&czytaj_tekst_zastepczo(&sk.plik("archiwum/a/stara").unwrap()).unwrap());
        assert_eq!(fm_starej.get("status"), Some(&Value::String("wycofana".to_owned())));
        assert_eq!(
            fm_starej.get("zastapiona_przez"),
            Some(&Value::String("a/nowa".to_owned()))
        );
        assert!(body_starej.contains("[[a/nowa]]"));
        let (fm_notatki, body_notatki) = podziel(&czytaj_tekst_zastepczo(&sk.plik("agenci/notatka").unwrap()).unwrap());
        assert_eq!(
            fm_notatki.get("zastapiona_przez"),
            Some(&Value::String("a/nowa".to_owned()))
        );
        assert!(body_notatki.contains("[[a/nowa#S|E]]"));
    }
}
