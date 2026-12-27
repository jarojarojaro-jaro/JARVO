//! Parzystość tłumaczeń oraz zgodność gotowego promptu z wydaniem 321.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::testowe::Katalog;
use regex::Regex;

use crate::build::{Protokoly, angielski, prompt};
use crate::fleet::{self, Fleet, UkladBudowy};
use crate::util::{Env, czytaj_tekst};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn flota() -> Fleet {
    fleet::load_fleet(&repo(), &Env::default(), Some(None), Some(None), &mut |_| Ok(())).unwrap()
}

fn zloz(f: &Fleet, nazwa: &str, en: bool) -> (String, String) {
    let agent = f.agent(nazwa).unwrap();
    let uklad = UkladBudowy {
        en,
        dane: "/dane".into(),
        repo: "/repo".into(),
        build: "/build".into(),
        ..Default::default()
    };
    let tokens = fleet::base_tokens(f, agent, &uklad.build, &Env::default(), Some(&uklad)).unwrap();
    let protokoly = Protokoly::wczytaj(f, en).unwrap();
    prompt(f, agent, &agent.dir(), &protokoly, &tokens).unwrap()
}

#[test]
fn polskie_soul_i_krytyczne_bajt_w_bajt_jak_w321() {
    // Pomiar na 1229b0cd3: SHA256(SOUL.md + NUL + końcowy blok + LF).
    // Gdy bloku nie było, w pomiarze został sam separator LF, a plik nie powstawał.
    let f = flota();
    let t = Katalog::nowy();
    crate::build::build_host(&f.app, &f, t.sciezka(), &UkladBudowy::default()).unwrap();
    assert_eq!(
        sha256_hex(&fs::read(t.sciezka().join("SOUL.md")).unwrap()),
        "28df4dd95b378ec5b20d0bf5b15dcc8677495bfc374a945bedb0c99c038b5753"
    );
    for (nazwa, odcisk) in [
        (
            "jarvo",
            "689d6dd0522f38456a6c69efd8a0d5d460da96c312cd486a3c14a21c972dba60",
        ),
        (
            "jarvo-sherlock",
            "0960cce0ac969d8beed8d5c0dd927cee095261b2f343eb7a90d1d3161918a1c4",
        ),
        (
            "jarvo-web",
            "9d9da677b36daa24e85ef85d8423a9fc349b42cce58a6afe0495256370f03f0d",
        ),
        (
            "jarvo-studio",
            "e1585ba41dfd92f36e4e410ff445370e395e4e9752cee2c4207587d8f738f04a",
        ),
        (
            "jarvo-wideo",
            "fa7cab720817a311f60d9526f3cb6fb55a42a448d7bb9016643566e5749fd5a8",
        ),
        (
            "jarvo-ads",
            "78f41e24179a07395f954142e3de4d1270703a5dfb51e9f9fd7becc358ea9047",
        ),
        (
            "jarvo-lowca",
            "4153cc91cdcff2e9cf2e77f8ab44346bff6d7a8601ed442976eee74a149b6237",
        ),
        (
            "jarvo-mobile",
            "a8d8c3ac72af925eeaf9c8aff6202a7e58fc731fa8d00dddfc89405f9f7563e3",
        ),
    ] {
        let (soul, koniec) = zloz(&f, nazwa, false);
        assert_eq!(koniec.is_empty(), nazwa != "jarvo", "{nazwa}/KRYTYCZNE.md");
        let blok = if koniec.is_empty() { "\n" } else { &koniec };
        assert_eq!(sha256_hex(format!("{soul}\0{blok}").as_bytes()), odcisk, "{nazwa}");
    }
}

#[test]
fn jezyk_agenta_z_nakladki_jest_spojny_takze_w_skarbcu() {
    let mut f = flota();
    let t = Katalog::nowy();
    let mut a = f.agent("jarvo-web").unwrap().clone();
    a.name = "jarvo-prywatny".into();
    a.root = Some(t.sciezka().to_owned());
    let katalog = a.dir();
    fs::create_dir_all(&katalog).unwrap();
    fs::write(
        katalog.join("SOUL.md"),
        "Szefem jest @@WLASCICIEL@@.\n<!-- Jarvo:MAPA -->\n<!-- Jarvo:PROTOCOL -->\n",
    )
    .unwrap();
    fs::write(katalog.join("ZASADY.md"), "Cel: @@WLASCICIEL_CEL@@.").unwrap();
    f.agents.push(a);
    let (pl, _) = zloz(&f, "jarvo-prywatny", false);
    let (en, _) = zloz(&f, "jarvo-prywatny", true);
    assert!(en.contains("## Kontrakt zlecenia floty Jarvo"));
    assert!(en.contains("## Jak pracuję na tym modelu"));
    assert_eq!(pl, en);

    let wynik = t.sciezka().join("repo");
    crate::wiedza::repo_do_skarbca(&f.app, &Env::default(), &f, &wynik, &serde_json::Value::Null, true).unwrap();
    let prywatny = wynik.join("profiles/jarvo-prywatny");
    assert!(
        czytaj_tekst(&prywatny.join("SOUL.md"))
            .unwrap()
            .contains("Szefem jest właściciel.")
    );
    assert!(
        czytaj_tekst(&prywatny.join("ZASADY.md"))
            .unwrap()
            .contains("Cel: jego firma ma rosnąć.")
    );
    assert!(
        czytaj_tekst(&wynik.join("profiles/jarvo/SOUL.md"))
            .unwrap()
            .contains("right hand to the owner")
    );
}

#[test]
fn jezyk_instalatora_tylko_przed_zapisaniem_profilu() {
    let t = Katalog::nowy();
    let profil = t.sciezka().join(jarvo_skarbiec::jezyk::PROFIL);
    fs::create_dir_all(profil.parent().unwrap()).unwrap();
    let env = Env::default();
    let mut nowa = env.clone();
    nowa.ustaw("JARVO_PIERWSZY_JEZYK", "en");
    assert!(!angielski(t.sciezka(), &env).unwrap());
    assert!(angielski(t.sciezka(), &nowa).unwrap());
    fs::write(&profil, "- Język: polski\n").unwrap();
    assert!(!angielski(t.sciezka(), &nowa).unwrap());
    fs::write(&profil, format!("- Język: {}\n", jarvo_skarbiec::jezyk::ANGIELSKI)).unwrap();
    let f = flota();
    let en = angielski(t.sciezka(), &env).unwrap();
    let (soul, koniec) = zloz(&f, "jarvo", en);
    for fragment in [
        "I'm Jarvo",
        "## How I work\n",
        "### Where things are",
        "`/dane/jarvo`",
        "every 30m",
        "I delegate when:",
        "## Jarvo fleet assignment contract",
        "## How I work with this model",
    ] {
        assert!(soul.contains(fragment), "brak {fragment}");
    }
    assert!(koniec.contains("Evidence or"));
    assert!(!soul.contains("@@") && !koniec.contains("@@"));
    for a in f.aktywni().iter().filter(|a| a.kind == "specialist") {
        let (soul, _) = zloz(&f, &a.name, en);
        for fragment in [
            "## Voice",
            "## Working rules",
            "### Who I am",
            "## Jarvo fleet assignment contract",
            "## How I work with this model",
            "## Output formats",
        ] {
            assert!(soul.contains(fragment), "{}: brak {fragment}", a.name);
        }
        assert!(!soul.contains("@@") && !soul.contains(fleet::MAPA_MARKER), "{}", a.name);
    }
    let uklad = UkladBudowy {
        en,
        ..Default::default()
    };
    crate::build::build_host(&f.app, &f, t.sciezka(), &uklad).unwrap();
    assert!(
        czytaj_tekst(&t.sciezka().join("SOUL.md"))
            .unwrap()
            .contains("Jarvo fleet host")
    );
}

static NAGLOWEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,6} .+$").unwrap());
static ELEMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^ *(?:#{1,6}|[-*+]|\d+[.)]|\|) |^\|---|</?critical>|<!-- /?(?:Jarvo:[^>]+|jarvo |wykonawca )-->")
        .unwrap()
});
static LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`[^`]+`|@@[A-Z_]+@@|\b[\w.-]+\.(?:md|yaml|json|db|py|svg|css)\b").unwrap());

fn sekcje(tekst: &str) -> Vec<&str> {
    let mut granice = vec![0];
    granice.extend(NAGLOWEK.find_iter(tekst).map(|m| m.start()));
    granice.push(tekst.len());
    granice.windows(2).map(|w| &tekst[w[0]..w[1]]).collect()
}

fn elementy(tekst: &str) -> Vec<&str> {
    ELEMENT.find_iter(tekst).map(|m| m.as_str()).collect()
}

fn literaly(tekst: &str) -> Vec<String> {
    let mut wynik: Vec<_> = LITERAL
        .find_iter(tekst)
        .map(|m| m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    wynik.sort_unstable();
    wynik
}

#[test]
fn zgodnosc_tlumaczen() {
    let mut pliki = vec!["shared/protocol/kontrakt-zlecenia.md".to_owned()];
    for rodzina in ["claude", "deepseek", "generic", "gpt", "kimi"] {
        pliki.push(format!("shared/calibration/{rodzina}.md"));
    }
    pliki.push("profiles/_host/SOUL.md".to_owned());
    for agent in flota().agents {
        for nazwa in ["SOUL", "ZASADY", "MAPA"] {
            pliki.push(format!("profiles/{}/{nazwa}.md", agent.name));
        }
    }
    let wpisy = fs::read_to_string(repo().join("rust/jarvo-build/src/prompty.sha256")).unwrap();
    let rejestr: BTreeMap<_, _> = wpisy.lines().map(|w| w.split_once(' ').unwrap()).collect();
    let mut bledy = Vec::new();
    for plik in rejestr.keys() {
        if !pliki.iter().any(|p| p == plik) {
            bledy.push(format!("{plik}: plik z rejestru nie ma już odpowiednika"));
        }
    }
    for plik in pliki {
        let p = repo().join(&plik);
        let polski = czytaj_tekst(&p).unwrap_or_else(|e| panic!("{plik}, początek: {e}"));
        let angielski = czytaj_tekst(&fleet::wersja(p, true)).unwrap_or_else(|e| panic!("{plik}, początek EN: {e}"));
        let pl = sekcje(&polski);
        let en = sekcje(&angielski);
        let stare: Vec<_> = rejestr
            .get(plik.as_str())
            .copied()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        let mut nowe = Vec::new();
        for (i, &a) in pl.iter().enumerate() {
            let b = en.get(i).copied().unwrap_or_default();
            let nazwa = a.lines().next().unwrap_or("początek");
            let gdzie = format!("{plik}, sekcja {i}: {nazwa}");
            if elementy(a) != elementy(b) {
                bledy.push(format!("{gdzie}: nagłówki, punkty lub znaczniki"));
            }
            for (nr, (pl, en)) in ELEMENT.split(a).zip(ELEMENT.split(b)).enumerate() {
                let (x, y) = (literaly(pl), literaly(en));
                if x != y {
                    bledy.push(format!(
                        "{gdzie}, punkt {nr}: polecenia, pliki lub tokeny PL {x:?}, EN {y:?}"
                    ));
                }
            }
            let odcisk = sha256_hex(format!("{a}\0{b}").as_bytes());
            if !stare.is_empty() && stare.get(i).copied() != Some(&odcisk) {
                bledy.push(format!(
                    "{gdzie}: zmieniono treść, sprawdź tłumaczenie i odcisk {odcisk}"
                ));
            }
            nowe.push(odcisk);
        }
        if en.len() != pl.len() || stare.len() != pl.len() {
            bledy.push(format!(
                "{plik}, sekcja {}: różna liczba sekcji",
                en.len().min(pl.len())
            ));
        }
        if stare.len() != nowe.len() || stare != nowe {
            println!("ODCISK {plik} {}", nowe.join(" "));
        }
    }
    assert!(bledy.is_empty(), "{}", bledy.join("\n"));
}
