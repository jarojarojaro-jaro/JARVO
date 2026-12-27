//! `jarvo skrypt wrzuc_do_kernel`: wiadomość do skrzynki sesji omp (domyślnie Kernel) bez modelu i bez panelu.
//!
//! Wpis sesji i zapis pliku są te same co w panelu (`hq_omp_sesje::wpisy` i `wyslij`), więc skrzynka bierze wiadomość
//! jak każdą inną, a odpowiedź idzie do rozmowy sesji.

use std::io;
use std::path::{Path, PathBuf};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::wspolne::teraz_epoch;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use jarvo_narzedzia::profiles__sciezki;
use serde_json::{Map, Value, json};

use crate::evals_wyniki::{akcja_opcji, akcja_pomocy};
use crate::zgodnosc::{wypisz_stderr, wypisz_stdout};

const DOMYSLNA_NAZWA: &str = "Kernel";

const OPIS_CLI: &str = r#"Wiadomość do skrzynki sesji omp (domyślnie Kernel), bez modelu.

    jarvo skrypt wrzuc_do_kernel [--sesja <klucz>] <id>:<tekst> [<id>:<tekst> ...]

Sesje i ich skrzynki opisuje `<dane>/jarvo/konfig/sesje.json`. Bez `--sesja` wiadomość idzie do jedynej sesji o nazwie
„Kernel”. Id wymyśla wysyłający: 1 do 64 znaków z 0-9, A-Z, a-z, „_” i „-”. Ta sama wiadomość (id) drugi raz nie wchodzi.
Odpowiedź przychodzi do rozmowy sesji.
"#;

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt wrzuc_do_kernel",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "wiadomosci",
                    "nargs": "+",
                    "metavar": "ID:TEKST",
                    "wybory": null,
                    "wymagane": true,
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
                    akcja_opcji(
                        &["--sesja"],
                        "sesja",
                        "str",
                        Value::Null,
                        false,
                        Some("klucz sesji z sesje.json (domyślnie sesja o nazwie „Kernel”)")
                    )
                ]
            }
        ]
    })
}

fn wiadomosc(argument: &str) -> Result<(&str, &str), String> {
    argument
        .split_once(':')
        .map(|(id, tekst)| (id, tekst.trim()))
        .filter(|(id, tekst)| {
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && !tekst.is_empty()
        })
        .ok_or_else(|| format!("zły argument „{argument}”: oczekuję <id>:<tekst>"))
}

fn wybierz<'a>(sesje: &'a [(String, Wpis)], klucz: Option<&str>) -> Result<&'a Wpis, String> {
    let szukany = klucz.map(|k| k.trim().to_lowercase());
    let mut trafione = sesje.iter().map(|(_, w)| w).filter(|w| match &szukany {
        Some(k) => w.klucz == *k,
        None => w.nazwa.eq_ignore_ascii_case(DOMYSLNA_NAZWA),
    });
    match (trafione.next(), trafione.next()) {
        (Some(w), None) => Ok(w),
        _ => Err(match klucz {
            Some(k) => format!("nie ma sesji „{k}” ze skrzynką"),
            None => format!("nie ma jednej sesji o nazwie „{DOMYSLNA_NAZWA}” ze skrzynką"),
        }),
    }
}

/// Nazwy plików wiadomości, które skrzynka już zna.
fn znane_pliki(skrzynka: &Path) -> io::Result<Vec<String>> {
    let mut nazwy = Vec::new();
    // kolejność jak droga wiadomości: przeniesiona w trakcie czytania znajdzie się w następnym katalogu
    for katalog in ["nowe", "zrobione", "bledy", "wycofane"] {
        let wpisy = match std::fs::read_dir(skrzynka.join(katalog)) {
            Ok(wpisy) => wpisy,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for wpis in wpisy {
            nazwy.push(wpis?.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(nazwy)
}

/// Końcówka klucza wiadomości, stała dla id. Klucz panelu ma najwyżej 64 znaki, a na początku niesie czas, więc id
/// (też do 64 znaków) wchodzi do niego skrótem; całe stoi w pliku jako `message_id`.
fn znak_id(id: &str) -> String {
    format!("-r{}", &sha256_hex(id.as_bytes())[..16])
}

/// Czy plik niesie wiadomość o tym id: z tego polecenia, z panelu (`panel-<id>`) albo z datą
/// (`<RRRRMMDD-GGMMSS>-<id>`, tak piszą skrypty rutyn i dawny skrypt Pythona).
fn ta_sama(plik: &str, id: &str, znak: &str) -> bool {
    let Some(rdzen) = plik.strip_suffix(".json") else {
        return false;
    };
    rdzen.ends_with(znak)
        || rdzen.strip_suffix(id).is_some_and(|przed| {
            przed == "panel-"
                || przed.len() == 16
                    && przed.bytes().enumerate().all(|(i, b)| match i {
                        8 | 15 => b == b'-',
                        _ => b.is_ascii_digit(),
                    })
        })
}

fn wrzuc(w: &Wpis, argumenty: &[&str], wyjscie: &mut String) -> Result<(), String> {
    let wiadomosci = argumenty.iter().map(|a| wiadomosc(a)).collect::<Result<Vec<_>, _>>()?;
    let skrzynka = (w.skrzynka.as_deref())
        .filter(|_| w.blad.is_empty())
        .ok_or_else(|| format!("sesja „{}” nie ma czynnej skrzynki: {}", w.klucz, w.blad))?;
    // dwa wywołania naraz z tym samym id: drugie czeka i widzi plik pierwszego
    let zamek = jarvo_fundament::przenosne::Zamek::new(&skrzynka.join("wrzuc.lock"), true);
    let _blokada = zamek
        .zajmij(&mut || Ok(()))
        .map_err(|e| format!("nie blokuję {}: {e}", skrzynka.display()))?;
    let mut znane = znane_pliki(skrzynka).map_err(|e| format!("nie czytam {}: {e}", skrzynka.display()))?;
    // skrzynka bierze pliki po nazwie; czas na początku klucza jak w panelu daje kolejność argumentów
    let teraz_ms = (teraz_epoch() * 1000.0) as i64;
    for (ms, (id, tekst)) in (teraz_ms..).zip(wiadomosci) {
        let znak = znak_id(id);
        let stan = if znane.iter().any(|plik| ta_sama(plik, id, &znak)) {
            "już jest".to_owned()
        } else {
            let klucz = format!("p_{ms:013x}{znak}");
            let dodatki = Map::from_iter([
                ("zrodlo".to_owned(), Value::from("reczne")),
                ("message_id".to_owned(), Value::from(id)),
            ]);
            hq_omp_sesje::wyslij(w, tekst, &klucz, &[], &dodatki, &BrakZaleznosci)
                .map_err(|e| format!("wiadomość {id} nie weszła do skrzynki: {e}"))?;
            let plik = format!("panel-{klucz}.json");
            let stan = format!("zapisane {plik}");
            znane.push(plik);
            stan
        };
        wyjscie.push_str(&format!("{} · {id}: {stan}\n", w.nazwa));
    }
    Ok(())
}

/// Kod wyjścia, stdout i stderr polecenia dla podanego katalogu danych; `dom` ogranicza położenie skrzynek.
fn wykonaj(dane: &Path, dom: Option<&Path>, argv: &[String]) -> (i32, String, String) {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => Ok(pola),
        Ok(WynikSkryptu::Wyjscie(0)) => return (0, String::new(), String::new()),
        Ok(WynikSkryptu::Wyjscie(_)) => Err("złe argumenty".to_owned()),
        Err(e) => Err(e.to_string()),
    };
    let sesje = match hq_omp_sesje::wpisy(dane, dom, &BrakZaleznosci) {
        Ok(sesje) => sesje,
        Err(e) => return (1, String::new(), format!("błąd: {e}\n")),
    };
    let mut wyjscie = String::new();
    let wynik = pola.and_then(|pola| {
        let argumenty: Vec<&str> = (pola.get("wiadomosci").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let w = wybierz(&sesje, pola.get("sesja").and_then(Value::as_str))?;
        wrzuc(w, &argumenty, &mut wyjscie)
    });
    let Err(blad) = wynik else {
        return (0, wyjscie, String::new());
    };
    let klucze: Vec<&str> = (sesje.iter().filter(|(_, w)| w.skrzynka.is_some() && w.blad.is_empty()))
        .map(|(klucz, _)| klucz.as_str())
        .collect();
    let lista = if klucze.is_empty() {
        "brak".to_owned()
    } else {
        klucze.join(", ")
    };
    let plik = dane.join("jarvo").join("konfig").join("sesje.json");
    let bledy = format!("błąd: {blad} (sesje ze skrzynką w {}: {lista})\n", plik.display());
    (1, wyjscie, bledy)
}

/// Katalog domowy, względem którego stoją skrzynki: ten sam co u panelu i wykonawcy sesji, czyli dom procesu.
/// Proces agenta ma jako dom katalog swojego profilu w danych Jarva: wtedy liczy się dom konta, a bez niego polecenie
/// odmawia, żeby wiadomość nie trafiła do skrzynki w profilu, której nikt nie czyta. `None` to dom procesu.
fn dom_skrzynek(
    dane: &Path,
    dom_procesu: Option<PathBuf>,
    dom_konta: impl FnOnce() -> Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    if !dom_procesu.is_some_and(|dom| dom.starts_with(dane)) {
        return Ok(None);
    }
    (dom_konta().map(Some)).ok_or_else(|| {
        "proces agenta ma katalog domowy w swoim profilu, a katalogu domowego konta nie da się ustalić: \
         skrzynki sesji leżą poza profilem"
            .to_owned()
    })
}

/// Uruchamia `jarvo skrypt wrzuc_do_kernel` z argumentami bez nazwy skryptu.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let dane = match profiles__sciezki::dane(&Proces) {
        Ok(dane) => dane,
        Err(e) => {
            wypisz_stderr(&format!("błąd: {e}\n"));
            return 1;
        }
    };
    let dom = match dom_skrzynek(&dane, jarvo_fundament::system::dom().ok(), jarvo_fundament::system::dom_konta) {
        Ok(dom) => dom,
        Err(e) => {
            wypisz_stderr(&format!("błąd: {e}\n"));
            return 1;
        }
    };
    let (kod, wyjscie, bledy) = wykonaj(&dane, dom.as_deref(), argv);
    wypisz_stdout(&wyjscie);
    wypisz_stderr(&bledy);
    kod
}

#[cfg(test)]
mod testy {

    use jarvo_fundament::testowe::Katalog;

    use super::*;

    struct Proba(Katalog);

    impl Proba {
        fn nowa() -> Self {
            let t = Katalog::nowy();
            let konfig = t.sciezka().join("dane/jarvo/konfig");
            std::fs::create_dir_all(&konfig).unwrap();
            let sesja = |nazwa: &str, skrzynka: Value| {
                json!({
                    "nazwa": nazwa, "skrzynka": skrzynka, "czat": "-1001", "watek": "7",
                    "panel": {"zaplecze": "omp", "sesja": "019aa-bb", "sesje": t.sciezka().join("sesje")}
                })
            };
            let sesje = json!({
                "gpu": sesja("Kernel", json!(t.sciezka().join("kernel"))),
                "op": sesja("Operator", json!(t.sciezka().join("operator"))),
                "bez": sesja("Bez skrzynki", Value::Null),
                "wzgledna": sesja("Względna", json!("kernel/skrzynka")),
                "sklep": {"nazwa": "Sklep", "profil": "jarvo-sklep"},
            });
            std::fs::write(konfig.join("sesje.json"), sesje.to_string()).unwrap();
            Proba(t)
        }

        fn uruchom(&self, argv: &[&str]) -> (i32, String, String) {
            let argv: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
            wykonaj(&self.0.sciezka().join("dane"), Some(self.0.sciezka()), &argv)
        }

        /// Pliki `nowe/` w kolejności, w jakiej bierze je skrzynka.
        fn nowe(&self, skrzynka: &str) -> Vec<PathBuf> {
            let mut w = Wpis::nowy("x", "x");
            w.skrzynka = Some(self.0.sciezka().join(skrzynka));
            hq_omp_sesje::czekajace(&w).unwrap()
        }

        fn poloz(&self, sciezka: &str) {
            let plik = self.0.sciezka().join(sciezka);
            std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
            std::fs::write(plik, "{}").unwrap();
        }
    }

    fn tresc(plik: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(plik).unwrap()).unwrap()
    }

    #[test]
    fn dwie_wiadomosci_dla_kernela_w_kolejnosci_argumentow() {
        let p = Proba::nowa();
        // po samym id kolejność byłaby odwrotna
        let (kod, wyjscie, _) = p.uruchom(&["9:https://x.com/a/status/1", "10: drugi: link "]);
        assert_eq!(kod, 0);
        let pliki: Vec<Value> = p.nowe("kernel").iter().map(|f| tresc(f)).collect();
        let pole = |k: &str| pliki.iter().map(|m| m[k].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(pole("message_id"), ["9", "10"]);
        assert_eq!(pole("tekst"), ["https://x.com/a/status/1", "drugi: link"]);
        assert_eq!(pole("zrodlo"), ["reczne", "reczne"]);
        assert_eq!(pole("dopisek"), ["gpu", "gpu"]);
        assert_eq!((pole("chat_id")[0], pole("watek")[0]), ("-1001", "7"));
        assert!(wyjscie.starts_with("Kernel · 9: zapisane panel-"), "{wyjscie}");
    }

    #[test]
    fn to_samo_id_wchodzi_raz() {
        let p = Proba::nowa();
        // najdłuższe id i id od podkreślnika: klucz panelu by ich nie przyjął
        let dlugie = format!("{}:a", "x".repeat(64));
        for argument in ["305:a", "_z:a", dlugie.as_str()] {
            let ile = p.nowe("kernel").len();
            assert_eq!(p.uruchom(&[argument, argument]).0, 0);
            let (kod, wyjscie, _) = p.uruchom(&[argument]);
            assert_eq!((kod, p.nowe("kernel").len()), (0, ile + 1), "{argument}");
            assert!(wyjscie.ends_with(": już jest\n"), "{wyjscie}");
        }
        // id, które jest tylko końcówką innego, to inna wiadomość
        assert!(p.uruchom(&["5:a"]).1.contains("5: zapisane"));
    }

    #[test]
    fn id_wziete_przez_skrzynke_nie_wchodzi_ponownie() {
        let p = Proba::nowa();
        assert_eq!(p.uruchom(&["305:a"]).0, 0);
        let mut plik = p.nowe("kernel").remove(0);
        for katalog in ["zrobione", "bledy", "wycofane"] {
            let kat = p.0.sciezka().join("kernel").join(katalog);
            std::fs::create_dir_all(&kat).unwrap();
            let cel = kat.join(plik.file_name().unwrap());
            std::fs::rename(&plik, &cel).unwrap();
            plik = cel;
            assert_eq!(p.uruchom(&["305:a"]).1, "Kernel · 305: już jest\n", "{katalog}");
            assert!(p.nowe("kernel").is_empty());
        }
    }

    #[test]
    fn id_z_pliku_z_data_i_z_panelu_nie_wchodzi_ponownie() {
        let p = Proba::nowa();
        p.poloz("operator/zrobione/20261114-041000-318.json");
        p.poloz("operator/zrobione/panel-op2311.json");
        let (kod, wyjscie, _) = p.uruchom(&["--sesja", "OP", "318:było", "op2311:było", "321:nowe", "000-318:nowe"]);
        assert_eq!(kod, 0);
        assert!(wyjscie.starts_with("Operator · 318: już jest\nOperator · op2311: już jest\n"));
        assert_eq!(p.nowe("operator").len(), 2);
        assert!(!p.0.sciezka().join("kernel").exists());
    }

    #[test]
    fn bledy_bez_zapisu_z_lista_sesji() {
        let p = Proba::nowa();
        let dlugie = format!("{}:x", "x".repeat(65));
        for (argv, fraza) in [
            (
                vec!["--sesja", "nieznana", "1:x"],
                "nie ma sesji „nieznana” ze skrzynką",
            ),
            (vec!["--sesja", "sklep", "1:x"], "nie ma sesji „sklep” ze skrzynką"),
            (vec!["--sesja", "bez", "1:x"], "sesja „bez” nie ma czynnej skrzynki"),
            (
                vec!["--sesja", "wzgledna", "1:x"],
                "sesja „wzgledna” nie ma czynnej skrzynki",
            ),
            (vec!["1:dobry", "bez-dwukropka"], "zły argument „bez-dwukropka”"),
            (vec!["../x:tekst"], "zły argument"),
            (vec!["1:  "], "zły argument"),
            (vec![dlugie.as_str()], "zły argument"),
            (vec![], "złe argumenty"),
        ] {
            let (kod, wyjscie, bledy) = p.uruchom(&argv);
            assert_eq!((kod, wyjscie.as_str()), (1, ""), "{argv:?}");
            assert!(
                bledy.contains(fraza) && bledy.ends_with("sesje.json: gpu, op)\n"),
                "{bledy}"
            );
        }
        assert!(!p.0.sciezka().join("kernel").exists());
    }

    #[test]
    fn tylda_w_konfiguracji_znaczy_podany_dom() {
        let p = Proba::nowa();
        let sesje = json!({"gpu": {
            "nazwa": "Kernel", "skrzynka": "~/kernel",
            "panel": {"zaplecze": "omp", "sesja": "019aa-bb", "sesje": "~/sesje"}
        }});
        std::fs::write(p.0.sciezka().join("dane/jarvo/konfig/sesje.json"), sesje.to_string()).unwrap();
        let (kod, wyjscie, bledy) = p.uruchom(&["7:a"]);
        assert_eq!((kod, bledy.as_str()), (0, ""));
        assert!(wyjscie.starts_with("Kernel · 7: zapisane"), "{wyjscie}");
        assert_eq!(p.nowe("kernel").len(), 1);
    }

    #[test]
    fn dom_skrzynek_to_dom_procesu_a_u_agenta_dom_konta() {
        let dane = Path::new("/srv/jarvo/dane");
        let konto = || Some(PathBuf::from("/home/jan"));
        // usługa i terminal właściciela: dom procesu, także gdy różni się od domu z bazy kont
        assert_eq!(dom_skrzynek(dane, Some("/srv/jan".into()), konto), Ok(None));
        assert_eq!(dom_skrzynek(dane, None, konto), Ok(None));
        // proces agenta: dom w profilu
        let profil = PathBuf::from("/srv/jarvo/dane/profiles/jarvo/home");
        assert_eq!(dom_skrzynek(dane, Some(profil.clone()), konto), Ok(Some("/home/jan".into())));
        let blad = dom_skrzynek(dane, Some(profil), || None).unwrap_err();
        assert!(blad.contains("katalogu domowego konta nie da się ustalić"), "{blad}");
    }

    #[test]
    fn bez_konfiguracji_kod_1() {
        let t = Katalog::nowy();
        let (kod, _, bledy) = wykonaj(t.sciezka(), Some(t.sciezka()), &["1:x".to_owned()]);
        assert_eq!(kod, 1);
        assert!(
            bledy.contains("o nazwie „Kernel”") && bledy.ends_with("sesje.json: brak)\n"),
            "{bledy}"
        );
    }
}
