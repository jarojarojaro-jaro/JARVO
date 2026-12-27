//! Hermes z wtyczką `jarvo-komputer`: brama, pracownicy kart i rozmowy panelu. Każdy pracownik to osobny proces
//! `jarvo-komputer wtyczka`, a łącznik Pythona zastępuje `Pracownik`: trzyma otoczenie procesu Hermesa, wysyła je
//! z każdym żądaniem i nanosi zmiany z odpowiedzi.

use super::*;
use crate::bramka::{KARTA_EKRANU_ENV, ROZMOWA_ENV, TABLICA_ENV};
use crate::wtyczka::ekran::{Env, rozmowa_sesji, zapewnij_grupe};
use crate::wtyczka::obsluz::obsluz;
use crate::wtyczka::stale::EnvZmiany;
use jarvo_fundament::testowe::Katalog;

const ROZMOWA: &str = "rozmowa";

type Otoczenie = Map<String, Value>;

fn nanies(env: &mut Otoczenie, zmiany: &Value) {
    for (k, v) in zmiany["ustaw"].as_object().into_iter().flatten() {
        env.insert(k.clone(), v.clone());
    }
    for k in zmiany["usun"].as_array().into_iter().flatten() {
        env.shift_remove(k.as_str().unwrap());
    }
}

/// `HERMES_CUA_DRIVER_CMD`: program, który z argumentem `mcp` jest bramką, a z innym (`manifest`) kończy się błędem.
/// Na POSIX to powłoka, która czyta plik `mcp` z katalogu pracownika: świeżo zapisanego programu nie da się uruchomić
/// („Text file busy”), gdy równoległy test właśnie rozwidla ten proces.
fn polecenie_bramki(katalog: &Path) -> String {
    let exe = std::env::current_exe().unwrap();
    let (exe, argumenty) = (exe.to_str().unwrap(), ARGUMENTY.join(" "));
    if cfg!(windows) {
        let plik = katalog.join("bramka.cmd");
        let tresc = format!(
            "@echo off\r\nif not \"%~1\"==\"mcp\" exit /b 1\r\nset {CZASOWNIK}=mcp\r\n\"{exe}\" {argumenty}\r\n"
        );
        std::fs::write(&plik, tresc).unwrap();
        plik.to_str().unwrap().to_owned()
    } else {
        let tresc = format!("export {CZASOWNIK}=mcp\nexec '{exe}' {argumenty}\n");
        std::fs::write(katalog.join("mcp"), tresc).unwrap();
        "/bin/sh".to_owned()
    }
}

/// Brama Hermesa: wtyczka przy ładowaniu zakłada klucz grupy ekranu w jej otoczeniu.
struct Brama {
    katalog: PathBuf,
    env: Otoczenie,
}

impl Brama {
    fn nowa(korzen: &Path) -> Self {
        let sciezka = korzen.to_str().unwrap();
        let bramka = polecenie_bramki(korzen);
        let mut env = Otoczenie::new();
        for klucz in ["PATH", "PATHEXT", "TMPDIR", "TEMP", "TMP", "SystemRoot", "ComSpec"] {
            if let Ok(v) = std::env::var(klucz) {
                env.insert(klucz.to_owned(), json!(v));
            }
        }
        for (klucz, wartosc) in [
            ("JARVO_ROOT", sciezka),
            ("HERMES_HOME", sciezka),
            ("HOME", sciezka),
            ("USERPROFILE", sciezka),
            ("HERMES_CUA_DRIVER_CMD", bramka.as_str()),
            (GRUPA_ENV, "do-zastapienia-przez-brame"),
            (KARTA_EKRANU_ENV, "t_cudza"),
        ] {
            env.insert(klucz.to_owned(), json!(wartosc));
        }
        let mut brama = Self {
            katalog: korzen.to_owned(),
            env,
        };
        brama.zaladuj_wtyczke();
        assert!(!brama.env.contains_key(KARTA_EKRANU_ENV), "brama niesie cudzą kartę");
        brama
    }

    fn zaladuj_wtyczke(&mut self) {
        let mut env = Env::z_zadania(Some(&self.env));
        let zmiany = zapewnij_grupe(std::process::id(), &mut env).unwrap();
        nanies(&mut self.env, &json!(zmiany.do_json()));
    }

    fn grupa(&self) -> &str {
        self.env[GRUPA_ENV].as_str().unwrap()
    }

    /// Pracownik karty dostaje od dispatchera kanbana kopię otoczenia bramy; pusta karta to rozmowy panelu.
    fn pracownik(&self, karta: &str) -> Pracownik {
        let mut env = self.env.clone();
        if !karta.is_empty() {
            env.insert(KARTA_ENV.to_owned(), json!(karta));
            env.insert(TABLICA_ENV.to_owned(), json!("default"));
        }
        let mut p = Pracownik {
            computer_use: HashMap::new(),
            program: Program::nowy(program("wtyczka").current_dir(&self.katalog)),
            env,
            n: 0,
        };
        let grupa = p.zapytaj("grupa_ekranu", json!({}));
        assert_eq!(grupa, p.env[GRUPA_ENV]);
        p
    }
}

struct Pracownik {
    /// Bramki computer_use Hermesa, po jednej na rozmowę.
    computer_use: HashMap<String, Klient>,
    program: Program,
    env: Otoczenie,
    n: u64,
}

impl Pracownik {
    fn zapytaj(&mut self, op: &str, pola: Value) -> Value {
        self.n += 1;
        let mut zadanie = json!({"id": self.n, "op": op, "pid": self.program.pid(), "env": self.env});
        zadanie
            .as_object_mut()
            .unwrap()
            .extend(pola.as_object().unwrap().clone());
        self.program.wyslij(&zadanie);
        let mut odp = self.program.odpowiedz(self.n);
        assert_eq!(odp["ok"], true, "{odp}");
        nanies(&mut self.env, &odp["env"]);
        odp["wynik"].take()
    }

    /// Narzędzie `komputer`.
    fn komputer(&mut self, sesja: &str, args: Value) -> String {
        let odp = self.zapytaj("obsluz", json!({"args": args, "kontekst": {"session_id": sesja}}));
        odp.as_str().unwrap().to_owned()
    }

    fn idz(&mut self, sesja: &str, adres: &str) -> String {
        self.komputer(sesja, json!({"akcja": "idz", "adres": adres}))
    }

    /// Bramka computer_use: otoczenie pracownika bez `HERMES_KANBAN_*`, z rozmową od wtyczki.
    fn bramka_cu(&mut self, sesja: &str) -> Klient {
        let rozmowa = self.zapytaj("rozmowa_sesji", json!({"session_id": sesja}));
        let mut env = self.env.clone();
        env.retain(|k, _| !k.starts_with("HERMES_KANBAN_"));
        env.insert(ROZMOWA_ENV.to_owned(), rozmowa);
        let korzen = Path::new(env["JARVO_ROOT"].as_str().unwrap());
        Klient::nowy(korzen, env.iter().map(|(k, v)| (k, v.as_str().unwrap())))
    }

    fn cu(&mut self, sesja: &str, nazwa: &str, args: Value) -> Value {
        let mut klient = match self.computer_use.remove(sesja) {
            Some(klient) => klient,
            None => self.bramka_cu(sesja),
        };
        let w = klient.narzedzie(nazwa, args);
        self.computer_use.insert(sesja.to_owned(), klient);
        w
    }

    fn okna_cu(&mut self, sesja: &str) -> Vec<u64> {
        let w = self.cu(sesja, "list_windows", json!({}));
        let okna = w["structuredContent"]["windows"].as_array().unwrap();
        okna.iter().map(|o| o["window_id"].as_u64().unwrap()).collect()
    }
}

/// Numer okna z odpowiedzi `idz`.
fn numer_okna(odp: &str) -> u64 {
    let reszta = odp.strip_prefix("ok: okno ").unwrap_or_else(|| panic!("{odp}"));
    reszta.split_whitespace().next().unwrap().parse().unwrap()
}

/// `komputer` w procesie testu; `sesja` to rozmowa Hermesa.
fn wtyczka(korzen: &Path, sesja: Option<&str>, args: Value) -> Value {
    let mut env = Env::z_zadania(json!({"JARVO_ROOT": korzen.to_str().unwrap()}).as_object());
    let kontekst = sesja.map_or(json!({}), |s| json!({"session_id": s}));
    let pid = std::process::id();
    let odp = obsluz(&args, Some(&kontekst), &mut env, pid, &mut EnvZmiany::default()).unwrap();
    serde_json::from_str(&odp).unwrap()
}

#[test]
fn wtyczka_pyta_usluge_i_oddaje_ekran() {
    let usluga = Usluga::nowa();
    let stan = wtyczka(usluga.korzen(), None, json!({"akcja": "stan"}));
    for (pole, wartosc) in [
        ("ok", true),
        ("dziala", true),
        ("drzewo_dostepnosci", true),
        ("wstrzymane", false),
    ] {
        assert_eq!(stan[pole], wartosc, "{pole}: {stan}");
    }
    let prosba = json!({"akcja": "oddaj", "prosba": "Zaloguj się do panelu sklepu i daj znać"});
    let odp = wtyczka(usluga.korzen(), None, prosba);
    assert_eq!(odp["wstrzymane"], true, "{odp}");
    assert!(odp["kto_wstrzymal"].as_str().unwrap().starts_with("Jarvo"), "{odp}");
    let odp = wtyczka(usluga.korzen(), None, json!({"akcja": "dziennik", "n": 5}));
    assert_eq!(odp["ok"], true, "{odp}");
}

#[test]
fn oddanie_rozmowy_nie_blokuje_innego_okna() {
    let usluga = Usluga::nowa();
    let grupa = "a".repeat(32);
    let klient = |sesja: &str| {
        let rozmowa = rozmowa_sesji(Some(&json!(sesja)));
        usluga.klient(&[(GRUPA_ENV, &grupa), (ROZMOWA_ENV, &rozmowa)])
    };
    let (mut a, mut b) = (klient("zakup"), klient("film"));
    udane(&a.patrz());
    udane(&b.patrz());
    let prosba = json!({"akcja": "oddaj", "prosba": "Sprawdź koszyk"});
    let odp = wtyczka(usluga.korzen(), Some("zakup"), prosba);
    assert_eq!(odp["wstrzymane"], true, "{odp}");
    let odp = wtyczka(usluga.korzen(), Some("film"), json!({"akcja": "stan"}));
    assert_eq!(odp["wstrzymane"], false, "{odp}");
    odmowa(&a.klik(), "wstrzymane");
    udane(&b.klik());
    assert_ne!(a.okno(), b.okno());
    let pauza = json!({"polecenie": "pauza", "token": TOKEN});
    usluga.wejscie.polecenie(&pauza, None).unwrap();
    odmowa(&b.klik(), "wstrzymane");
}

/// Proces potomny (pracownik karty z otoczeniem bramy Hermesa) dziedziczy klucz grupy ekranu razem z resztą otoczenia:
/// wtyczka bierze tam własny klucz z PID procesu, a obok kartę procesu, którą Hermes zostawia bramce computer_use.
#[test]
fn pracownik_karty_ma_wlasny_klucz_grupy_ekranu() {
    let k = Katalog::nowy();
    let mut brama = Brama::nowa(k.sciezka());
    let klucz = brama.grupa().to_owned();
    assert!(klucz.starts_with(&format!("p{}-", std::process::id())), "{klucz}");
    brama.zaladuj_wtyczke();
    assert_eq!(brama.grupa(), klucz);

    let p = brama.pracownik("t_8a8a79ab");
    let grupa = p.env[GRUPA_ENV].as_str().unwrap();
    assert_ne!(grupa, klucz);
    assert!(grupa.starts_with(&format!("p{}-", p.program.pid())), "{grupa}");
    assert!(WZOR_GRUPY.is_match(grupa), "{grupa}");
    assert_eq!(p.env[KARTA_EKRANU_ENV], "t_8a8a79ab");
}

/// Incydent 16.11 od początku do końca: brama Hermesa ładuje wtyczkę, dispatcher kanbana daje pracownikom kart kopię jej
/// otoczenia, każdy pracownik ma wtyczkę i bramkę. Karta B przechodzi pod adres, puszcza kroki, patrzy i czeka we
/// własnym oknie, a okno karty A zostaje nietknięte.
#[test]
fn karty_w_osobnych_pracownikach_kazda_we_wlasnym_oknie() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    let brama = Brama::nowa(usluga.korzen());
    let (mut a, mut b) = (brama.pracownik("t_87d11e3a"), brama.pracownik("t_8a2f5f5e"));
    let odp = a.idz(ROZMOWA, "https://accounts.google.com/signup");
    let okno_a = numer_okna(&odp);
    // idz oddaje od razu widok z numerami, ten sam co patrz
    let (_, widok) = odp.split_once("widok strony (jak z patrz):\n").unwrap();
    let patrz = a.komputer(ROZMOWA, json!({"akcja": "patrz"}));
    assert!(widok.contains("entry „E-mail”"), "{widok}");
    assert_eq!(
        widok.lines().skip(1).collect::<Vec<_>>(),
        patrz.lines().skip(2).collect::<Vec<_>>()
    );
    let okno_b = numer_okna(&b.idz(ROZMOWA, "https://gotranscript.com/register"));
    assert_ne!(okno_a, okno_b);
    for args in [
        json!({"akcja": "kroki", "kroki": [{"type_text": {"name": "E-mail", "text": "jarvo@example.com"}}]}),
        json!({"akcja": "patrz"}),
        json!({"akcja": "czekaj", "tekst": "Utwórz konto"}),
    ] {
        let przed = st.ile_wywolan();
        b.komputer(ROZMOWA, args.clone());
        assert_eq!(st.okna_od(przed), HashSet::from([Some(okno_b)]), "{args}");
    }
    let grupy = [&brama.env, &a.env, &b.env].map(|env| env[GRUPA_ENV].as_str().unwrap());
    assert_eq!(HashSet::from(grupy).len(), 3, "{grupy:?}");
    let patrz = a.komputer(ROZMOWA, json!({"akcja": "patrz"}));
    assert!(patrz.contains("„Dodaj do koszyka”"), "{patrz}");
    assert_eq!(st.ostatnie_okno(), okno_a);
    let odp = b.komputer(ROZMOWA, json!({"akcja": "patrz", "okno": okno_a}));
    let blad = "BŁĄD zablokowane: Komputer Jarva: to okno przeglądarki należy do innego zadania agenta";
    assert!(odp.starts_with(blad), "{odp}");
}

/// 17.11 00:25 karta t_8a8a79ab (jeden pracownik): `komputer` idz przeszło, a computer_use tej samej karty dostał `zajete`
/// od własnego narzędzia, bo Hermes buduje otoczenie bramki computer_use bez `HERMES_KANBAN_*`. Kolejność jak na żywo:
/// idz, potem pierwsze computer_use. computer_use innej karty widzi w list_windows tylko swoje okno.
#[test]
fn computer_use_i_komputer_jednej_karty_jedno_okno() {
    let usluga = Usluga::nowa();
    let brama = Brama::nowa(usluga.korzen());
    let (mut a, mut b) = (brama.pracownik("t_8a8a79ab"), brama.pracownik("t_8a2f5f5e"));
    let okno_a = numer_okna(&a.idz(ROZMOWA, "https://www.oneforma.com/"));
    for (nazwa, args) in [
        ("start_session", json!({})),
        ("set_config", json!({"capture_mode": "som"})),
        ("set_agent_cursor_enabled", json!({"enabled": true})),
        ("list_windows", json!({})),
        ("get_window_state", json!({"pid": PID})),
    ] {
        udane(&a.cu(ROZMOWA, nazwa, args));
    }
    assert_eq!(a.okna_cu(ROZMOWA), [okno_a]);
    let patrz = a.komputer(ROZMOWA, json!({"akcja": "patrz"})); // i z powrotem do wtyczki
    assert!(patrz.contains("„Dodaj do koszyka”"), "{patrz}");
    let okna_b = b.okna_cu(ROZMOWA);
    assert!(okna_b.len() == 1 && okna_b[0] != okno_a, "{okna_b:?}");
    cudze(&b.cu(ROZMOWA, "get_window_state", json!({"pid": PID, "window_id": okno_a})));
    let mut karty = Vec::new();
    let mut rozmowy = HashSet::new();
    for s in usluga.wejscie.sesje() {
        let KluczEkranu::Grupa { karta, rozmowa, .. } = s.klucz_ekranu() else {
            panic!("sesja {} bez grupy", s.numer());
        };
        karty.push(karta.unwrap());
        rozmowy.insert(rozmowa.unwrap());
    }
    karty.sort();
    assert_eq!(karty, ["t_8a2f5f5e", "t_8a8a79ab", "t_8a8a79ab"]); // B: sam computer_use
    assert_eq!(rozmowy.len(), 1, "ta sama rozmowa w obu pracownikach");
}

/// 27.11 ok. 05:30: rozmowy panelu C1 (edytor HQ) i W1 (oferty OLX) w jednym procesie bramy Hermesa miały ten sam klucz
/// grupy ekranu i żadnej karty, więc wejście liczyło je jak jedno zadanie: `computer_use hotkey ctrl+z` w C1 dał paragon
/// ze strony OLX z W1, a `capture` C1 widział kartę W1. Rozmowa Hermesa w kluczu bramek daje każdej własne okno,
/// a computer_use i `komputer` jednej rozmowy je dzielą.
#[test]
fn dwie_rozmowy_panelu_jednej_bramy_w_osobnych_oknach() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    let mut brama = Brama::nowa(usluga.korzen()).pracownik("");
    let (c1, w1) = ("w_001a21b31b2d12bff7794", "w_001a21b41b7cdae1c91a6");
    let okno_c1 = numer_okna(&brama.idz(c1, "https://hq.jarvo.test/edytor"));
    let okno_w1 = numer_okna(&brama.idz(w1, "https://www.olx.pl/d/oferta/rower"));
    assert_ne!(okno_c1, okno_w1);
    for (sesja, okno) in [(c1, okno_c1), (w1, okno_w1)] {
        assert_eq!(brama.okna_cu(sesja), [okno]);
        let przed = st.ile_wywolan();
        for (nazwa, args) in [
            ("get_window_state", json!({"pid": PID})),
            ("hotkey", json!({"pid": PID, "keys": ["ctrl", "z"]})),
            ("hotkey", json!({"pid": PID, "keys": ["ctrl", "l"]})),
            ("get_desktop_state", json!({"pid": PID})),
        ] {
            brama.cu(sesja, nazwa, args);
        }
        assert_eq!(st.okna_od(przed), HashSet::from([Some(okno)]));
        let cofnij = (
            "hotkey".to_owned(),
            json!({"pid": PID, "keys": ["ctrl", "z"], "window_id": okno}),
        );
        assert!(st.stan().wywolania[przed..].contains(&cofnij), "{sesja}");
    }
    let cofnij = json!({"pid": PID, "window_id": okno_w1, "keys": ["ctrl", "z"]});
    cudze(&brama.cu(c1, "hotkey", cofnij));
    cudze(&brama.cu(w1, "get_window_state", json!({"pid": PID, "window_id": okno_c1})));
    let mut zadania: HashMap<KluczEkranu, usize> = HashMap::new();
    for s in usluga.wejscie.sesje() {
        *zadania.entry(s.klucz_ekranu()).or_default() += 1;
    }
    // w każdej rozmowie komputer i computer_use
    assert_eq!(zadania.into_values().collect::<Vec<_>>(), [2, 2]);
    assert_eq!(usluga.odmowy("zajete"), 0);
}
