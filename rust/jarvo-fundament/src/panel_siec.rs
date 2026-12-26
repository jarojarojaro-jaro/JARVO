//! Ustawienia dostępu do panelu z sieci (`<jarvo>/konfig/panel-siec.json`): te same zasady w bramce panelu,
//! w `GET /app` i w `jarvo panel`.

use std::net::IpAddr;

use serde_json::{Map, Value};

use crate::json::{prawdziwa, tekst_pythona};
use crate::system;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ustawienia {
    pub wlaczony: bool,
    pub adres: String,
    pub nazwa: String,
    pub https: bool,
}

impl Ustawienia {
    /// Bez poprawnego adresu dostęp jest wyłączony, a bez poprawnej nazwy nie ma HTTPS.
    pub fn z_mapy(d: &Map<String, Value>) -> Self {
        let tekst = |pole: &str| {
            let v = d
                .get(pole)
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            system::py_strip(&v).to_owned()
        };
        let prawda = |pole: &str| matches!(d.get(pole), Some(Value::Bool(true)));
        let adres = tekst("adres");
        let mut nazwa = tekst("nazwa").to_lowercase().trim_end_matches('.').to_owned();
        if !nazwa_poprawna(&nazwa) {
            nazwa.clear();
        }
        Ustawienia {
            wlaczony: prawda("wlaczony") && adres_poprawny(&adres),
            https: prawda("https") && !nazwa.is_empty(),
            adres,
            nazwa,
        }
    }
}

/// Konkretny adres IP (IPv6 także ze strefą `%eth0`): nie wieloznaczny, nie pętla i nie multicast.
pub fn adres_poprawny(adres: &str) -> bool {
    let adres = system::py_strip(adres);
    let ip = match adres.split_once('%') {
        Some((ip, strefa)) if !strefa.is_empty() && !strefa.contains('%') => ip.parse().ok().map(IpAddr::V6),
        Some(_) => None,
        None => adres.parse().ok(),
    };
    ip.is_some_and(|ip| !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast()))
}

/// Nazwa hosta z małych liter, cyfr i myślników: etykiety po najwyżej 63 znaki, razem najwyżej 253.
pub fn nazwa_poprawna(nazwa: &str) -> bool {
    let znak = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    nazwa.len() <= 253
        && nazwa.split('.').all(|etykieta| {
            let b = etykieta.as_bytes();
            b.len() <= 63 && b.first().is_some_and(znak) && b.iter().all(|b| znak(b) || *b == b'-')
        })
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn adresy_i_nazwy_dostepu_z_sieci() {
        for dobry in [" 192.0.2.9 ", "100.64.1.2", "fd7a:115c:a1e0::1", "fe80::1%eth0"] {
            assert!(adres_poprawny(dobry), "{dobry}");
        }
        for zly in [
            "",
            "0.0.0.0",
            "127.0.0.1",
            "::1",
            "::",
            "224.0.0.1",
            "192.0.2.9%eth0",
            "fe80::1%",
            "fe80::1%a%b",
            "dom",
        ] {
            assert!(!adres_poprawny(zly), "{zly}");
        }
        let dluga = "a".repeat(63);
        for dobra in ["dom", "a-b.c1.ts.net", "a-", dluga.as_str()] {
            assert!(nazwa_poprawna(dobra), "{dobra}");
        }
        let za_dluga = format!("{dluga}a");
        let za_dlugie = [dluga.as_str(); 4].join(".");
        for zla in [
            "",
            ".",
            "a..b",
            "-a",
            "Dom",
            "żółw",
            "a_b",
            za_dluga.as_str(),
            za_dlugie.as_str(),
        ] {
            assert!(!nazwa_poprawna(zla), "{zla}");
        }
    }

    #[test]
    fn bez_adresu_nie_ma_dostepu_a_bez_nazwy_https() {
        let z = |v: Value| Ustawienia::z_mapy(v.as_object().unwrap());
        assert_eq!(
            z(serde_json::json!({"wlaczony": true, "adres": " 100.64.1.2 ", "nazwa": "Dom.TS.net.", "https": true})),
            Ustawienia {
                wlaczony: true,
                adres: "100.64.1.2".to_owned(),
                nazwa: "dom.ts.net".to_owned(),
                https: true
            }
        );
        let zle = z(serde_json::json!({"wlaczony": true, "adres": "127.0.0.1", "nazwa": "zła nazwa", "https": true}));
        assert_eq!((zle.wlaczony, zle.nazwa.as_str(), zle.https), (false, "", false));
        assert!(!z(serde_json::json!({"wlaczony": 1, "adres": "100.64.1.2"})).wlaczony);
    }
}
