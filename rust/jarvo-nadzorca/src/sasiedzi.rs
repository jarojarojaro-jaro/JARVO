//! Zależności nadzorcy `jarvo_logika_instalacji::nadzorca::Sasiedzi` na modułach rdzenia, procesach i kanałach.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::lokalny_instalator;
use jarvo_logika_instalacji::nadzorca::{self, Sasiedzi, WynikPoleceniaKompilacji, ZmianaLamy};
use jarvo_narzedzia::sprzatanie_kart::{self, BladUruchomienia, Uruchom, WynikUruchomienia};

use crate::glowne::Zaleznosci;

fn pary_do_mapy(env: &[(String, String)]) -> HashMap<String, String> {
    env.iter().cloned().collect()
}

/// Prywatny port dashboardu Hermesa za panelem: od 9121 pierwszy wolny, inny niż port panelu. Druga instalacja obok
/// i dashboard innego Hermesa mogą trzymać 9121, a panel połączyłby się wtedy z cudzym Hermesem.
fn wolny_port_hermesa(port_panelu: i64) -> i64 {
    (9121..9141u16)
        .filter(|&p| i64::from(p) != port_panelu)
        .find(|&p| lokalny_instalator::port_wolny_rdzen("127.0.0.1", p))
        .map_or(if port_panelu == 9121 { 9122 } else { 9121 }, i64::from)
}

fn losowe_bajty(ile: usize) -> Result<Vec<u8>, Blad> {
    let mut bajty = vec![0u8; ile];
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut plik = std::fs::File::open("/dev/urandom").map_err(Blad::bez_sciezki)?;
        plik.read_exact(&mut bajty).map_err(Blad::bez_sciezki)?;
    }
    #[cfg(windows)]
    {
        if !wypelnij_losowe_windows(&mut bajty) {
            return Err(Blad::bez_sciezki(std::io::Error::other(
                "nie udało się pobrać losowych bajtów",
            )));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        return Err(Blad::bez_sciezki(std::io::Error::other("brak źródła losowych bajtów")));
    }
    Ok(bajty)
}

#[cfg(windows)]
#[link(name = "advapi32")]
// SAFETY: deklaracja funkcji systemowej z poprawną sygnaturą typu C.
unsafe extern "system" {
    fn SystemFunction036(pb_buffer: *mut u8, cb_buffer: u32) -> u8;
}

#[cfg(windows)]
fn wypelnij_losowe_windows(bajty: &mut [u8]) -> bool {
    let Ok(ile) = u32::try_from(bajty.len()) else {
        return false;
    };
    // SAFETY: bufor ma `ile` bajtów; SystemFunction036 wypełnia go losowymi danymi.
    unsafe { SystemFunction036(bajty.as_mut_ptr(), ile) != 0 }
}

fn token_hex(ile: usize) -> Result<String, Blad> {
    let bajty = losowe_bajty(ile)?;
    let mut wynik = String::with_capacity(bajty.len() * 2);
    for b in bajty {
        use std::fmt::Write as _;
        let _ = write!(&mut wynik, "{b:02x}");
    }
    Ok(wynik)
}

/// Ścieżka `jarvo-panel` obok aktywnej wersji (`bin/`), a w drzewie deweloperskim obok `jarvo`.
fn sciezka_panelu(u: &Uklad) -> Option<PathBuf> {
    let nazwa = if cfg!(windows) {
        "jarvo-panel.exe"
    } else {
        "jarvo-panel"
    };
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    let biez = jarvo_logika_instalacji::srodowisko::biezace(u);
    if let Some(Value::String(app)) = biez.get("app")
        && !app.is_empty()
    {
        let p = system::pathlib(std::ffi::OsStr::new(app.as_str()));
        kandydaci.push(p.join("bin").join(nazwa));
    }
    let app = crate::katalog_aplikacji(u);
    kandydaci.push(app.join("bin").join(nazwa));
    if let Ok(exe) = std::env::current_exe()
        && let Some(katalog) = exe.parent()
    {
        kandydaci.push(katalog.join(nazwa));
    }
    for kandydat in kandydaci {
        if kandydat.is_file() {
            return Some(system::pathlib(kandydat.as_os_str()));
        }
    }
    None
}

pub(crate) fn stan_serwisu_impl(u: &Uklad) -> Result<(Option<Value>, String), Blad> {
    if !u.stan.is_dir() {
        return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
    }
    match jarvo_kanal::status(u) {
        Ok(stan) => {
            let stan = if stan.is_object() {
                stan
            } else {
                let mut mapa = Map::new();
                mapa.insert("stan".to_owned(), stan);
                Value::Object(mapa)
            };
            Ok((Some(stan), String::new()))
        }
        Err(e) => {
            let tekst = e.to_string();
            let przyciety: String = tekst.trim().chars().take(160).collect();
            let powod = if przyciety.is_empty() {
                instalator::nazwa_wyjatku_rdzenia(&e)
            } else {
                przyciety
            };
            Ok((None, powod))
        }
    }
}

pub(crate) fn czekaj_na_tury_impl(u: &Uklad) -> Result<(), Blad> {
    let mut aktywne = || Ok(instalator::aktywne_tury(u));
    let mut log = |tekst: &str| -> Result<(), instalator::BladI> {
        crate::wypisz(tekst, false);
        Ok(())
    };
    let mut czekaj = |sekundy: f64| -> Result<(), instalator::BladI> {
        if sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    let mut zegar = || Ok(nadzorca::teraz_mono());
    let mut przerwanie = || Ok(());
    let wlasna = if std::env::var_os("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
        1
    } else {
        0
    };
    instalator::czekaj_na_tury(
        &mut aktywne,
        &mut log,
        instalator::CZAS_TUR,
        &mut czekaj,
        &mut zegar,
        wlasna,
        &mut przerwanie,
    )
    .map_err(crate::blad_z_blad_i)?;
    Ok(())
}

struct UruchomProces;

impl Uruchom<Blad> for UruchomProces {
    type Wynik = Output;

    fn uruchom(&mut self, argv: &[OsString]) -> Result<Self::Wynik, BladUruchomienia<Blad>> {
        let Some(program) = argv.first() else {
            return Err(BladUruchomienia::Nieudane);
        };
        let mut cmd = std::process::Command::new(program);
        cmd.args(&argv[1..]);
        cmd.stdin(std::process::Stdio::null());
        let mut przerwanie = || Ok::<(), Blad>(());
        let wynik = proces::wynik::<Blad>(
            &mut cmd,
            Duration::from_secs(10),
            false,
            None,
            &mut przerwanie,
            &mut proces::spij::<Blad>,
        )
        .map_err(BladUruchomienia::Inne)?;
        match wynik {
            Ok(Some(out)) => Ok(out),
            Ok(None) => Err(BladUruchomienia::Nieudane),
            Err(_) => Err(BladUruchomienia::Nieudane),
        }
    }

    fn odczytaj(&mut self, wynik: &Self::Wynik) -> Result<WynikUruchomienia, Blad> {
        Ok(WynikUruchomienia {
            returncode: i64::from(proces::kod(wynik.status)),
            stdout: proces::tekst(&wynik.stdout),
        })
    }
}

fn sprzataj_impl(dane: &Path) -> Result<Vec<(String, f64)>, Blad> {
    let mut systemctl = || Ok::<Option<OsString>, Blad>(sprzatanie_kart::systemctl());
    let mut uruchom = UruchomProces;
    let mut czas = || Ok::<f64, Blad>(nadzorca::teraz_epoch());
    sprzatanie_kart::sprzataj(
        dane,
        None,
        sprzatanie_kart::ZAPAS,
        &mut systemctl,
        &mut uruchom,
        &mut czas,
    )
}

impl Sasiedzi for Zaleznosci {
    fn argv_hermesa(&self, checkout: &Path, argumenty: &[String]) -> Result<Vec<String>, Blad> {
        Ok(jarvo_logika_instalacji::hermes::argv_hermesa(checkout, argumenty))
    }

    fn panel_jarva(
        &self,
        u: &Uklad,
        port: i64,
        env: &[(String, String)],
    ) -> Result<Option<nadzorca::PanelJarva>, Blad> {
        let Some(bin) = sciezka_panelu(u) else {
            return Ok(None);
        };
        let hermes_port = match env
            .iter()
            .find(|(k, _)| k == "JARVO_HERMES_PORT")
            .map(|(_, v)| system::py_strip(v))
            .filter(|v| !v.is_empty())
        {
            Some(tekst) => match tekst.parse::<i64>().ok().filter(|p| (1..=65535).contains(p)) {
                Some(p) => p,
                None => {
                    return Err(nadzorca::blad_nadzorcy(format!(
                        "JARVO_HERMES_PORT={}: potrzebny numer portu od 1 do 65535.",
                        system::repr_napisu(tekst)
                    )));
                }
            },
            None => wolny_port_hermesa(port),
        };
        if hermes_port == port {
            return Err(nadzorca::blad_nadzorcy(format!(
                "panel i Hermes na tym samym porcie {port}: zmień JARVO_PANEL_PORT albo JARVO_HERMES_PORT."
            )));
        }
        Ok(Some(nadzorca::PanelJarva {
            argv: vec![bin.to_string_lossy().into_owned()],
            hermes_port,
        }))
    }

    fn token_panelu(&self) -> Result<String, Blad> {
        token_hex(32)
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        jarvo_logika_instalacji::wywolania::python_instalacji(u).ok_or_else(|| {
            Blad::komunikat(
                jarvo_fundament::blad::Rodzaj::BrakPliku,
                "brak Pythona instalacji (python313 albo Hermes)",
            )
        })
    }

    fn argumenty_korzenia(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<String>, Blad> {
        let mapa = pary_do_mapy(env);
        instalator::argumenty_korzenia(u, Some(&mapa)).map_err(crate::blad_z_blad_i)
    }

    fn env_podprocesu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<(String, String)>, Blad> {
        let mapa = pary_do_mapy(env);
        let domyslny = instalator::korzen_domyslny(u, Some(&mapa)).map_err(crate::blad_z_blad_i)?;
        let mut wynik: Vec<(String, String)> = env
            .iter()
            .filter(|(k, _)| {
                let gora = k.to_uppercase();
                gora != "JARVO_TOKEN" && gora != "JARVO_REF"
            })
            .cloned()
            .collect();
        if domyslny {
            wynik.retain(|(k, _)| k != "JARVO_ROOT");
        }
        Ok(wynik)
    }

    fn komputer_nakladka_bramki(&self, u: &Uklad, app: &Path) -> Result<(), Blad> {
        crate::komputer::nakladka_bramki(u, app)
    }

    fn komputer_dziala(&self, u: &Uklad) -> Result<bool, Blad> {
        crate::komputer::dziala(u)
    }

    fn komputer_do_startu(&self, u: &Uklad, env: &[(String, String)]) -> Result<bool, Blad> {
        crate::komputer::do_startu(u, env)
    }

    fn wektory_zdrowie(&self, app: &Path, stan: &Path) -> Result<bool, Blad> {
        crate::komputer::wektory_zdrowie(app, stan)
    }

    fn lokalny_przygotuj_usluge(&self, u: &Uklad) -> Result<nadzorca::PrzygotowanieLamy, Blad> {
        let mut swiat = jarvo_local_ai::swiat_procesu(u);
        let mut przerwanie = || Ok::<(), lokalny_instalator::BladL>(());
        let dane =
            lokalny_instalator::przygotuj_usluge(&mut swiat, u, &mut przerwanie).map_err(crate::blad_z_blad_l)?;
        let argv = match dane.get("argv") {
            Some(Value::Array(lista)) => lista
                .iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                })
                .collect(),
            _ => Vec::new(),
        };
        let katalog = dane.get("katalog").and_then(Value::as_str).unwrap_or("").to_owned();
        let silnik = dane
            .get("silnik")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("llama")
            .to_owned();
        let env = dane.get("env").map(crate::pary_z_value).unwrap_or_default();
        Ok(nadzorca::PrzygotowanieLamy {
            argv,
            katalog,
            silnik,
            env,
        })
    }

    fn lokalny_stan_uslugi(&self, u: &Uklad) -> Result<Value, Blad> {
        Ok(lokalny_instalator::wczytaj_stan_uslugi(u))
    }

    fn lokalny_migawka_logow(&self, u: &Uklad, log_plik: Option<&Path>) -> Result<Value, Blad> {
        let lista = lokalny_instalator::migawka_logow_serwera(u, log_plik);
        let mut mapa = Map::new();
        for (sciezka, offset) in lista {
            mapa.insert(sciezka.to_string_lossy().into_owned(), Value::from(offset));
        }
        Ok(Value::Object(mapa))
    }

    fn lokalny_usluga_gotowa(
        &self,
        adres: &str,
        logi_od: &Value,
        sprawdz_odpowiedz: bool,
        silnik: &str,
    ) -> Result<(bool, Option<String>), Blad> {
        let mut logi: Vec<(PathBuf, i64)> = Vec::new();
        if let Some(mapa) = logi_od.as_object() {
            for (k, v) in mapa {
                if let Some(offset) = v.as_i64() {
                    logi.push((PathBuf::from(k), offset));
                }
            }
        }
        // gotowość pyta tylko serwer pod `adres`, układ katalogów nie bierze udziału
        let mut swiat = jarvo_local_ai::swiat_procesu(&Uklad::z_pol(std::array::from_fn(|_| PathBuf::new())));
        let (ok, blad) = lokalny_instalator::usluga_nadzorcy_gotowa(
            &mut swiat,
            adres,
            if logi.is_empty() { None } else { Some(logi.as_slice()) },
            sprawdz_odpowiedz,
            lokalny_instalator::LIMIT_PROBY_ODPOWIEDZI_S,
            silnik,
        )
        .map_err(crate::blad_z_blad_l)?;
        Ok((ok, Some(blad)))
    }

    fn lokalny_obniz(&self, u: &Uklad, powod: &str) -> Result<Option<ZmianaLamy>, Blad> {
        let mut swiat = jarvo_local_ai::swiat_procesu(u);
        let mut przerwanie = || Ok::<(), lokalny_instalator::BladL>(());
        let wynik = lokalny_instalator::obniz_kandydata_w_stanie(
            &mut swiat,
            u,
            powod,
            false,
            None,
            None,
            lokalny_instalator::COOLDOWN_SAMONAPRAWY_S,
            &mut przerwanie,
        )
        .map_err(crate::blad_z_blad_l)?;
        let Some(zmiana) = wynik else {
            return Ok(None);
        };
        let kontekst = zmiana.get("kontekst").map(tekst_pythona).unwrap_or_default();
        let kv = zmiana.get("kv").map(tekst_pythona).unwrap_or_default();
        Ok(Some(ZmianaLamy { kontekst, kv }))
    }

    fn lokalny_pod_nadzorca(&self, u: &Uklad) -> Result<bool, Blad> {
        let mut swiat = jarvo_local_ai::swiat_procesu(u);
        lokalny_instalator::pod_nadzorca(&mut swiat, u).map_err(crate::blad_z_blad_l)
    }

    fn wiedza_archiwizuj_briefy(&self, u: &Uklad) -> Result<Vec<String>, Blad> {
        crate::briefy::synchronizuj(u)
    }

    fn wiedza_pora_kompilacji(&self, u: &Uklad) -> Result<bool, Blad> {
        crate::wiedza::pora_kompilacji(u)
    }

    fn wiedza_polecenie_kompilacji(
        &self,
        u: &Uklad,
        env: &[(String, String)],
    ) -> Result<WynikPoleceniaKompilacji, Blad> {
        crate::wiedza::polecenie_kompilacji(u, env)
    }

    fn wiedza_opis_kompilacji(&self, u: &Uklad, kod: i32) -> Result<String, Blad> {
        crate::wiedza::opis_kompilacji(u, kod)
    }

    fn wiedza_rutyny_czekaja(&self, u: &Uklad) -> Result<bool, Blad> {
        crate::wiedza::rutyny_czekaja(u)
    }

    fn wiedza_wlacz_po_mozgu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Option<Value>, Blad> {
        crate::wiedza::wlacz_po_mozgu(u, env)
    }

    fn sprzatanie_sprzataj(&self, dane: &Path) -> Result<Vec<(String, f64)>, Blad> {
        sprzataj_impl(dane)
    }

    fn znacznik_planowanego_stopu(&self, python: &Path, env: &[(String, String)], pidy: &[i64]) -> Result<(), Blad> {
        nadzorca::uruchom_znacznik_stopu(python, env, pidy)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use jarvo_logika_instalacji::nadzorca::BezPrzerwania;
    use jarvo_logika_instalacji::{lekki_profil, local_ai};
    use serde_json::json;
    use std::ffi::OsString;
    use std::fs;
    use std::io::{Read, Write};
    use std::sync::Arc;

    fn uklad(t: &Katalog) -> Uklad {
        let env = HashMap::from([("JARVO_ROOT".to_owned(), OsString::from(t.sciezka()))]);
        let u = jarvo_fundament::sciezki::uklad(&env).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        u
    }

    fn sasiedzi() -> Zaleznosci {
        Zaleznosci::nowy(Arc::new(BezPrzerwania))
    }

    /// Serwer modeli, który na każde pytanie odpowiada `tresc`.
    fn serwer(tresc: &str) -> String {
        serwer_http(format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tresc}",
            tresc.len()
        ))
    }

    fn serwer_http(odpowiedz: String) -> String {
        let gniazdo = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let adres = format!("http://{}/v1", gniazdo.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut klient in gniazdo.incoming().flatten() {
                let mut dane = [0u8; 4096];
                let _ = klient.read(&mut dane);
                let _ = klient.write_all(odpowiedz.as_bytes());
            }
        });
        adres
    }

    #[test]
    fn llama_jest_gotowa_gdy_serwer_podaje_modele() {
        let gotowa = |adres: &str| {
            sasiedzi()
                .lokalny_usluga_gotowa(adres, &json!({}), false, "llama")
                .unwrap()
                .0
        };
        assert!(gotowa(&serwer(
            r#"{"data": [{"id": "qwen", "meta": {"n_ctx": 4096}}]}"#
        )));
        assert!(!gotowa(&serwer(r#"{"data": []}"#)));
        assert!(!gotowa(&serwer("to nie JSON")));
        // okno modelu podane dziwnie nie odbiera gotowości, a lista, która nie jest listą, nie jest błędem
        for meta in ["\"x\"", "[1, 2]", "5"] {
            assert!(gotowa(&serwer(&format!(
                r#"{{"data": [{{"id": "qwen", "meta": {meta}}}]}}"#
            ))));
        }
        for data in ["5", "true", "\"x\"", "{\"id\": \"qwen\"}"] {
            assert!(!gotowa(&serwer(&format!(r#"{{"data": {data}}}"#))));
        }
        // nadzorca pyta własny serwer: przekierowanie i odpowiedź ponad 10 MB to nie on
        let inny = serwer(r#"{"data": [{"id": "qwen"}]}"#);
        assert!(!gotowa(&serwer_http(format!(
            "HTTP/1.1 302 Found\r\nLocation: {inny}/models\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ))));
        let odstepy = " ".repeat(10_000_000);
        assert!(!gotowa(&serwer(&format!(r#"{{"data": [{{"id": "qwen"}}]{odstepy}}}"#))));
        assert!(!gotowa("http://127.0.0.1:9/v1"));
    }

    #[test]
    fn samonaprawa_wpisuje_model_i_okno_profilom() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let profil = |n: &str| u.dane.join("profiles").join(n);
        for (nazwa, plik) in [("jarvo", "config.yaml"), ("bez-config", "SOUL.md")] {
            fs::create_dir_all(profil(nazwa)).unwrap();
            fs::write(profil(nazwa).join(plik), "model: {}\n").unwrap();
        }
        // katalog w miejscu config.yaml jest pomijany
        fs::create_dir_all(profil("katalog").join("config.yaml")).unwrap();
        let ust = json!({"wlaczony": true, "adres": "http://127.0.0.1:9/v1", "z_kluczem": true});
        fs::write(u.stan.join(local_ai::PLIK), ust.to_string()).unwrap();
        lokalny_instalator::zapisz_stan_uslugi(
            &u,
            &json!({"silnik": "mlx", "kontekst": 65536, "model_id": "qwen", "argv": ["python", "--kv-bits", "8"]}),
        )
        .unwrap();
        let zmiana = sasiedzi().lokalny_obniz(&u, "brak pamięci").unwrap().unwrap();
        assert_eq!((zmiana.kontekst.as_str(), zmiana.kv.as_str()), ("65536", "q4_0"));
        let mut oczekiwane = ust;
        oczekiwane["model"] = json!("qwen");
        assert_eq!(local_ai::ustawienie(&u), oczekiwane);
        assert_eq!(
            fs::read_to_string(profil("jarvo").join("config.yaml")).unwrap(),
            "model: {}\nfallback_providers:\n- provider: local-ai\n  model: qwen\nproviders:\n  local-ai:\n    \
             name: Local AI\n    base_url: http://127.0.0.1:9/v1\n    api_mode: chat_completions\n    \
             discover_models: true\n    enabled: true\n    key_env: LOCAL_AI_API_KEY\n    models:\n      qwen:\n        \
             context_length: 65536\n"
        );
        assert_eq!(
            fs::read_to_string(profil("bez-config").join("SOUL.md")).unwrap(),
            "model: {}\n"
        );
        let lekki = fs::read_to_string(profil(lekki_profil::PROFIL).join("config.yaml")).unwrap();
        for wiersz in [
            "  default: \"qwen\"\n",
            "    base_url: \"http://127.0.0.1:9/v1\"\n",
            "        context_length: 65536\n",
        ] {
            assert!(lekki.contains(wiersz), "{lekki}");
        }
    }
}
