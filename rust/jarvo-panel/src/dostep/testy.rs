//! Żadne pliki poświadczeń nie są czytane: sekret, klucze i ustawienia są syntetyczne w katalogu tymczasowym.

use super::*;
use axum::response::IntoResponse;
use serde_json::{Value, json};
use std::net::IpAddr;
use tower::ServiceExt;

const ADRES: &str = "192.0.2.9";
const NAZWA: &str = "host.example.test";
const PORT: u16 = 9119;
const SEKRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const KOD: &str = "JRV-ABCD-EFGH-JKMN";
const KOD2: &str = "JRV-PQRS-TVWX-YZ01";

#[derive(Debug)]
struct Zapis {
    host: String,
    origin: String,
    cookie: String,
    sec_fetch_site: String,
    klient: String,
    ma_proxy: bool,
}

async fn lokalny_handler(State(zapisy): State<Arc<Mutex<Vec<Zapis>>>>, req: Request) -> Response {
    let naglowek = |nazwa: &str| {
        req.headers()
            .get(nazwa)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
            .unwrap_or_default()
    };
    let klient = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_default();
    let ma_proxy = NAGLOWKI_POSREDNIKA
        .iter()
        .any(|nazwa| req.headers().contains_key(*nazwa));
    zablokuj(&zapisy).push(Zapis {
        host: naglowek("host"),
        origin: naglowek("origin"),
        cookie: naglowek("cookie"),
        sec_fetch_site: naglowek("sec-fetch-site"),
        klient,
        ma_proxy,
    });
    if jest_ws(&req) {
        // Po zmianie protokołu nie ma ciała HTTP ani nagłówka Content-Length.
        let mut odp = Response::new(Body::from_stream(futures_util::stream::empty::<
            Result<axum::body::Bytes, io::Error>,
        >()));
        *odp.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        return odp;
    }
    let tresc = b"{\"ok\":true}";
    let mut odp = Response::new(Body::from(tresc.to_vec()));
    *odp.status_mut() = StatusCode::OK;
    odp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    odp.headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from_static("11"));
    odp
}

struct BramaTest {
    _katalog: tempfile::TempDir,
    sc: Sciezki,
    zapisy: Arc<Mutex<Vec<Zapis>>>,
    app: Router,
}

fn brama_test(
    sekret: &str,
    klucze: &[(String, i64)],
    hosty: &[String],
    lokalny_autorytet: &str,
    https: &str,
) -> Option<BramaTest> {
    let katalog = tempfile::tempdir().ok()?;
    let sc = Sciezki::new(&katalog.path().join("jarvo"));
    let rodzic = sc.sekret.parent()?;
    fs::create_dir_all(rodzic).ok()?;
    fs::write(&sc.sekret, format!("{sekret}\n")).ok()?;
    fs::create_dir_all(&sc.klucze).ok()?;
    for (kod, wygasa) in klucze {
        fs::write(sc.klucze.join(skrot(kod)), format!("{{\"wygasa\":{wygasa}}}")).ok()?;
    }
    let zapisy = Arc::new(Mutex::new(Vec::new()));
    let lokalny = Router::new().fallback(lokalny_handler).with_state(zapisy.clone());
    let stan = Arc::new(BramkaStan {
        lokalny,
        klucz: Arc::new("klucz-sesji-testowy".to_owned()),
        hosty: hosty.iter().map(|h| h.to_lowercase()).collect(),
        https: https.to_owned(),
        lokalny_autorytet: lokalny_autorytet.to_owned(),
        sesje: Arc::new(Mutex::new(Sesje::new(&sc))),
        zle_klucze: Mutex::new(HashMap::new()),
        katalog_wtyczki: katalog.path().join("dashboard"),
        user_md: sc.user_md.clone(),
    });
    let app = Router::new().fallback(obsluz).with_state(stan.clone());
    Some(BramaTest {
        _katalog: katalog,
        sc,
        zapisy,
        app,
    })
}

fn nowy_stan(https: &str) -> BramaTest {
    let hosty = vec![ADRES.to_owned(), NAZWA.to_owned()];
    let lokalny = format!("127.0.0.1:{PORT}");
    brama_test(SEKRET, &[], &hosty, &lokalny, https).expect("stan testowy")
}

fn zapisz_sekret(sc: &Sciezki, sekret: &str) {
    let rodzic = sc.sekret.parent().expect("katalog konfiguracji");
    fs::create_dir_all(rodzic).expect("katalog konfiguracji");
    fs::write(&sc.sekret, format!("{sekret}\n")).expect("plik sekretu");
}

fn zapisz_klucz(sc: &Sciezki, kod: &str, wygasa: i64) {
    fs::create_dir_all(&sc.klucze).expect("katalog kluczy");
    fs::write(sc.klucze.join(skrot(kod)), format!("{{\"wygasa\":{wygasa}}}")).expect("plik klucza");
}

fn teraz_za(sekundy: i64) -> i64 {
    teraz_f64().trunc() as i64 + sekundy
}

fn nowa_sesja(sc: &Sciezki) -> Sesja {
    let mut sesje = Sesje::new(sc);
    sesje.nowa("wlasciciel").expect("sesja testowa")
}

async fn zapytaj(
    app: &Router,
    metoda: &str,
    uri: &str,
    naglowki: &[(&str, &str)],
    cialo: &[u8],
    klient: &str,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut budowniczy = Request::builder().method(metoda).uri(uri);
    for (nazwa, wartosc) in naglowki {
        budowniczy = budowniczy.header(
            HeaderName::from_bytes(nazwa.as_bytes()).expect("nazwa nagłówka"),
            HeaderValue::from_str(wartosc).expect("wartość nagłówka"),
        );
    }
    let mut req = budowniczy.body(Body::from(cialo.to_vec())).expect("żądanie testowe");
    let ip: IpAddr = klient.parse().expect("adres klienta");
    req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip, 51000)));
    let odp = app.clone().oneshot(req).await.expect("odpowiedź");
    let status = odp.status();
    let naglowki = odp.headers().clone();
    let cialo = to_bytes(odp.into_body(), usize::MAX)
        .await
        .expect("treść odpowiedzi")
        .to_vec();
    (status, naglowki, cialo)
}

fn wartosci_naglowka(naglowki: &HeaderMap, nazwa: &str) -> Vec<String> {
    naglowki
        .get_all(nazwa)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
        .collect()
}

fn max_age(ciastko: &str) -> i64 {
    ciastko
        .split(';')
        .find_map(|czesc| czesc.trim().strip_prefix("Max-Age=")?.parse().ok())
        .expect("Max-Age ciasteczka")
}

fn ciastko_wartosc<'a>(lista: &'a [String], nazwa: &str) -> &'a str {
    let prefiks = format!("{nazwa}=");
    let linia = lista
        .iter()
        .find(|v| v.starts_with(&prefiks))
        .expect("ciasteczko w odpowiedzi");
    linia[prefiks.len()..].split(';').next().unwrap_or("").trim()
}

// ----------------------------------------------------------------------------------------------- testy kontraktu

#[tokio::test]
async fn logowanie_sukces_ciastka_i_klucz_jednorazowy() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
    let cialo = json!({
        "provider": "jarvo",
        "username": "klucz",
        "password": KOD,
        "next": "/jarvo"
    })
    .to_string();
    let (status, naglowki, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        cialo.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"ok\": true, \"next\": \"/jarvo\"}"
    );
    assert_eq!(
        wartosci_naglowka(&naglowki, "content-type"),
        vec!["application/json; charset=utf-8"]
    );
    let ciasteczka = wartosci_naglowka(&naglowki, "set-cookie");
    assert_eq!(ciasteczka.len(), 3);
    let at_ciastko = ciasteczka
        .iter()
        .find(|v| v.starts_with(&format!("{CIASTKO_AT}=")))
        .expect("ciasteczko AT");
    let rt_ciastko = ciasteczka
        .iter()
        .find(|v| v.starts_with(&format!("{CIASTKO_RT}=")))
        .expect("ciasteczko RT");
    let dostawca = ciasteczka
        .iter()
        .find(|v| v.starts_with(&format!("{CIASTKO_DOSTAWCY}=")))
        .expect("ciasteczko dostawcy");
    for ciastko in &ciasteczka {
        assert!(ciastko.contains("HttpOnly"));
        assert!(ciastko.contains("Path=/"));
        assert!(ciastko.contains("SameSite=lax"));
    }
    let wiek_at = max_age(at_ciastko);
    assert!((CZAS_DOSTEPU - 5..=CZAS_DOSTEPU).contains(&wiek_at), "{wiek_at}");
    assert_eq!(max_age(rt_ciastko), CZAS_ODSWIEZENIA);
    assert_eq!(max_age(dostawca), CZAS_ODSWIEZENIA);
    let at = ciastko_wartosc(&ciasteczka, CIASTKO_AT);
    let rt = ciastko_wartosc(&ciasteczka, CIASTKO_RT);
    let mut sesje = Sesje::new(&stan.sc);
    assert!(sesje.sprawdz(at));
    assert!(!sesje.sprawdz(rt));
    assert!(sesje.odswiez(rt).is_some());
    assert!(!stan.sc.klucze.join(skrot(KOD)).exists());
    assert_eq!(fs::read_dir(&stan.sc.klucze).expect("katalog kluczy").count(), 0);
    assert!(zablokuj(&stan.zapisy).is_empty());

    let powtorka = json!({"password": KOD}).to_string();
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        powtorka.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"detail\": \"Invalid credentials\"}"
    );

    zapisz_klucz(&stan.sc, KOD2, teraz_za(3600));
    let cialo = json!({"password": KOD2.to_lowercase()}).to_string();
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        cialo.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"ok\": true, \"next\": \"/\"}"
    );

    zapisz_klucz(&stan.sc, "JRV-0000-0000-0000", 1);
    for haslo in ["JRV-0000-0000-0000", "haslo"] {
        let cialo = json!({"password": haslo}).to_string();
        let (status, _, tresc) = zapytaj(
            &stan.app,
            "POST",
            "/auth/password-login",
            &[("host", host.as_str())],
            cialo.as_bytes(),
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{haslo}");
        assert_eq!(
            String::from_utf8(tresc).expect("treść"),
            "{\"detail\": \"Invalid credentials\"}"
        );
    }

    for cel in ["https://zly.example/", "//zly.example", "/api/x", "/login", ""] {
        zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
        let cialo = json!({"password": KOD, "next": cel}).to_string();
        let (status, _, tresc) = zapytaj(
            &stan.app,
            "POST",
            "/auth/password-login",
            &[("host", host.as_str())],
            cialo.as_bytes(),
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cel}");
        assert_eq!(
            String::from_utf8(tresc).expect("treść"),
            "{\"ok\": true, \"next\": \"/\"}",
            "{cel}"
        );
    }
    zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
    let cialo = json!({"password": KOD, "next": "/jarvo?tab=czat"}).to_string();
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        cialo.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"ok\": true, \"next\": \"/jarvo?tab=czat\"}"
    );

    let (status, naglowki, tresc) = zapytaj(
        &stan.app,
        "GET",
        "/login",
        &[("host", host.as_str())],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        wartosci_naglowka(&naglowki, "content-type"),
        vec!["text/html; charset=utf-8"]
    );
    let html = String::from_utf8(tresc).expect("html");
    assert!(html.contains("data-provider=\"jarvo\""));
    assert!(html.contains("/auth/password-login"));
    assert!(html.contains("Klucz JRV-"));
    assert!(html.contains("apple-mobile-web-app-capable"));
    assert!(zablokuj(&stan.zapisy).is_empty());
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "GET",
        "/auth/password-login",
        &[("host", host.as_str())],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"detail\": \"Method Not Allowed\"}"
    );
}

#[tokio::test]
async fn sesja_dostep_odswiezenie_ciastka_i_wylogowanie() {
    let stan = nowy_stan("");
    let sesja = nowa_sesja(&stan.sc);
    let mut sesje = Sesje::new(&stan.sc);
    assert!(sesje.sprawdz(&sesja.at));
    assert!(!sesje.sprawdz(&sesja.rt));
    assert!(sesje.odswiez(&sesja.at).is_none());
    let nowa = sesje.odswiez(&sesja.rt).expect("odświeżenie");
    assert!(sesje.sprawdz(&nowa.at));
    let mut znaki: Vec<char> = sesja.at.chars().collect();
    znaki[5] = if znaki[5] == 'A' { 'B' } else { 'A' };
    let zmieniony: String = znaki.into_iter().collect();
    assert!(!sesje.sprawdz(&zmieniony));

    let host = format!("{ADRES}:{PORT}");
    let cookie = format!("__Host-{CIASTKO_RT}={}", sesja.rt);
    let (status, naglowki, _) = zapytaj(
        &stan.app,
        "GET",
        "/jarvo",
        &[("host", host.as_str()), ("cookie", cookie.as_str())],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ciasteczka = wartosci_naglowka(&naglowki, "set-cookie");
    assert_eq!(ciasteczka.len(), 3);
    for ciastko in &ciasteczka {
        assert!(ciastko.contains("HttpOnly"));
        assert!(ciastko.contains("Path=/"));
        assert!(ciastko.contains("SameSite=lax"));
    }
    let at = ciastko_wartosc(&ciasteczka, CIASTKO_AT);
    let rt = ciastko_wartosc(&ciasteczka, CIASTKO_RT);
    let mut sesje2 = Sesje::new(&stan.sc);
    assert!(sesje2.sprawdz(at));
    assert!(sesje2.odswiez(rt).is_some());
    let rt_ciastko = ciasteczka
        .iter()
        .find(|v| v.starts_with(&format!("{CIASTKO_RT}=")))
        .expect("ciasteczko RT");
    assert_eq!(max_age(rt_ciastko), CZAS_ODSWIEZENIA);
    {
        let zapisy = zablokuj(&stan.zapisy);
        assert_eq!(zapisy.len(), 1);
        assert_eq!(zapisy[0].host, format!("127.0.0.1:{PORT}"));
    }

    for metoda in ["GET", "POST"] {
        let (status, naglowki, tresc) = zapytaj(
            &stan.app,
            metoda,
            "/auth/logout",
            &[("host", host.as_str()), ("cookie", cookie.as_str())],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::FOUND, "{metoda}");
        assert!(tresc.is_empty());
        assert_eq!(wartosci_naglowka(&naglowki, "location"), vec!["/login"]);
        let skasowane = wartosci_naglowka(&naglowki, "set-cookie");
        assert_eq!(skasowane.len(), 9);
        for v in &skasowane {
            assert!(v.contains("Max-Age=0"), "{v}");
            if v.starts_with("__Host-") || v.starts_with("__Secure-") {
                assert!(v.ends_with("; Secure"), "{v}");
            } else {
                assert!(!v.contains("Secure"), "{v}");
            }
        }
    }

    fs::remove_file(&stan.sc.sekret).expect("usuń syntetyczny sekret");
    let nowy_sekret = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210ab";
    zapisz_sekret(&stan.sc, nowy_sekret);
    assert!(!sesje.sprawdz(&sesja.at));
    assert!(sesje.odswiez(&sesja.rt).is_none());
    assert!(!sesje.sprawdz(at));
}

#[tokio::test]
async fn host_origin_i_uprawnienia_bez_sesji() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    for zly in [
        "evil.example:9119",
        "127.0.0.1:9119",
        "localhost:9119",
        "192.0.2.9.evil.example",
        "http://192.0.2.9",
        "192.0.2.9:x",
        "",
    ] {
        let naglowki: Vec<(&str, &str)> = if zly.is_empty() {
            Vec::new()
        } else {
            vec![("host", zly)]
        };
        let (status, _, tresc) = zapytaj(&stan.app, "GET", "/api/sessions", &naglowki, b"", "192.0.2.10").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{zly}");
        let tekst = String::from_utf8(tresc).expect("treść");
        assert!(tekst.contains("Invalid Host header"), "{zly}: {tekst}");
        let mut naglowki_ws = naglowki;
        naglowki_ws.push(("upgrade", "websocket"));
        let (status, _, tresc) = zapytaj(&stan.app, "GET", "/api/ws", &naglowki_ws, b"", "192.0.2.10").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{zly}");
        assert!(tresc.is_empty());
    }
    assert!(zablokuj(&stan.zapisy).is_empty());

    for dobry in [
        format!("{ADRES}:{PORT}"),
        ADRES.to_owned(),
        format!("{NAZWA}:{PORT}"),
        NAZWA.to_uppercase(),
    ] {
        let (status, naglowki, tresc) = zapytaj(
            &stan.app,
            "GET",
            "/api/sessions",
            &[("host", dobry.as_str())],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{dobry}");
        assert_eq!(naglowki["cache-control"], "no-store");
        let odp: Value = serde_json::from_slice(&tresc).expect("JSON 401");
        assert_eq!(odp["error"], "unauthenticated");
        assert_eq!(odp["detail"], "Unauthorized");
        assert_eq!(odp["login_url"], "/login");
        assert_eq!(odp["jarvo"], "panel-siec");
        let (status, naglowki, _) = zapytaj(
            &stan.app,
            "GET",
            "/jarvo?tab=czat",
            &[("host", dobry.as_str())],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::FOUND);
        assert_eq!(
            wartosci_naglowka(&naglowki, "location"),
            vec!["/login?next=%2Fjarvo%3Ftab%3Dczat"]
        );
        let (status, naglowki, _) =
            zapytaj(&stan.app, "GET", "/", &[("host", dobry.as_str())], b"", "192.0.2.10").await;
        assert_eq!(status, StatusCode::FOUND);
        assert_eq!(wartosci_naglowka(&naglowki, "location"), vec!["/login?next=%2F"]);
        let (status, _, _) = zapytaj(
            &stan.app,
            "POST",
            "/api/plugins/jarvo-hq/rozmowy",
            &[("host", dobry.as_str())],
            b"{}",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _, _) = zapytaj(
            &stan.app,
            "GET",
            "/api/ws",
            &[("host", dobry.as_str()), ("upgrade", "websocket")],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let podrobka = format!("{CIASTKO_AT}=podrobka");
        let (status, _, _) = zapytaj(
            &stan.app,
            "GET",
            "/api/x",
            &[("host", dobry.as_str()), ("cookie", podrobka.as_str())],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert!(zablokuj(&stan.zapisy).is_empty());

    let sesja = nowa_sesja(&stan.sc);
    let cookie = format!("{CIASTKO_AT}={}", sesja.at);
    for zly in [
        "http://evil.example",
        "http://192.0.2.9.evil.example",
        "http://127.0.0.1:9119",
        "null",
    ] {
        let (status, _, _) = zapytaj(
            &stan.app,
            "POST",
            "/api/x",
            &[("host", host.as_str()), ("cookie", cookie.as_str()), ("origin", zly)],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{zly}");
    }
    let (status, _, _) = zapytaj(
        &stan.app,
        "GET",
        "/login",
        &[("host", host.as_str()), ("origin", "http://evil.example")],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(zablokuj(&stan.zapisy).is_empty());

    let origin = format!("http://{ADRES}:{PORT}");
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/api/sessions",
        &[
            ("host", host.as_str()),
            ("cookie", cookie.as_str()),
            ("origin", origin.as_str()),
            ("x-forwarded-for", "127.0.0.1"),
            ("forwarded", "for=127.0.0.1"),
            ("x-forwarded-host", "localhost"),
            ("sec-fetch-site", "same-origin"),
        ],
        b"{}",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tresc, b"{\"ok\":true}".to_vec());
    {
        let zapisy = zablokuj(&stan.zapisy);
        assert_eq!(zapisy.len(), 1);
        assert_eq!(zapisy[0].host, format!("127.0.0.1:{PORT}"));
        assert_eq!(zapisy[0].origin, format!("http://127.0.0.1:{PORT}"));
        assert!(!zapisy[0].ma_proxy);
        assert_eq!(zapisy[0].cookie, cookie);
        assert_eq!(zapisy[0].sec_fetch_site, "same-origin");
        assert_eq!(zapisy[0].klient, "192.0.2.10");
    }
}

#[tokio::test]
async fn limit_zlych_prob_na_adres() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        b"{",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"detail\": \"Oczekiwany JSON z polem password\"}"
    );

    zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
    let dobre = json!({"password": KOD}).to_string();
    let (status, _, _) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        dobre.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        dobre.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let zle = json!({"password": "JRV-0000-0000-0000"}).to_string();
    for _ in 0..9 {
        let (status, _, _) = zapytaj(
            &stan.app,
            "POST",
            "/auth/password-login",
            &[("host", host.as_str())],
            zle.as_bytes(),
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    zapisz_klucz(&stan.sc, KOD2, teraz_za(3600));
    let dobre2 = json!({"password": KOD2}).to_string();
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        dobre2.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"detail\": \"Za dużo prób logowania. Odczekaj chwilę.\"}"
    );
    assert!(stan.sc.klucze.join(skrot(KOD2)).exists());
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        dobre2.as_bytes(),
        "192.0.2.11",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"ok\": true, \"next\": \"/\"}"
    );
    let (status, _, _) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        dobre2.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(zablokuj(&stan.zapisy).is_empty());
}

#[tokio::test]
async fn websocket_sesja_odmowa_i_przekazanie() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "GET",
        "/api/ws",
        &[("host", host.as_str()), ("upgrade", "websocket")],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(tresc.is_empty());
    assert!(zablokuj(&stan.zapisy).is_empty());

    let sesja = nowa_sesja(&stan.sc);
    let cookie_at = format!("{CIASTKO_AT}={}", sesja.at);
    let cookie_rt = format!("__Host-{CIASTKO_RT}={}", sesja.rt);
    let origin = format!("http://{NAZWA}:{PORT}");
    let (status, _, _) = zapytaj(
        &stan.app,
        "GET",
        "/api/ws",
        &[
            ("host", host.as_str()),
            ("upgrade", "websocket"),
            ("cookie", cookie_at.as_str()),
            ("origin", "http://evil.example"),
        ],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = zapytaj(
        &stan.app,
        "GET",
        "/api/ws",
        &[
            ("host", "evil.example:9119"),
            ("upgrade", "websocket"),
            ("cookie", cookie_at.as_str()),
        ],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(zablokuj(&stan.zapisy).is_empty());

    let (status, naglowki, tresc) = zapytaj(
        &stan.app,
        "GET",
        "/api/ws",
        &[
            ("host", host.as_str()),
            ("upgrade", "websocket"),
            ("cookie", cookie_rt.as_str()),
            ("origin", origin.as_str()),
        ],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
    assert!(tresc.is_empty());
    assert!(wartosci_naglowka(&naglowki, "set-cookie").is_empty());
    {
        let zapisy = zablokuj(&stan.zapisy);
        assert_eq!(zapisy.len(), 1);
        assert_eq!(zapisy[0].host, format!("127.0.0.1:{PORT}"));
        assert_eq!(zapisy[0].origin, format!("http://127.0.0.1:{PORT}"));
        assert_eq!(zapisy[0].cookie, cookie_rt);
    }
    let (status, _, _) = zapytaj(
        &stan.app,
        "GET",
        "/api/ws",
        &[
            ("host", host.as_str()),
            ("upgrade", "websocket"),
            ("cookie", cookie_at.as_str()),
        ],
        b"",
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(zablokuj(&stan.zapisy).len(), 2);
}

#[tokio::test]
async fn bez_sekretu_klucz_nie_jest_zuzywany() {
    let stan = nowy_stan("");
    zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
    fs::remove_file(&stan.sc.sekret).expect("usuń syntetyczny sekret");
    let host = format!("{ADRES}:{PORT}");
    let cialo = json!({"password": KOD}).to_string();
    let (status, _, tresc) = zapytaj(
        &stan.app,
        "POST",
        "/auth/password-login",
        &[("host", host.as_str())],
        cialo.as_bytes(),
        "192.0.2.10",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        String::from_utf8(tresc).expect("treść"),
        "{\"detail\": \"Invalid credentials\"}"
    );
    assert!(stan.sc.klucze.join(skrot(KOD)).exists());
    assert!(zablokuj(&stan.zapisy).is_empty());
}

#[test]
fn adresy_brzegowe_bramy() {
    assert_eq!(nazwa_hosta("[2001:db8::9]:9119"), "2001:db8::9");
    assert!(publiczna("/assets/app.js"));
    assert_eq!(
        rozbij_next("/jarvo?tab=czat#x"),
        ("/jarvo".to_owned(), "tab=czat".to_owned())
    );
}

/// Przez Tailscale panel twierdził „bez logowania” i chował „Wyloguj”: strona zza bramki ma flagę przed startem JS.
#[tokio::test]
async fn strona_zza_bramki_wie_ze_ma_logowanie() {
    let strona = concat!(
        "<html><head><script>window.__HERMES_SESSION_TOKEN__=\"t\";window.__HERMES_BASE_PATH__=\"\";",
        "window.__HERMES_AUTH_REQUIRED__=false;</script><script id=\"jarvo-bezpiecznik\"></script></head></html>"
    );
    let html = |tresc: &str| ([(header::CONTENT_TYPE, "text/html")], tresc.to_owned()).into_response();
    let odp = html_aplikacji(html(strona), "t").await;
    let dlugosc = odp.headers()[header::CONTENT_LENGTH].to_str().unwrap().to_owned();
    let dane = to_bytes(odp.into_body(), 8192).await.unwrap();
    let wynik = std::str::from_utf8(&dane).unwrap();
    assert_eq!(dlugosc, dane.len().to_string());
    assert_eq!(wynik.matches("window.__JARVO_SIEC__=true;").count(), 1);
    assert!(wynik.find("__JARVO_SIEC__") < wynik.find("jarvo-bezpiecznik"));
    assert!(wynik.contains("window.__HERMES_AUTH_REQUIRED__=false"));
    // zwykły plik HTML (podgląd) zostaje bez flagi
    let plik = to_bytes(html_aplikacji(html("<p>raport</p>"), "t").await.into_body(), 8192).await;
    assert_eq!(plik.unwrap().as_ref(), b"<p>raport</p>");
}

#[tokio::test]
async fn strona_logowania_wie_czy_to_nowa_osoba() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    let strona = || async {
        let (status, _, tresc) = zapytaj(
            &stan.app,
            "GET",
            "/login",
            &[("host", host.as_str())],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        String::from_utf8(tresc).unwrap()
    };
    assert!(strona().await.contains("<html data-jezyk=\"nowy\""));
    fs::create_dir_all(stan.sc.user_md.parent().unwrap()).unwrap();
    fs::write(&stan.sc.user_md, "- Imię / jak się zwracać: Ola\n- Język: polski\n").unwrap();
    assert!(
        !strona().await.contains("data-jezyk"),
        "kto ma panel, widzi logowanie jak dotąd"
    );
}

/// Safari otwarte z ikony panelu nie ma ciasteczka: do jednego pliku wpuszcza je bilet, do reszty nic.
#[tokio::test]
async fn bilet_przechodzi_brame_bez_ciasteczka() {
    let stan = nowy_stan("");
    let bilet = crate::pliki::wydaj_bilet("/x/film.mp4", None, teraz_za(0)).expect("bilet");
    let trasa = "/api/plugins/jarvo-hq";
    for (uri, oczekiwany) in [
        (format!("{trasa}/file?bilet={bilet}&download=1"), true),
        (format!("{trasa}/file?bilet=zmyslony"), false),
        (format!("{trasa}/file?path=/x/film.mp4"), false),
        (format!("{trasa}/rozmowy?bilet={bilet}"), false),
    ] {
        let (status, _, _) = zapytaj(&stan.app, "GET", &uri, &[("host", ADRES)], b"", "100.64.0.9").await;
        assert_eq!(status != StatusCode::UNAUTHORIZED, oczekiwany, "{uri}");
    }
}

/// Przeglądarka czyta `\` jak `/`, więc `/\zly.example` to obca strona.
#[tokio::test]
async fn po_zalogowaniu_zostaje_sie_w_panelu() {
    let stan = nowy_stan("");
    let host = format!("{ADRES}:{PORT}");
    let naglowki = [("host", host.as_str())];
    for next in ["/\\zly.example", "/\\/zly.example", "/x\\y", "/\u{b}/zly.example"] {
        zapisz_klucz(&stan.sc, KOD, teraz_za(3600));
        let cialo = json!({"provider": "jarvo", "username": "klucz", "password": KOD, "next": next}).to_string();
        let (status, _, tresc) = zapytaj(
            &stan.app,
            "POST",
            "/auth/password-login",
            &naglowki,
            cialo.as_bytes(),
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let odp: Value = serde_json::from_slice(&tresc).expect("JSON");
        assert_eq!(odp["next"], "/", "{next:?}");
    }
    let (_, naglowki, _) = zapytaj(&stan.app, "GET", "/%5Czly.example", &naglowki, b"", "192.0.2.10").await;
    assert_eq!(wartosci_naglowka(&naglowki, "location"), vec!["/login"]);
}

#[tokio::test]
async fn przejscie_na_https_zachowuje_kazdy_adres() {
    let stan = nowy_stan("panel.example.test");
    let host = format!("{ADRES}:{PORT}");
    for (uri, cel) in [
        ("/jarvo?tab=czat", "/jarvo?tab=czat"),
        (
            "/za%C5%BC%C3%B3%C5%82%C4%87?q=%C5%82",
            "/za%C5%BC%C3%B3%C5%82%C4%87?q=%C5%82",
        ),
        ("/zażółć?q=ł", "/za%C5%BC%C3%B3%C5%82%C4%87?q=%C5%82"),
        ("/a%3Fb%23c", "/a%3Fb%23c"),
    ] {
        let (status, naglowki, _) = zapytaj(
            &stan.app,
            "GET",
            uri,
            &[("host", host.as_str()), ("accept", "text/html")],
            b"",
            "192.0.2.10",
        )
        .await;
        assert_eq!(status, StatusCode::FOUND, "{uri}");
        assert_eq!(
            wartosci_naglowka(&naglowki, "location"),
            vec![format!("https://panel.example.test{cel}")]
        );
    }
}
