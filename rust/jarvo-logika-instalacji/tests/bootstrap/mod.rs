//! Instalacja jednym poleceniem: oba bootstrapy na katalogach próby, bez połączenia z GitHubem.

use flate2::Compression;
use flate2::write::GzEncoder;
use jarvo_fundament::testowe::Katalog;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

mod bash;
mod ps;
#[cfg(target_os = "linux")]
mod terminal;

const SHA: &str = "fb7e3ffa0e77b125f7f24457f8316026bbb3a07b";
const NOTATKA: &str = "wiedza/bledy/płatność w sklepie, zażółć gęślą jaźń.md";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_owned()
}

fn lock() -> serde_json::Value {
    serde_json::from_slice(&fs::read(repo().join("vendor/natywne.lock.json")).unwrap()).unwrap()
}

fn polecenie(program: &str, t: &Katalog) -> Command {
    let mut cmd = Command::new(program);
    for (k, _) in std::env::vars_os() {
        let nazwa = k.to_string_lossy().to_ascii_uppercase();
        if ["JARVO_", "LC_", "SSH_"].iter().any(|p| nazwa.starts_with(p))
            || matches!(nazwa.as_str(), "CI" | "NO_COLOR" | "COLORTERM" | "BASH_ENV")
        {
            cmd.env_remove(k);
        }
    }
    let dom = t.sciezka().join("dom");
    fs::create_dir_all(&dom).unwrap();
    cmd.current_dir(t.sciezka())
        .env("HOME", dom)
        .env("JARVO_ROOT", t.sciezka().join("root"))
        .env("LANG", "pl_PL.UTF-8")
        .env("TERM", "xterm-256color")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    cmd
}

fn udany(w: &Output) -> String {
    let tekst = String::from_utf8_lossy(&w.stdout);
    assert!(w.status.success(), "{tekst}\n{}", String::from_utf8_lossy(&w.stderr));
    tekst.into_owned()
}

fn suma(dane: &[u8]) -> String {
    format!("{:x}", Sha256::digest(dane))
}

fn tar(katalog: &str, pliki: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for &(nazwa, dane) in pliki {
        // Nagłówek jak w git archive, również dla wpisu spoza celu, który set_path odrzuca.
        let mut h = tar::Header::new_ustar();
        let pola = h.as_ustar_mut().unwrap();
        pola.prefix[..katalog.len()].copy_from_slice(katalog.as_bytes());
        pola.name[..nazwa.len()].copy_from_slice(nazwa.as_bytes());
        h.set_mode(0o755);
        h.set_size(dane.len() as u64);
        h.set_cksum();
        tar.append(&h, dane).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn uv() -> Vec<u8> {
    tar("uv-x", &[("uv", b"atrapa-uv")])
}

fn archiwum(start: bool, poza: bool) -> Vec<u8> {
    let mut pliki: Vec<(&str, &[u8])> = vec![("README.md", b"readme"), (NOTATKA, "treść".as_bytes())];
    if start {
        pliki.push(("jarvo/start.py", b"# start"));
    }
    if poza {
        pliki.push(("../../poza.txt", b"x"));
    }
    tar(&format!("JARVO-{SHA}"), &pliki)
}

struct Serwer {
    url: String,
    adres: SocketAddr,
    watek: Option<thread::JoinHandle<()>>,
}

impl Drop for Serwer {
    fn drop(&mut self) {
        // Puste połączenie budzi accept po ostatnim pobraniu.
        drop(TcpStream::connect(self.adres));
        let _ = self.watek.take().unwrap().join();
    }
}

fn serwer(plik: &str, dane: Vec<u8>) -> Serwer {
    let gniazdo = (19100..19200)
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .expect("wolny port prób");
    let adres = gniazdo.local_addr().unwrap();
    let get = format!("GET /{plik} ");
    let watek = thread::spawn(move || {
        for strumien in gniazdo.incoming() {
            let mut s = strumien.unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut linie = BufReader::new(&s).lines();
            let Some(pierwsza) = linie.next() else { break };
            assert!(pierwsza.unwrap().starts_with(&get));
            for w in linie {
                if w.unwrap().is_empty() {
                    break;
                }
            }
            write!(s, "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", dane.len()).unwrap();
            s.write_all(&dane).unwrap();
        }
    });
    Serwer {
        url: format!("http://{adres}/{plik}"),
        adres,
        watek: Some(watek),
    }
}
