//! `jarvo/bootstrap/install.ps1` i stary adres `install.ps1`. Bez PowerShella (Linux i macOS bez `pwsh`) testy, które
//! go uruchamiają, kończą się od razu; suche przebiegi i instalator są tylko dla Windows.

use super::{NOTATKA, SHA, archiwum, polecenie, repo, suma, udany};
use jarvo_fundament::przenosne;
use jarvo_fundament::testowe::Katalog;
use regex::Regex;
use std::ffi::OsStr;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const KLUCZ: &str = "tajny-klucz-0123456789";

fn bootstrap() -> PathBuf {
    repo().join("jarvo/bootstrap/install.ps1")
}

fn stary_adres() -> PathBuf {
    repo().join("install.ps1")
}

/// PowerShell systemu z opcjami prób albo `None`, gdy go nie ma.
fn powershell(t: &Katalog) -> Option<Command> {
    let nazwa = if cfg!(windows) { "powershell" } else { "pwsh" };
    let Some(program) = przenosne::program(OsStr::new(nazwa), None) else {
        eprintln!("test pominięty: brak {nazwa}");
        return None;
    };
    let mut cmd = polecenie(program.to_str().unwrap(), t);
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive"])
        .args(["-ExecutionPolicy", "Bypass"]);
    Some(cmd)
}

fn ps(t: &Katalog, skrypt: &str, env: &[(&str, &str)]) -> Option<Output> {
    let mut cmd = powershell(t)?;
    let skrypt = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {skrypt}");
    cmd.arg("-Command").arg(skrypt).envs(env.iter().copied());
    Some(cmd.output().unwrap())
}

/// Ścieżka jako napis PowerShella w apostrofach.
fn napis(p: &Path) -> String {
    format!("'{}'", p.to_str().unwrap().replace('\'', "''"))
}

fn cale_wyjscie(w: &Output) -> String {
    String::from_utf8_lossy(&w.stdout).into_owned() + &String::from_utf8_lossy(&w.stderr)
}

/// Same funkcje bootstrapu w sesji próby, bez uruchamiania instalacji.
fn funkcje() -> String {
    format!(
        r"
$ErrorActionPreference = 'Stop'
$e = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile({}, [ref]$null, [ref]$e)
$typ = [System.Management.Automation.Language.FunctionDefinitionAst]
foreach ($f in $ast.FindAll({{ param($n) $n -is $typ }}, $true)) {{
  . ([scriptblock]::Create($f.Extent.Text))
}}
$JarvoNaSucho = $false
$JarvoRepo = 'jarojarojaro-jaro/JARVO'
",
        napis(&bootstrap())
    )
}

fn python() -> String {
    let nazwa = if cfg!(windows) { "python" } else { "python3" };
    let program = przenosne::program(OsStr::new(nazwa), None).expect("Python");
    program.into_string().unwrap()
}

/// Pliki katalogu ze ścieżkami od niego, z ukośnikiem na każdym systemie.
fn pliki(katalog: &Path) -> Vec<String> {
    fn zbierz(katalog: &Path, przed: &str, wynik: &mut Vec<String>) {
        for wpis in fs::read_dir(katalog).unwrap().map(Result::unwrap) {
            let nazwa = format!("{przed}{}", wpis.file_name().to_str().unwrap());
            if wpis.file_type().unwrap().is_dir() {
                zbierz(&wpis.path(), &format!("{nazwa}/"), wynik);
            } else {
                wynik.push(nazwa);
            }
        }
    }
    let mut wynik = Vec::new();
    zbierz(katalog, "", &mut wynik);
    wynik.sort();
    wynik
}

/// Windows PowerShell 5.1 czyta plik bez BOM jako ANSI, a `irm | iex` zostawia BOM w tekście.
#[test]
fn oba_skrypty_tylko_ascii_bez_bom() {
    for skrypt in [bootstrap(), stary_adres()] {
        let dane = fs::read(&skrypt).unwrap();
        let zly = dane.iter().position(|b| !b.is_ascii());
        assert_eq!(zly, None, "{}: bajt spoza ASCII", skrypt.display());
    }
}

fn parsuje_sie(skrypt: &Path) {
    let t = Katalog::nowy();
    let polecenie = format!(
        "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile({}, [ref]$null, [ref]$e); \
         $e | ForEach-Object {{ $_.ToString() }}; exit $e.Count",
        napis(skrypt)
    );
    if let Some(w) = ps(&t, &polecenie, &[]) {
        udany(&w);
    }
}

#[test]
fn bootstrap_parsuje_sie() {
    parsuje_sie(&bootstrap());
}

#[test]
fn stary_adres_parsuje_sie() {
    parsuje_sie(&stary_adres());
}

fn adres_bootstrapu(galaz: &str) -> String {
    format!("https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/{galaz}/jarvo/bootstrap/install.ps1")
}

/// Stare linki dostają bootstrap natywny z tego samego refu, bez WSL. Klucz idzie tylko w nagłówku.
#[test]
fn stary_adres_uruchamia_bootstrap_z_tego_samego_refu() {
    let t = Katalog::nowy();
    let skrypt = format!(
        r#"
function wsl {{ throw 'WSL' }}
function wsl.exe {{ throw 'WSL' }}
function Invoke-RestMethod {{
  param($Uri, $Headers, [switch]$UseBasicParsing)
  Write-Host "ADRES=<$Uri>"
  Write-Host "NAGLOWKI=$($Headers.Count) KLUCZ=$($Headers['Authorization'] -ceq 'Bearer {KLUCZ}')"
  $tls = [int][Net.ServicePointManager]::SecurityProtocol -band [int][Net.SecurityProtocolType]::Tls12
  Write-Host "TLS12=$($tls -ne 0)"
  if ($env:PROBA_BLAD) {{ throw 'brak sieci' }}
  "'WYKONANE=' + (6 * 7)"
}}
try {{ & {} }} catch {{ 'BLAD=' + $_.Exception.Message }}
'EAP=' + $ErrorActionPreference
"#,
        napis(&stary_adres())
    );

    let Some(w) = ps(&t, &skrypt, &[]) else { return };
    let tekst = udany(&w);
    for oczekiwane in [
        &*format!("ADRES=<{}>", adres_bootstrapu("stabilna")),
        "NAGLOWKI=0 KLUCZ=False",
        "TLS12=True",
        "WYKONANE=42",
        "EAP=Continue",
    ] {
        assert!(tekst.contains(oczekiwane), "{oczekiwane}: {tekst}");
    }

    let w = ps(&t, &skrypt, &[("JARVO_REF", SHA), ("JARVO_TOKEN", KLUCZ)]).unwrap();
    let tekst = udany(&w);
    for oczekiwane in [
        &*format!("ADRES=<{}>", adres_bootstrapu(SHA)),
        "NAGLOWKI=1 KLUCZ=True",
        "WYKONANE=42",
    ] {
        assert!(tekst.contains(oczekiwane), "{oczekiwane}: {tekst}");
    }
    assert!(!cale_wyjscie(&w).contains("tajny-klucz"));

    let w = ps(&t, &skrypt, &[("PROBA_BLAD", "1"), ("JARVO_TOKEN", KLUCZ)]).unwrap();
    let tekst = udany(&w);
    let blad = format!(
        r"BLAD=JARVO: (nie pobralem instalatora z|could not download the installer from) {} \(brak sieci\)",
        regex::escape(&adres_bootstrapu("stabilna"))
    );
    assert!(Regex::new(&blad).unwrap().is_match(&tekst), "{tekst}");
    assert!(!tekst.contains("WYKONANE"), "{tekst}");
    assert!(!cale_wyjscie(&w).contains("tajny-klucz"));
}

/// Suma i ZIP wprost z .NET: Windows PowerShell 5.1 ze ścieżką modułów siódemki psuje Get-FileHash i Expand-Archive.
#[test]
fn narzedzie_z_zip_po_sprawdzeniu_sumy_bez_modulow_powershella() {
    let t = Katalog::nowy();
    let k = t.sciezka();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opcje = zip::write::SimpleFileOptions::default();
    zip.start_file("uv.exe", opcje).unwrap();
    zip.write_all(b"atrapa-uv").unwrap();
    let dane = zip.finish().unwrap().into_inner();
    let (zrodlo, cel, zly, pobrane) = (k.join("uv.zip"), k.join("cel"), k.join("zly"), k.join("pobrane"));
    fs::write(&zrodlo, &dane).unwrap();
    let skrypt = format!(
        r"{}
function Expand-Archive {{ throw 'Expand-Archive' }}
function Get-FileHash {{ throw 'Get-FileHash' }}
function JarvoSciagnij([string]$Url, [string]$Cel) {{ Write-Host 'POBRANO'; [IO.File]::Copy({}, $Cel) }}
$wpis = @{{ nazwa = 'uv'; katalog = '1.0'; format = 'zip'; poziom = 0; rozmiar = 1
           url = 'https://przyklad.invalid/uv.zip'; sha256 = '{}' }}
JarvoNarzedzie $wpis {cel} {pobrane}
JarvoNarzedzie $wpis {cel} {pobrane}
$wpis.sha256 = '0' * 64
try {{ JarvoNarzedzie $wpis {} {pobrane} }} catch {{ 'BLAD=' + $_.Exception.Message }}
",
        funkcje(),
        napis(&zrodlo),
        suma(&dane),
        napis(&zly),
        cel = napis(&cel),
        pobrane = napis(&pobrane),
    );
    let Some(w) = ps(&t, &skrypt, &[]) else { return };
    let tekst = udany(&w);
    assert_eq!(fs::read(cel.join("uv.exe")).unwrap(), b"atrapa-uv");
    assert!(tekst.contains("uv 1.0: juz jest"), "{tekst}");
    assert_eq!(tekst.matches("POBRANO").count(), 2, "{tekst}");
    assert!(tekst.contains("BLAD=JARVO: suma sha256 pliku"), "{tekst}");
    assert!(!zly.exists());
    assert!(pliki(&pobrane).iter().all(|p| !p.ends_with(".czesc")));
}

/// Kod Pythona z JarvoRozpakujKod: napis PowerShella w apostrofach, podwojony apostrof to apostrof.
fn kod_rozpakowania() -> String {
    let skrypt = fs::read_to_string(bootstrap()).unwrap().replace("\r\n", "\n");
    let wzor = r"function JarvoRozpakujKod\([^\n]*\n\s*\$kod = '((?:[^'\n]|'')*)'\n";
    let wzor = Regex::new(wzor).unwrap();
    let kod = wzor.captures(&skrypt).expect("kod JarvoRozpakujKod");
    let kod = kod[1].replace("''", "'");
    // Windows PowerShell 5.1 nie zabezpiecza cudzysłowów w argumentach programów, a ukośnik na końcu zjada cudzysłów
    assert!(!kod.contains(['"', '\\', '$', '`']), "{kod}");
    kod
}

/// tar.exe z Windows psuł polskie nazwy i świeży skarbiec miał martwe linki; wpis spoza celu to błąd.
#[test]
fn kod_z_polskimi_nazwami_rozpakowuje_sie_na_kazdym_systemie() {
    let t = Katalog::nowy();
    let k = t.sciezka();
    let kod = kod_rozpakowania();
    let rozpakuj = |archiwum: &Path, cel: &Path| {
        fs::create_dir_all(cel).unwrap();
        polecenie(&python(), &t)
            .args(["-I", "-X", "utf8", "-c", &kod])
            .args([archiwum, cel])
            .output()
            .unwrap()
    };

    let (dobre, cel) = (k.join("kod.tar.gz"), k.join("Michał Żółć").join("app.new"));
    fs::write(&dobre, archiwum(true, false)).unwrap();
    udany(&rozpakuj(&dobre, &cel));
    assert_eq!(fs::read_to_string(cel.join(NOTATKA)).unwrap(), "treść");
    assert_eq!(pliki(&cel), ["README.md", "jarvo/start.py", NOTATKA]);

    let (zle, cel) = (k.join("zly.tar.gz"), k.join("cel2").join("app.new"));
    fs::write(&zle, archiwum(true, true)).unwrap();
    let w = rozpakuj(&zle, &cel);
    assert!(!w.status.success(), "{}", cale_wyjscie(&w));
    assert!(!k.join("poza.txt").exists());
    assert!(!k.join("cel2").join("poza.txt").exists());
}

#[cfg(windows)]
mod windows {
    use super::super::{lock, serwer};
    use super::*;
    use std::collections::HashMap;

    const AMD64: (&str, &str) = ("JARVO_FAKE_ARCH", "AMD64");

    /// Bootstrap z pliku, sam plan bez pobierania i zapisu.
    fn na_sucho(t: &Katalog, env: &[(&str, &str)]) -> Option<Output> {
        let mut cmd = powershell(t)?;
        cmd.arg("-File")
            .arg(bootstrap())
            .env("JARVO_DRY_RUN", "1")
            .envs(env.iter().copied());
        Some(cmd.output().unwrap())
    }

    fn url(lock: &serde_json::Value, narzedzie: &str, platforma: &str) -> String {
        let url = &lock["narzedzia"][narzedzie]["pliki"][platforma]["url"];
        url.as_str().unwrap().to_owned()
    }

    #[test]
    fn na_sucho_x64_arm64_i_odmowa_x86() {
        let t = Katalog::nowy();
        let lock = lock();
        let Some(w) = na_sucho(&t, &[("JARVO_REF", SHA), AMD64]) else {
            return;
        };
        let tekst = udany(&w);
        for oczekiwane in [
            url(&lock, "uv", "windows-x64"),
            url(&lock, "python313", "windows-x64"),
            format!(
                r"program\narzedzia\uv\{}",
                lock["narzedzia"]["uv"]["wersja"].as_str().unwrap()
            ),
            r"program\narzedzia\python313\3.13.17".to_owned(),
            format!("codeload.github.com/jarojarojaro-jaro/JARVO/tar.gz/{SHA}"),
        ] {
            assert!(tekst.contains(&oczekiwane), "{oczekiwane}: {tekst}");
        }
        let instalator = r"python\.exe -I -X utf8 \S+app\\fb7e3ffa0e77\\jarvo\\start\.py instaluj";
        assert!(Regex::new(instalator).unwrap().is_match(&tekst), "{tekst}");
        assert!(!t.sciezka().join("root").exists(), "na sucho nic nie powstaje");

        let arm64 = [
            ("JARVO_REF", SHA),
            ("JARVO_FAKE_ARCH", "ARM64"),
            ("JARVO_NO_AUTOSTART", "1"),
        ];
        let tekst = udany(&na_sucho(&t, &arm64).unwrap());
        // uv natywny ARM64, a Python x64 w emulacji (I27)
        assert!(tekst.contains(&url(&lock, "uv", "windows-arm64")), "{tekst}");
        assert!(tekst.contains("x86_64-pc-windows-msvc-install_only"), "{tekst}");
        assert!(tekst.contains("instaluj --bez-autostartu"), "{tekst}");

        let w = na_sucho(&t, &[("JARVO_FAKE_ARCH", "x86")]).unwrap();
        let tekst = cale_wyjscie(&w);
        assert!(!w.status.success(), "{tekst}");
        assert!(
            tekst.contains("64-bitowego Windowsa") || tekst.contains("64-bit Windows"),
            "{tekst}"
        );
    }

    /// `irm … | iex` wykonuje tekst w sesji użytkownika: funkcje i ErrorActionPreference zostają w bloku `& { }`.
    #[test]
    fn przez_iex_nie_zostawia_sladow_w_sesji() {
        let t = Katalog::nowy();
        let skrypt = format!(
            "Get-Content -Raw -LiteralPath {} | Invoke-Expression; 'EAP=' + $ErrorActionPreference; \
             'FUNKCJA=' + [bool](Get-Command JarvoKrok -ErrorAction SilentlyContinue)",
            napis(&bootstrap())
        );
        let env = [("JARVO_DRY_RUN", "1"), AMD64, ("JARVO_REF", SHA)];
        let Some(w) = ps(&t, &skrypt, &env) else { return };
        let tekst = udany(&w);
        assert!(tekst.contains(&url(&lock(), "uv", "windows-x64")), "{tekst}");
        assert!(
            tekst.contains("EAP=Continue") && tekst.contains("FUNKCJA=False"),
            "{tekst}"
        );
    }

    #[test]
    fn klucz_nie_wycieka_na_ekran() {
        let t = Katalog::nowy();
        let Some(w) = na_sucho(&t, &[AMD64, ("JARVO_TOKEN", KLUCZ)]) else {
            return;
        };
        let tekst = udany(&w);
        assert!(!cale_wyjscie(&w).contains("tajny-klucz"));
        // prywatna kopia: przez API
        for oczekiwane in [
            "<ukryty>",
            "api.github.com/repos/jarojarojaro-jaro/JARVO/commits/stabilna",
            "api.github.com/repos/jarojarojaro-jaro/JARVO/tarball/",
        ] {
            assert!(tekst.contains(oczekiwane), "{oczekiwane}: {tekst}");
        }
    }

    /// Instalacja z WSL w domyślnym katalogu: wersja natywna obok (Jarvo-natywnie), stary katalog nietknięty.
    #[test]
    fn stara_instalacja_z_wsl_zostaje_obok() {
        let t = Katalog::nowy();
        let lad = t.sciezka().join("lad");
        let stary = lad.join("Jarvo");
        let env = [AMD64, ("JARVO_ROOT", ""), ("LOCALAPPDATA", lad.to_str().unwrap())];
        let obok = format!("katalog {}-natywnie", stary.display());

        fs::create_dir_all(stary.join("wsl")).unwrap();
        let Some(w) = na_sucho(&t, &env) else { return };
        let tekst = udany(&w);
        assert!(tekst.contains(&obok), "{tekst}");
        assert!(
            tekst.contains(&format!(r"{}-natywnie\program", stary.display())),
            "{tekst}"
        );
        let mut wpisy = fs::read_dir(&stary).unwrap().map(|w| w.unwrap().file_name());
        assert_eq!(wpisy.next().unwrap(), "wsl");
        assert_eq!(wpisy.next(), None);

        fs::remove_dir(stary.join("wsl")).unwrap();
        fs::create_dir(stary.join("bin")).unwrap();
        let cmd = stary.join("bin").join("jarvo.cmd");
        fs::write(&cmd, "@wsl.exe -d Jarvo -u jarvo -- jarvo %*\r\n").unwrap();
        let tekst = cale_wyjscie(&na_sucho(&t, &env).unwrap());
        assert!(tekst.contains(&obok), "{tekst}");

        fs::write(&cmd, "@rem Jarvo natywnie (jarvo instaluj)\r\n").unwrap();
        let tekst = cale_wyjscie(&na_sucho(&t, &env).unwrap());
        let ten_sam = format!("katalog {}", stary.display());
        assert!(tekst.lines().any(|w| w.ends_with(&ten_sam)), "{tekst}");
    }

    /// Względny JARVO_ROOT i `~` liczy się od katalogu PowerShella (nie procesu .NET), a pełna ścieżka wraca do
    /// zmiennej, którą potem dostaje instalator, jarvo.cmd i autostart.
    #[test]
    fn korzen_wzgledny_i_z_tylda_od_katalogu_powershella() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("sesja");
        fs::create_dir(&katalog).unwrap();
        let skrypt = format!(
            r"{}
Set-Location -LiteralPath {}
$env:JARVO_ROOT = 'wzgledny\kat'; 'A=' + (JarvoKorzen); 'E=' + $env:JARVO_ROOT
$env:JARVO_ROOT = '~\jarvo-proba'; 'B=' + (JarvoKorzen)
$env:JARVO_ROOT = 'C:\JarvoProba\'; 'C=' + (JarvoKorzen)
$env:JARVO_ROOT = 'HKCU:\Software'; try {{ JarvoKorzen }} catch {{ 'D=' + $_.Exception.Message }}
Remove-Item Env:JARVO_ROOT; $env:LOCALAPPDATA = 'C:\Lokalne'; 'F=' + (JarvoKorzen); 'G=' + [bool]$env:JARVO_ROOT
",
            funkcje(),
            napis(&katalog)
        );
        let Some(w) = ps(&t, &skrypt, &[]) else { return };
        let tekst = udany(&w);
        let wiersze: HashMap<&str, &str> = tekst
            .lines()
            .filter_map(|w| w.trim_start_matches('\u{feff}').split_once('='))
            .collect();
        let pelna = katalog.join(r"wzgledny\kat");
        assert_eq!(wiersze["A"], pelna.to_str().unwrap());
        assert_eq!(wiersze["E"], wiersze["A"]);
        let dom = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        assert_eq!(wiersze["B"], dom.join("jarvo-proba").to_str().unwrap());
        assert_eq!(wiersze["C"], r"C:\JarvoProba");
        assert!(wiersze["D"].contains("nie sciezka katalogu na dysku"), "{tekst}");
        // domyślny korzeń nie idzie do zmiennej
        assert_eq!((wiersze["F"], wiersze["G"]), (r"C:\Lokalne\Jarvo", "False"));
    }

    /// Instalator (tu atrapa .cmd) nie dostaje JARVO_TOKEN, a sesja odzyskuje go po zakończeniu, także po błędzie.
    #[test]
    fn instalator_bez_jarvo_token() {
        let t = Katalog::nowy();
        let atrapa = t.sciezka().join("python.cmd");
        fs::write(
            &atrapa,
            "@if defined JARVO_TOKEN (echo TOKEN-JEST) else (echo TOKEN-BRAK)\r\n@echo ARGV=%*\r\n\
             @if \"%1\"==\"blad\" exit /b 1\r\n@if \"%1\"==\"blad3\" exit /b 3\r\n",
        )
        .unwrap();
        let skrypt = format!(
            r"{}
$env:JARVO_TOKEN = '{KLUCZ}'
JarvoUruchomInstalator {atrapa} @('instaluj', '--bez-path')
'PO=' + $env:JARVO_TOKEN
try {{ JarvoUruchomInstalator {atrapa} @('blad') }} catch {{ 'BLAD=' + $_.Exception.Message }}
'PO2=' + $env:JARVO_TOKEN
try {{ JarvoUruchomInstalator {atrapa} @('blad3') }} catch {{ 'BLAD3=' + $_.Exception.Message }}
",
            funkcje(),
            atrapa = napis(&atrapa)
        );
        let Some(w) = ps(&t, &skrypt, &[]) else { return };
        let tekst = udany(&w);
        assert_eq!(tekst.matches("TOKEN-BRAK").count(), 3, "{tekst}");
        assert!(!tekst.contains("TOKEN-JEST"), "{tekst}");
        assert!(!tekst.split("PO=").next().unwrap().contains("tajny"), "{tekst}");
        for oczekiwane in [
            "ARGV=instaluj --bez-path".to_owned(),
            format!("PO={KLUCZ}"),
            format!("PO2={KLUCZ}"),
        ] {
            assert!(tekst.contains(&oczekiwane), "{oczekiwane}: {tekst}");
        }
        for blad in ["BLAD", "BLAD3"] {
            let wzor = format!("{blad}=JARVO: (instalator Jarva zakonczyl sie bledem|the installer of Jarvo failed)");
            assert!(Regex::new(&wzor).unwrap().is_match(&tekst), "{blad}: {tekst}");
        }
    }

    #[test]
    fn kod_jarva_z_archiwum() {
        let t = Katalog::nowy();
        let k = t.sciezka();
        let app = k.join("program").join("app");
        let (cel, zly, pobrane) = (app.join(&SHA[..12]), app.join("zly"), k.join("pobrane"));
        // przerwana próba: katalog bez jarvo\start.py
        fs::create_dir_all(cel.join("resztka")).unwrap();
        let skrypt = |adres: &str, cel: &Path, razy: usize| {
            let kod = format!(
                "JarvoKod '{SHA}' {} {} {}\n",
                napis(cel),
                napis(&pobrane),
                napis(Path::new(&python()))
            );
            format!(
                "{}function JarvoAdresKodu([string]$Sha) {{ '{adres}' }}\n{}",
                funkcje(),
                kod.repeat(razy)
            )
        };

        let dobre = serwer("app.tar.gz", archiwum(true, false));
        let Some(w) = ps(&t, &skrypt(&dobre.url, &cel, 2), &[]) else {
            return;
        };
        let tekst = udany(&w);
        assert_eq!(fs::read(cel.join("jarvo").join("start.py")).unwrap(), b"# start");
        assert!(cel.join("README.md").is_file());
        assert_eq!(fs::read_to_string(cel.join(NOTATKA)).unwrap(), "treść");
        assert_eq!(fs::read_to_string(cel.join(".jarvo-wersja")).unwrap().trim(), SHA);
        assert!(!cel.join("resztka").exists(), "niepełny katalog zastąpiony");
        assert!(tekst.contains("juz jest"), "{tekst}");
        assert!(pliki(&pobrane).iter().all(|p| !p.ends_with(".tar.gz")));

        let bez_startu = serwer("zly.tar.gz", archiwum(false, false));
        let w = ps(&t, &skrypt(&bez_startu.url, &zly, 1), &[]).unwrap();
        let tekst = cale_wyjscie(&w);
        assert!(!w.status.success() && tekst.contains("nie ma jarvo"), "{tekst}");
        assert!(!zly.exists());
    }
}
