use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::{Blad, Rodzaj, system};

/// Ustawienia pośrednika z otoczenia, jak `urllib.request.getproxies_environment`.
#[derive(Debug, Default)]
struct UstawieniaProxy {
    http: Option<String>,
    https: Option<String>,
    all: Option<String>,
    no: Option<String>,
}

fn proxy_z_listy(zmienne: impl Iterator<Item = (String, String)>, cgi: bool) -> UstawieniaProxy {
    let mut wpisy: Vec<(String, String, bool)> = Vec::new();
    for (nazwa, wartosc) in zmienne {
        let dolna = nazwa.to_ascii_lowercase();
        if dolna.len() > 5 && dolna.ends_with("_proxy") {
            let klucz = dolna[..dolna.len() - 6].to_owned();
            let mala = nazwa.ends_with("_proxy");
            wpisy.push((wartosc, klucz, mala));
        }
    }
    let mut mapa: HashMap<String, String> = HashMap::new();
    for (wartosc, klucz, _) in &wpisy {
        if !wartosc.is_empty() {
            mapa.insert(klucz.clone(), wartosc.clone());
        }
    }
    // CVE-2016-1000110: w CGI (REQUEST_METHOD) HTTP_PROXY może pochodzić z nagłówka Proxy klienta.
    if cgi {
        mapa.remove("http");
    }
    for (wartosc, klucz, mala) in &wpisy {
        if *mala {
            if wartosc.is_empty() {
                mapa.remove(klucz);
            } else {
                mapa.insert(klucz.clone(), wartosc.clone());
            }
        }
    }
    let wez = |klucz: &str| mapa.get(klucz).cloned();
    UstawieniaProxy {
        http: wez("http"),
        https: wez("https"),
        all: wez("all"),
        no: wez("no"),
    }
}

fn proxy_z_otoczenia() -> UstawieniaProxy {
    let zmienne = std::env::vars_os().filter_map(|(nazwa, wartosc)| {
        let nazwa = nazwa.into_string().ok()?;
        let wartosc = wartosc.into_string().ok()?;
        Some((nazwa, wartosc))
    });
    proxy_z_listy(zmienne, std::env::var_os("REQUEST_METHOD").is_some())
}

fn host_z_adresu(url: &str) -> Option<&str> {
    let (_, reszta) = url.split_once("://")?;
    let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
    let authority = &reszta[..koniec];
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    (!hostport.is_empty()).then_some(hostport)
}

/// `host:port` jak `urllib.request._splitport`: port tylko z cyfr, inaczej całość to host.
fn podziel_host_port(host: &str) -> (&str, Option<&str>) {
    if let Some((przed, po)) = host.rsplit_once(':')
        && !po.is_empty()
        && po.bytes().all(|b| b.is_ascii_digit())
    {
        return (przed, Some(po));
    }
    (host, None)
}

fn proxy_bypass(host: &str, no_proxy: Option<&str>) -> bool {
    let Some(no_proxy) = no_proxy else {
        return false;
    };
    if no_proxy == "*" {
        return true;
    }
    let host = host.to_lowercase();
    let (hostonly, _) = podziel_host_port(&host);
    for nazwa in no_proxy.split(',') {
        let nazwa = system::py_strip(nazwa);
        if nazwa.is_empty() {
            continue;
        }
        let nazwa = nazwa.trim_start_matches('.').to_lowercase();
        if hostonly == nazwa || host == nazwa {
            return true;
        }
        let z_kropka = format!(".{nazwa}");
        if hostonly.ends_with(&z_kropka) || host.ends_with(&z_kropka) {
            return true;
        }
    }
    false
}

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

/// Dostawca *ring*: ureq i tak używa *ring*, a `aws-lc-rs` wymagałby budowy C; rustls 0.23.49 oznacza
/// `ring::default_provider` jako przestarzały z powodu braku algorytmów post-quantum.
#[allow(deprecated)]
fn dostawca_ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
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

    pub(crate) fn instalator() -> Result<Self, Blad> {
        Self::instalator_z_limitem(Duration::from_secs(60))
    }

    pub(crate) fn instalator_z_limitem(limit: Duration) -> Result<Self, Blad> {
        Ok(Self {
            lokalny_instalator: true,
            ..Self::z_limitem(limit)?
        })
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
        let odmowa = || "niedozwolony adres docelowy".to_owned();
        let mut url = Url::parse(adres).map_err(|_| odmowa())?;
        let lokalny = self.lokalny_instalator
            && (adres.starts_with("http://127.0.0.1:") || adres.starts_with("http://localhost:"));
        let poczatek = url.origin();
        for _ in 0..=10 {
            if !dozwolony(&url, lokalny) || lokalny && url.origin() != poczatek {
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
            let mut req = agent.build().get(url.as_str()).set("User-Agent", agent_id);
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
