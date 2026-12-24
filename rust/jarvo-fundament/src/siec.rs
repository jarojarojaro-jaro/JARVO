use crate::wspolne::{UstawieniaProxy, dostawca_ring, host_z_adresu, proxy_bypass, proxy_z_otoczenia};
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::{Blad, Rodzaj};

fn proxy_dla_adresu(url: &str, ustawienia: &UstawieniaProxy) -> Option<String> {
    if let Some(host) = host_z_adresu(url)
        && proxy_bypass(host, ustawienia.no.as_deref())
    {
        return None;
    }
    let scheme = url.split_once(':').map_or("", |(s, _)| s).to_ascii_lowercase();
    let wlasny = match scheme.as_str() {
        "https" => ustawienia.https.as_ref(),
        "http" => ustawienia.http.as_ref(),
        _ => None,
    };
    wlasny.or(ustawienia.all.as_ref()).cloned()
}

/// Certyfikaty z magazynu systemu (firmowe pośredniki) i wbudowana lista jako uzupełnienie.
fn konfiguracja_tls() -> Result<Arc<rustls::ClientConfig>, Blad> {
    let mut korzenie = rustls::RootCertStore::empty();
    let wynik = rustls_native_certs::load_native_certs();
    let _ = korzenie.add_parsable_certificates(wynik.certs);
    korzenie.roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let budowniczy = rustls::ClientConfig::builder_with_provider(dostawca_ring().into())
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .map_err(|e| Blad::komunikat(Rodzaj::Pobieranie, format!("nie udało się ustawić TLS: {e}")))?;
    Ok(Arc::new(
        budowniczy.with_root_certificates(korzenie).with_no_client_auth(),
    ))
}

fn publiczny(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, _, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || a == 100 && (64..128).contains(&b)
                || a == 198 && matches!(b, 18 | 19)
                || a == 192 && b == 0)
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a) && a != 0x2002 && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

fn rozwiaz(adres: &str, lokalny: bool) -> io::Result<Vec<SocketAddr>> {
    let adresy: Vec<_> = adres.to_socket_addrs()?.collect();
    if adresy.is_empty()
        || adresy.iter().any(|a| {
            if lokalny {
                !a.ip().is_loopback()
            } else {
                !publiczny(a.ip())
            }
        })
    {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "niedozwolony adres docelowy",
        ))
    } else {
        Ok(adresy)
    }
}

/// HTTP tylko dla jawnie podanego lokalnego serwera instalatora, nigdy z przekierowania HTTPS.
fn dozwolony(url: &Url, lokalny: bool) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if lokalny {
        return url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    }
    url.scheme() == "https"
        && match url.host() {
            Some(url::Host::Ipv4(v)) => publiczny(v.into()),
            Some(url::Host::Ipv6(v)) => publiczny(v.into()),
            Some(url::Host::Domain(d)) => d.trim_end_matches('.') != "localhost",
            None => false,
        }
}

fn odmowa() -> String {
    "niedozwolony adres docelowy".to_owned()
}

#[derive(Debug)]
pub struct Klient {
    tls: Arc<rustls::ClientConfig>,
    proxy: UstawieniaProxy,
    lokalny_instalator: bool,
    limit: Duration,
}

#[derive(Debug)]
pub enum BladHttp {
    Status(u16),
    Transport(String),
}

impl Klient {
    pub fn nowy() -> Result<Self, Blad> {
        Self::z_limitem(Duration::from_secs(60))
    }

    pub fn z_limitem(limit: Duration) -> Result<Self, Blad> {
        Ok(Self {
            tls: konfiguracja_tls()?,
            limit,
            lokalny_instalator: false,
            proxy: proxy_z_otoczenia(),
        })
    }

    pub fn instalator() -> Result<Self, Blad> {
        Self::instalator_z_limitem(Duration::from_secs(60))
    }

    pub fn instalator_z_limitem(limit: Duration) -> Result<Self, Blad> {
        Ok(Self {
            lokalny_instalator: true,
            ..Self::z_limitem(limit)?
        })
    }

    fn lokalny(&self, url: &Url) -> bool {
        self.lokalny_instalator
            && url.scheme() == "http"
            && url.port().is_some()
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
    }

    /// Połączenie z dozwolonym adresem (HTTPS poza siecią lokalną) przez pośrednika z otoczenia, bez przekierowań.
    /// Kolejne żądania tego samego agenta używają otwartego połączenia.
    pub fn agent(&self, url: &Url) -> Result<ureq::Agent, String> {
        let lokalny = self.lokalny(url);
        if !dozwolony(url, lokalny) {
            return Err(odmowa());
        }
        let mut agent = ureq::AgentBuilder::new()
            .timeout_connect(self.limit)
            .timeout_read(self.limit)
            .timeout_write(self.limit)
            .redirects(0)
            .tls_config(self.tls.clone());
        if !lokalny && let Some(proxy) = proxy_dla_adresu(url.as_str(), &self.proxy) {
            // Zaufany pośrednik z otoczenia ma własny DNS. Sprawdź również lokalny widok celu CONNECT.
            let host = url.host_str().ok_or_else(odmowa)?;
            rozwiaz(&format!("{host}:{}", url.port().unwrap_or(443)), false).map_err(|_| odmowa())?;
            agent = agent.proxy(ureq::Proxy::new(proxy).map_err(|e| e.to_string())?);
        } else {
            // ureq łączy się z dokładnie tymi adresami, bez drugiego zapytania DNS.
            agent = agent.resolver(move |adres: &str| rozwiaz(adres, lokalny));
        }
        Ok(agent.build())
    }

    pub fn pobierz(
        &self,
        adres: &str,
        agent_id: &str,
        naglowki: &[(String, String)],
        od: u64,
    ) -> Result<ureq::Response, BladHttp> {
        let odp = self.odpowiedz(adres, agent_id, naglowki, od);
        let odp = odp.map_err(BladHttp::Transport)?;
        if odp.status() >= 400 {
            return Err(BladHttp::Status(odp.status()));
        }
        Ok(odp)
    }

    /// Również przy błędzie HTTP zwraca odpowiedź, żeby klient mógł pokazać opis serwera.
    pub fn odpowiedz(
        &self,
        adres: &str,
        agent_id: &str,
        naglowki: &[(String, String)],
        od: u64,
    ) -> Result<ureq::Response, String> {
        let mut url = Url::parse(adres).map_err(|_| odmowa())?;
        let lokalny = self.lokalny(&url);
        let poczatek = url.origin();
        for _ in 0..=10 {
            if self.lokalny(&url) != lokalny || lokalny && url.origin() != poczatek {
                return Err(odmowa());
            }
            let mut req = self.agent(&url)?.get(url.as_str()).set("User-Agent", agent_id);
            for (k, v) in naglowki {
                if url.origin() == poczatek || k.eq_ignore_ascii_case("user-agent") {
                    req = req.set(k, v);
                }
            }
            if od != 0 {
                req = req.set("Range", &format!("bytes={od}-"));
            }
            let odp = match req.call() {
                Ok(odp) | Err(ureq::Error::Status(_, odp)) => odp,
                Err(e) => return Err(e.to_string()),
            };
            if !matches!(odp.status(), 301 | 302 | 303 | 307 | 308) {
                return Ok(odp);
            }
            url = url
                .join(odp.header("Location").ok_or_else(odmowa)?)
                .map_err(|_| odmowa())?;
        }
        Err("za wiele przekierowań".to_owned())
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::wspolne::proxy_z_listy;

    #[test]
    fn proxy_z_zmiennych_i_no_proxy() {
        let ustaw =
            |pary: &[(&str, &str)], cgi| proxy_z_listy(pary.iter().map(|(k, v)| (k.to_string(), v.to_string())), cgi);
        let u = ustaw(
            &[
                ("HTTP_PROXY", "http://gorny:1"),
                ("http_proxy", "http://maly:2"),
                ("HTTPS_PROXY", "http://https:3"),
                ("ALL_PROXY", "http://all:4"),
                ("NO_PROXY", "localhost, .example.com, 127.0.0.1:8080"),
            ],
            false,
        );
        assert_eq!(
            proxy_dla_adresu("http://x.test/a", &u).as_deref(),
            Some("http://maly:2")
        );
        assert_eq!(
            proxy_dla_adresu("https://x.test/a", &u).as_deref(),
            Some("http://https:3")
        );
        for url in [
            "http://localhost/a",
            "https://sub.example.com/a",
            "http://127.0.0.1:8080/a",
        ] {
            assert!(proxy_dla_adresu(url, &u).is_none());
        }
        assert!(proxy_dla_adresu("http://127.0.0.1:9999/a", &u).is_some());
        let wszystkie = ustaw(&[("ALL_PROXY", "http://all:4")], false);
        for url in ["http://x.test/", "https://x.test/"] {
            assert_eq!(proxy_dla_adresu(url, &wszystkie).as_deref(), Some("http://all:4"));
        }
        let cgi = ustaw(
            &[("HTTP_PROXY", "http://gorny:1"), ("http_proxy", "http://maly:2")],
            true,
        );
        assert_eq!(cgi.http.as_deref(), Some("http://maly:2"));
        assert_eq!(ustaw(&[("HTTP_PROXY", "http://gorny:1")], true).http, None);
        let gwiazda = ustaw(&[("HTTPS_PROXY", "http://p:1"), ("NO_PROXY", "*")], false);
        assert!(proxy_dla_adresu("https://x.test/", &gwiazda).is_none());
    }

    #[test]
    fn adresy_prywatne_i_zmiana_protokolu() {
        for s in [
            "https://[::ffff:127.0.0.1]",
            "https://169.254.169.254",
            "https://10.1.1.1",
            "http://localhost:81",
            "https://[fc00::1]",
            "https://2130706433",
        ] {
            assert!(!dozwolony(&Url::parse(s).unwrap(), false), "{s}");
        }
        assert!(rozwiaz("127.0.0.1:80", false).is_err());
        assert!(rozwiaz("8.8.8.8:443", false).is_ok());
    }
}
