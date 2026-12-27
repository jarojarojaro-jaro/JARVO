//! Lekki start `/jarvo`. Strona dashboardu Hermesa ładuje cały jego pakiet (1,4 MB skryptów, kroje z sieci, wtyczki),
//! pyta o listę wtyczek i dopiero wtedy pobiera Jarva. Aplikacja bierze z tego tylko Reacta, więc panel podaje na
//! `/jarvo` tę samą stronę Hermesa (token, motyw, skrypt powłoki) ze wstawką `dist/start.html` w miejscu jego skryptów
//! i stylów. Strona, której kształtu nie rozpoznajemy, zostaje bez zmian, a `?pelny=1` zawsze daje pełny dashboard
//! (tam prowadzi każda awaria lekkiego startu w przeglądarce).

use std::path::Path;
use std::sync::LazyLock;

use axum::http::{Method, Uri};
use regex::Regex;

const WSTAWKA: &str = "start.html";
const ZNACZNIK_REACTA: &str = "@@REACT@@";

static SKRYPT_HERMESA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[ \t]*<script type="module"[^>]* src="[^"]*/assets/index-[^"]+\.js"[^>]*></script>\n?"#)
        .expect("wzorzec skryptu Hermesa")
});
static REACT_HERMESA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<link rel="modulepreload"[^>]* href="([^"]*/assets/react-vendor-[\w-]+\.js)""#)
        .expect("wzorzec Reacta Hermesa")
});
/// Wstępne ładowanie modułów i arkusze Hermesa oraz jego kroje z Google Fonts.
static LINKI_HERMESA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"[ \t]*<link\s+(?:rel="modulepreload"|rel="stylesheet"|rel="preconnect")[^>]* href="(?:[^"]*/assets/|https://fonts\.)[^"]*"[^>]*>\n?"#,
    )
    .expect("wzorzec linków Hermesa")
});

/// Strona aplikacji bez prośby o pełny dashboard ani o osadzenie w ramce.
pub(crate) fn dotyczy(metoda: &Method, uri: &Uri) -> bool {
    *metoda == Method::GET
        && matches!(uri.path(), "/" | "/jarvo" | "/jarvo/")
        && !uri
            .query()
            .unwrap_or("")
            .split('&')
            .any(|p| p.starts_with("pelny=") || p.starts_with("jarvo-embed="))
}

/// Wstawka leży obok zasobów wtyczki; brak pliku (starsza budowa) = pełny dashboard.
pub(crate) fn wstawka(dist: &Path) -> Option<String> {
    if std::env::var_os("JARVO_PELNY_PANEL").is_some_and(|v| v == "1") {
        return None;
    }
    std::fs::read_to_string(dist.join(WSTAWKA)).ok()
}

/// Strona Hermesa ze wstawką zamiast jego pakietu. `None`: strona wygląda inaczej niż znamy albo wymaga logowania
/// Hermesa (wtedy zasoby idą inną trasą), więc zostaje pełny dashboard.
pub(crate) fn lekka(html: &str, wstawka: &str) -> Option<String> {
    if !html.contains("window.__HERMES_AUTH_REQUIRED__=false")
        || !html.contains("jarvo-powloka-js")
        || !wstawka.contains(ZNACZNIK_REACTA)
    {
        return None;
    }
    let react = REACT_HERMESA.captures(html)?.get(1)?.as_str();
    if SKRYPT_HERMESA.find_iter(html).count() != 1 {
        return None;
    }
    let wstawka = wstawka.replace(ZNACZNIK_REACTA, react);
    let bez_skryptu = SKRYPT_HERMESA.replace(html, "");
    let bez_linkow = LINKI_HERMESA.replace_all(&bez_skryptu, "");
    let koniec = bez_linkow.find("</head>")?;
    let mut wynik = String::with_capacity(bez_linkow.len() + wstawka.len());
    wynik.push_str(&bez_linkow[..koniec]);
    wynik.push_str(&wstawka);
    wynik.push_str(&bez_linkow[koniec..]);
    Some(wynik)
}

#[cfg(test)]
mod testy {
    use super::*;

    const HERMES: &str = concat!(
        "<!doctype html>\n<html lang=\"pl\">\n  <head>\n    <title>Jarvo</title>\n",
        "    <link rel=\"preconnect\" href=\"https://fonts.googleapis.com\" />\n",
        "    <link rel=\"preconnect\" href=\"https://fonts.gstatic.com\" crossorigin />\n",
        "    <link\n      rel=\"stylesheet\"\n      href=\"https://fonts.googleapis.com/css2?family=Oswald&amp;display=swap\"\n    />\n",
        "    <script type=\"module\" crossorigin src=\"/assets/index-CmnWkpMG-t024124.js\"></script>\n",
        "    <link rel=\"modulepreload\" crossorigin href=\"/assets/react-vendor-CZ3R6O0T.js\">\n",
        "    <link rel=\"modulepreload\" crossorigin href=\"/assets/i18n-CyvN8kO3-t024124.js\">\n",
        "    <link rel=\"stylesheet\" crossorigin href=\"/assets/index-bwjiCFDK.css\">\n",
        "  <style id=\"hermes-theme-bootstrap\">:root{--theme-base-size:14px}</style>",
        "<script>window.__HERMES_SESSION_TOKEN__=\"t\";window.__HERMES_AUTH_REQUIRED__=false;</script></head>\n",
        "  <body><script id=\"jarvo-powloka-js\">/**/</script><div id=\"root\"></div></body>\n</html>\n"
    );

    #[test]
    fn jarvo_nie_laduje_pakietu_hermesa_a_nieznana_strona_zostaje() {
        let nowa = lekka(HERMES, "<b>@@REACT@@</b><i>@@REACT@@</i>").unwrap();
        for ciezkie in [
            "/assets/index-",
            "/assets/i18n-",
            "fonts.googleapis",
            "fonts.gstatic",
            "@@",
        ] {
            assert!(!nowa.contains(ciezkie), "{ciezkie} w {nowa}");
        }
        // wstawka stoi za tokenem sesji i motywem, z których korzysta
        assert!(nowa.contains(
            "=false;</script><b>/assets/react-vendor-CZ3R6O0T.js</b><i>/assets/react-vendor-CZ3R6O0T.js</i></head>"
        ));
        assert!(nowa.contains("hermes-theme-bootstrap") && nowa.contains("<div id=\"root\">"));
        assert!(lekka(HERMES, "").is_none());
        for inna in [
            HERMES.replace("REQUIRED__=false", "REQUIRED__=true"),
            HERMES.replace("react-vendor", "react"),
            HERMES.replace("/assets/index-CmnWkpMG-t024124.js", "/assets/main.js"),
            HERMES.replace("jarvo-powloka-js", "inny"),
        ] {
            assert!(lekka(&inna, "@@REACT@@").is_none());
        }
    }

    #[tokio::test]
    async fn po_wgraniu_nowe_adresy_mimo_tego_samego_hermesa() {
        use axum::body::{Body, to_bytes};
        use axum::http::{HeaderMap, Request, StatusCode, header};
        use axum::response::{Html, IntoResponse};
        use axum::{Router, routing::get};
        use tower::ServiceExt;

        let gniazdo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = gniazdo.local_addr().unwrap().port();
        let hermes = Router::new().route(
            "/jarvo",
            get(|h: HeaderMap| async move {
                if h.contains_key(header::IF_NONE_MATCH) || h.contains_key(header::IF_MODIFIED_SINCE) {
                    return StatusCode::NOT_MODIFIED.into_response();
                }
                ([(header::ETAG, "\"hermes\"")], Html(HERMES)).into_response()
            }),
        );
        let serwer = tokio::spawn(async move { axum::serve(gniazdo, hermes).await.unwrap() });
        let kat = tempfile::tempdir().unwrap();
        let panel = crate::wejscie::router(Router::new(), port, 9119, "test".to_owned().into(), kat.path().into());
        for skrot in ["123456abcdef", "abcdef123456"] {
            let plik = format!("app-rdzen-{skrot}.js");
            std::fs::write(kat.path().join(WSTAWKA), format!("<!-- @@REACT@@ -->{plik}")).unwrap();
            let req = Request::get("/jarvo")
                .header(header::HOST, "127.0.0.1:9119")
                .header(header::IF_NONE_MATCH, "\"hermes\"")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap();
            let odp = panel.clone().oneshot(req).await.unwrap();
            assert_eq!(odp.status(), StatusCode::OK);
            assert_eq!(odp.headers()[header::CACHE_CONTROL], "no-store");
            assert!(!odp.headers().contains_key(header::ETAG));
            let dane = to_bytes(odp.into_body(), 8192).await.unwrap();
            let html = std::str::from_utf8(&dane).unwrap();
            assert!(html.contains(&plik) && html.matches("app-rdzen-").count() == 1);
        }
        serwer.abort();
    }

    #[test]
    fn pelny_dashboard_i_ramka_dostaja_strone_hermesa() {
        let d = |m: Method, u: &str| dotyczy(&m, &u.parse().unwrap());
        assert!(d(Method::GET, "/jarvo") && d(Method::GET, "/") && d(Method::GET, "/jarvo?profile=default"));
        for u in ["/jarvo?pelny=1", "/jarvo?jarvo-embed=1", "/sessions", "/jarvo/x"] {
            assert!(!d(Method::GET, u), "{u}");
        }
        assert!(!d(Method::POST, "/jarvo"));
    }
}
