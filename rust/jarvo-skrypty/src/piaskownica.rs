//! `jarvo skrypt piaskownica`: polecenie albo cały Jarvo na świeżej, lekkiej kopii danych, która po końcu znika.
//!
//! Izolacja jest z jądra (bubblewrap), nie z umowy: w piaskownicy cały dysk jest tylko do odczytu, a na ścieżkach
//! danych i stanu Jarva leży kopia, więc konfiguracja z bezwzględnymi ścieżkami działa bez zmian, a żywe dane są
//! poza zasięgiem. Sieć jest odcięta (także porty żywego Jarva i telefony); wychodzą tylko połączenia HTTPS do
//! dostawców modeli, przez pośrednika na zewnątrz. Telegram, poczta, publikacja i kanban prawdziwej floty nie mają
//! więc drogi.
//!
//! Plików z poświadczeniami piaskownica nie czyta ani nie kopiuje: podpina żywe pliki w te same miejsca, tylko do
//! odczytu. Wyjątkiem jest magazyn logowań Hermesa: odnowiony token musi trafić do żywego pliku (pod tą samą blokadą),
//! bo dostawca unieważnia poprzedni i żywy Jarvo straciłby konto.

const POMOC: &str = "Polecenie albo cały Jarvo na świeżej kopii danych, która po końcu znika (też po Ctrl+C). Tylko Linux z bubblewrap.

    jarvo skrypt piaskownica -- jarvo-model -m deepseek/deepseek-v4.1-flash \"Ile to 2+2?\"
    jarvo skrypt piaskownica --serwis 19119                       cały Jarvo, panel na http://127.0.0.1:19119/jarvo, do Ctrl+C
    jarvo skrypt piaskownica --serwis 19119 -- python3 test.py    to samo, ale kończy się razem z poleceniem

  --serwis PORT     uruchom usługi Jarva i wystaw panel na tym porcie (polecenie czeka, aż panel odpowie)
  --historia        skopiuj też sesje Hermesa i rozmowy panelu (domyślnie historia jest pusta)
  --zapis KATALOG   katalog spoza Jarva, do którego wolno pisać, np. na wyniki (można kilka)
  --host NAZWA      dodatkowy serwer HTTPS dostępny z piaskownicy (można kilka)
  --port PORT       usługa z tego komputera (127.0.0.1:PORT) widoczna w piaskownicy pod tym samym adresem (można kilka)
  --czysto KATALOG  zamiast kopii Twoich danych świeża flota z kodu Jarva, bez Twojego katalogu domowego; KATALOG trzyma ją
                    między uruchomieniami (pierwszy raz i po aktualizacji budowa trwa kilka minut)
  --kontrola        na końcu pokaż, co polecenie zostawiło w kopii danych (jak `jarvo skrypt przyrost`)

W piaskownicy: dysk tylko do odczytu, /tmp puste, pusta tablica kart, żadnych rutyn, sieć tylko do dostawców modeli.
Kod wyjścia jest kodem polecenia.
";

#[cfg(not(target_os = "linux"))]
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    if argv.iter().any(|a| a == "-h" || a == "--help") {
        print!("{POMOC}");
        return 0;
    }
    eprintln!("piaskownica: działa tylko na Linuksie (bubblewrap)");
    2
}

#[cfg(target_os = "linux")]
pub(crate) use linux::uruchom;

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs;
    use std::io::{self, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    use jarvo_fundament::blad::{Blad, Rodzaj};
    use jarvo_fundament::otoczenie::Proces;
    use jarvo_fundament::przenosne::{Blokada, Zamek};
    use jarvo_fundament::sciezki::{self, Uklad};
    use jarvo_fundament::{Prawa, proces, sqlite, system, usun_drzewo};
    use jarvo_logika_panelu::hq_rozmowy::STANY_KONCOWE;
    use rusqlite::{Connection, params_from_iter};

    use super::POMOC;

    const KATALOG: &str = "/var/tmp";
    const PRZEDROSTEK: &str = "jarvo-piaskownica-";
    /// Port pośrednika wyjścia wewnątrz piaskownicy (własna sieć, więc z niczym się nie zderza).
    const PORT_WYJSCIA: u16 = 3128;
    const MAKS_PLIK: u64 = 50 << 20;
    const START_PANELU: Duration = Duration::from_secs(240);

    /// Dostawcy modeli: nazwa albo jej poddomeny. `googleapis.com` tylko z adresami modeli, bo tam jest też Gmail.
    const DOSTAWCY: [&str; 27] = [
        "ai-gateway.vercel.sh",
        "aiplatform.googleapis.com",
        "anthropic.com",
        "auth.openai.com",
        "chatgpt.com",
        "claude.ai",
        "cloudcode-pa.googleapis.com",
        "commandcode.ai",
        "dashscope.aliyuncs.com",
        "deepinfra.com",
        "deepseek.com",
        "fireworks.ai",
        "generativelanguage.googleapis.com",
        "groq.com",
        "integrate.api.nvidia.com",
        "minimax.io",
        "mistral.ai",
        "models.dev",
        "moonshot.ai",
        "nousresearch.com",
        "oauth2.googleapis.com",
        "openai.com",
        "opencode.ai",
        "openrouter.ai",
        "router.huggingface.co",
        "x.ai",
        "z.ai",
    ];

    /// Katalogi korzenia danych i każdego profilu, które w kopii są puste: cache, dzienniki, praca, kolejki, rutyny
    /// i tablica kart prawdziwej floty.
    const PUSTE_PROFILU: [&str; 24] = [
        "audio_cache",
        "backups",
        "cache",
        "cron",
        "gateway",
        "home",
        "hook_outputs",
        "image_cache",
        "kanban",
        "logs",
        "lsp",
        "pairing",
        "pending",
        "pending_messages",
        "platforms",
        "przegladarka",
        "runtime",
        "sandboxes",
        "sessions",
        "state",
        "terminal-sessions",
        "vault",
        "worker-outboxes",
        "workspace",
    ];
    /// To samo w `<dane>/jarvo`; `state/…` to praca w toku, której kopia nie powinna podjąć.
    const PUSTE_JARVO: [&str; 13] = [
        "cache",
        "inbox",
        "komputer",
        "konfig",
        "missions",
        "muzyka",
        "state/edytor",
        "state/ostrozna",
        "state/wiedza-bufor",
        "tmp",
        "trash",
        "wejscie",
        "workspaces",
    ];
    /// Duże katalogi tylko do odczytu, podpinane bez kopiowania.
    const PODPIETE_JARVO: [&str; 2] = ["models", "narzedzia"];
    /// Bazy z historią i kolejkami: kopia zaczyna od pustych, a sesje i rozmowy dokłada `--historia`.
    const BAZY_HISTORII: [&str; 2] = ["state.db", "rozmowy.db"];
    const BAZY_KOLEJEK: [&str; 3] = ["kanban.db", "response_store.db", "runs_idempotency.db"];

    static PRZERWANE: AtomicBool = AtomicBool::new(false);

    fn zle(tekst: impl Into<String>) -> Blad {
        Blad::komunikat(Rodzaj::ZlaWartosc, tekst.into())
    }

    #[derive(Default)]
    struct Opcje {
        historia: bool,
        kontrola: bool,
        serwis: Option<u16>,
        hosty: Vec<String>,
        porty: Vec<u16>,
        czysto: Option<PathBuf>,
        zapis: Vec<PathBuf>,
        polecenie: Vec<String>,
    }

    impl Opcje {
        /// `None`: pomoc.
        fn czytaj(argv: &[String]) -> Result<Option<Self>, Blad> {
            let mut o = Opcje::default();
            let mut i = argv.iter();
            while let Some(a) = i.next() {
                let mut wartosc = || i.next().ok_or_else(|| zle(format!("{a}: brak wartości")));
                match a.as_str() {
                    "-h" | "--help" => return Ok(None),
                    "--historia" => o.historia = true,
                    "--kontrola" => o.kontrola = true,
                    "--serwis" => {
                        let port = wartosc()?;
                        o.serwis =
                            Some(port.parse().ok().filter(|p| *p > 1023).ok_or_else(|| {
                                zle(format!("--serwis {port}: potrzebny numer portu od 1024 do 65535"))
                            })?);
                    }
                    "--host" => o.hosty.push(wartosc()?.to_lowercase()),
                    "--port" => {
                        let port = wartosc()?;
                        o.porty
                            .push(port.parse().map_err(|_| zle(format!("--port {port}: potrzebny numer portu")))?);
                    }
                    "--czysto" => o.czysto = Some(std::path::absolute(wartosc()?).map_err(Blad::bez_sciezki)?),
                    "--zapis" => {
                        let p = fs::canonicalize(wartosc()?).map_err(|e| zle(format!("--zapis: {e}")))?;
                        o.zapis.push(p);
                    }
                    "--" => {
                        o.polecenie = i.cloned().collect();
                        break;
                    }
                    a => return Err(zle(format!("nieznana opcja {a} (polecenie podaj po --)"))),
                }
            }
            if o.polecenie.is_empty() && o.serwis.is_none() {
                return Err(zle("podaj polecenie po -- albo --serwis PORT (--help)"));
            }
            Ok(Some(o))
        }
    }

    // --------------------------------------------------------------------------------------------- kopia danych

    #[derive(Debug, PartialEq, Eq)]
    enum Los {
        Kopiuj,
        Baza,
        /// Katalog zostaje, ale pusty.
        Pusty,
        /// Żywa ścieżka podpięta tylko do odczytu.
        Podepnij,
        /// Plik z poświadczeniami: podpięty bez otwierania; `true` = z prawem zapisu.
        Klucz(bool),
        Pomin,
    }

    /// Co zrobić ze ścieżką `rel` (względem `<dane>`).
    fn los(rel: &Path, katalog: bool, historia: bool) -> Los {
        let czesci: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
        let nazwa = *czesci.last().unwrap_or(&"");
        // miejsce wewnątrz korzenia danych albo profilu
        let w_profilu = match czesci.as_slice() {
            ["profiles", _, reszta @ ..] => reszta,
            calosc => calosc,
        };
        let w_jarvo = match czesci.as_slice() {
            ["jarvo", reszta @ ..] => reszta.join("/"),
            _ => String::new(),
        };
        if katalog {
            return match w_profilu {
                _ if matches!(czesci.as_slice(), ["profiles", p] if p.starts_with('.')) => Los::Pomin,
                [k] if PUSTE_PROFILU.contains(k) => Los::Pusty,
                _ if PUSTE_JARVO.contains(&w_jarvo.as_str()) => Los::Pusty,
                _ if PODPIETE_JARVO.contains(&w_jarvo.as_str()) => Los::Podepnij,
                _ => Los::Kopiuj,
            };
        }
        match nazwa {
            "auth.json" | "auth.lock" => return Los::Klucz(true),
            ".env" | ".jarvo-shared-keys.json" | "body_token" => return Los::Klucz(false),
            ".disk_reserve" | "processes.json" | "gateway_state.json" => return Los::Pomin,
            _ => {}
        }
        if [".token", ".pem", ".key", ".klucz"].iter().any(|k| nazwa.ends_with(k)) {
            return Los::Klucz(false);
        }
        if nazwa.starts_with(".env.")
            || [".bak", ".tmp", "-wal", "-shm", ".pid"]
                .iter()
                .any(|k| nazwa.contains(k))
            || nazwa.contains(".lock")
            || nazwa.ends_with(".zamek")
        {
            return Los::Pomin;
        }
        if nazwa.ends_with(".db") {
            return if BAZY_KOLEJEK.contains(&nazwa) || (!historia && BAZY_HISTORII.contains(&nazwa)) {
                Los::Pomin
            } else {
                Los::Baza
            };
        }
        Los::Kopiuj
    }

    #[derive(Default)]
    struct Kopia {
        bajty: u64,
        pliki: u64,
        za_duze: Vec<PathBuf>,
        /// Podpięcia żywych ścieżek: (ścieżka, z prawem zapisu).
        podpiecia: Vec<(PathBuf, bool)>,
    }

    fn przerwij() -> Result<(), Blad> {
        if PRZERWANE.load(Ordering::Relaxed) {
            return Err(Blad::bez_sciezki(io::ErrorKind::Interrupted.into()));
        }
        Ok(())
    }

    fn utworz(p: &Path) -> Result<(), Blad> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)
            .map_err(|e| Blad::systemu(e, p))
    }

    fn kopiuj_baze(z: &Path, na: &Path) -> Result<(), Blad> {
        let blad = |e: rusqlite::Error| zle(format!("{}: {e}", z.display()));
        // spójna kopia razem z WAL, bez żadnego zapisu w żywej bazie
        sqlite::otworz_ro(z, Duration::from_secs(10))
            .and_then(|db| db.execute("VACUUM INTO ?1", [na.to_string_lossy()]))
            .map(drop)
            .map_err(blad)
    }

    /// Kopiuje drzewo `z` do `na` według `los`. Plik, który zniknął w trakcie (żywy Jarvo pracuje), pomija.
    fn kopiuj(z: &Path, na: &Path, rel: &Path, k: &mut Kopia, los: &dyn Fn(&Path, bool) -> Los) -> Result<(), Blad> {
        utworz(na)?;
        for wpis in fs::read_dir(z).map_err(|e| Blad::systemu(e, z))?.flatten() {
            przerwij()?;
            let (zrodlo, cel, rel) = (wpis.path(), na.join(wpis.file_name()), rel.join(wpis.file_name()));
            let Ok(meta) = fs::symlink_metadata(&zrodlo) else {
                continue;
            };
            let typ = meta.file_type();
            if typ.is_symlink() {
                if los(&rel, false) == Los::Kopiuj
                    && let Ok(dokad) = fs::read_link(&zrodlo)
                {
                    std::os::unix::fs::symlink(dokad, &cel).map_err(|e| Blad::systemu(e, &cel))?;
                }
                continue;
            }
            if typ.is_socket() || typ.is_fifo() {
                continue;
            }
            match los(&rel, typ.is_dir()) {
                Los::Kopiuj if typ.is_dir() => kopiuj(&zrodlo, &cel, &rel, k, los)?,
                Los::Pusty => utworz(&cel)?,
                Los::Podepnij => {
                    utworz(&cel)?;
                    k.podpiecia.push((zrodlo, false));
                }
                Los::Klucz(zapis) => {
                    fs::write(&cel, "").map_err(|e| Blad::systemu(e, &cel))?;
                    k.podpiecia.push((zrodlo, zapis));
                }
                Los::Pomin => {}
                Los::Kopiuj | Los::Baza
                    if meta.len() > MAKS_PLIK && !BAZY_HISTORII.iter().any(|b| rel.ends_with(b)) =>
                {
                    k.za_duze.push(rel);
                }
                Los::Baza => {
                    kopiuj_baze(&zrodlo, &cel)?;
                    k.pliki += 1;
                    k.bajty += meta.len();
                }
                Los::Kopiuj => match fs::copy(&zrodlo, &cel) {
                    Ok(n) => {
                        // indeks i lustro pamięci poznają zmianę po czasie pliku: z nowym czasem przebudowałyby wszystko
                        if let (Ok(czas), Ok(plik)) = (meta.modified(), fs::File::options().append(true).open(&cel)) {
                            let _ = plik.set_modified(czas);
                        }
                        k.pliki += 1;
                        k.bajty += n;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(Blad::systemu(e, &zrodlo)),
                },
            }
        }
        Ok(())
    }

    /// Tury, które w chwili kopii trwały u żywego Jarva, w kopii są przerwane: piaskownica nie wykona ich drugi raz.
    fn przerwij_tury(rozmowy: &Path) -> Result<(), Blad> {
        if !rozmowy.is_file() {
            return Ok(());
        }
        let miejsca = vec!["?"; STANY_KONCOWE.len()].join(",");
        Connection::open(rozmowy)
            .and_then(|db| {
                db.execute(
                    &format!("UPDATE przebiegi SET stan = 'przerwane' WHERE stan NOT IN ({miejsca})"),
                    params_from_iter(STANY_KONCOWE),
                )
            })
            .map(drop)
            .map_err(|e| zle(format!("{}: {e}", rozmowy.display())))
    }

    /// Katalog piaskownicy: własna blokada mówi, że właściciel żyje, a `Drop` kasuje całość.
    struct Miejsce {
        katalog: PathBuf,
        _blokada: Blokada,
    }

    impl Miejsce {
        fn nowe() -> Result<Self, Blad> {
            let mut los = [0u8; 6];
            getrandom::getrandom(&mut los).map_err(|e| zle(e.to_string()))?;
            let hex: String = los.iter().map(|b| format!("{b:02x}")).collect();
            let katalog = Path::new(KATALOG).join(format!("{PRZEDROSTEK}{hex}"));
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&katalog)
                .map_err(|e| Blad::systemu(e, &katalog))?;
            let blokada = Zamek::new(&katalog.join("zamek"), false).zajmij(&mut || Ok(()))?;
            Ok(Miejsce {
                katalog,
                _blokada: blokada,
            })
        }
    }

    impl Drop for Miejsce {
        fn drop(&mut self) {
            skasuj(&self.katalog);
        }
    }

    /// Kasuje kopię. Ponawia, bo ostatnie procesy piaskownicy mogły jeszcze dopisać plik.
    fn skasuj(p: &Path) {
        for _ in 0..20 {
            if usun_drzewo::<Blad>(p, Prawa::Zachowaj, &mut || Ok(())).is_ok() || !p.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        eprintln!(
            "piaskownica: nie skasowałem {}; zrobi to następne uruchomienie",
            p.display()
        );
    }

    /// Kopie po procesach, których już nie ma (kill -9, restart komputera).
    fn posprzataj_porzucone() {
        for p in fs::read_dir(KATALOG).into_iter().flatten().flatten().map(|w| w.path()) {
            if system::nazwa(&p).to_string_lossy().starts_with(PRZEDROSTEK)
                && let Ok(blokada) = Zamek::new(&p.join("zamek"), false).zajmij(&mut || Ok(()))
            {
                skasuj(&p);
                drop(blokada);
            }
        }
    }

    // --------------------------------------------------------------------------------------------- sieć

    fn przelej(mut z: impl Read, mut na: impl Write) {
        let _ = io::copy(&mut z, &mut na);
    }

    /// Dwa kierunki naraz; koniec jednego zamyka zapis drugiego.
    fn polacz_tcp_unix(a: TcpStream, b: UnixStream) {
        let (Ok(a2), Ok(b2)) = (a.try_clone(), b.try_clone()) else {
            return;
        };
        let watek = thread::spawn(move || {
            przelej(&a2, &b2);
            let _ = b2.shutdown(Shutdown::Write);
        });
        przelej(&b, &a);
        let _ = a.shutdown(Shutdown::Write);
        let _ = watek.join();
    }

    fn dozwolony(host: &str, dodatkowe: &[String]) -> bool {
        let host = host.trim_end_matches('.').to_lowercase();
        DOSTAWCY
            .iter()
            .copied()
            .chain(dodatkowe.iter().map(String::as_str))
            .any(|d| host == d || host.strip_suffix(d).is_some_and(|r| r.ends_with('.')))
    }

    type Odmowy = Arc<Mutex<BTreeMap<String, usize>>>;

    /// Jedno połączenie pośrednika: `CONNECT host:443` do dostawcy modeli, wszystko inne 403.
    fn wyjscie(mut klient: UnixStream, dodatkowe: &[String], odmowy: &Odmowy) {
        let mut naglowek = Vec::new();
        let mut bajt = [0u8];
        while !naglowek.ends_with(b"\r\n\r\n") {
            if naglowek.len() > 16_384 || !matches!(klient.read(&mut bajt), Ok(1)) {
                return;
            }
            naglowek.push(bajt[0]);
        }
        let linia = String::from_utf8_lossy(&naglowek);
        let mut pola = linia.split_whitespace();
        let (metoda, adres) = (pola.next().unwrap_or_default(), pola.next().unwrap_or_default());
        let cel = match (metoda, adres.rsplit_once(':')) {
            ("CONNECT", Some((host, "443"))) if dozwolony(host, dodatkowe) => TcpStream::connect(adres),
            _ => {
                let nazwa = adres
                    .split("://")
                    .last()
                    .unwrap_or(adres)
                    .split('/')
                    .next()
                    .unwrap_or(adres);
                *odmowy
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(nazwa.to_owned())
                    .or_default() += 1;
                let _ = klient.write_all(b"HTTP/1.1 403 Piaskownica\r\nContent-Length: 0\r\n\r\n");
                return;
            }
        };
        match cel {
            Ok(serwer) => {
                if klient.write_all(b"HTTP/1.1 200 OK\r\n\r\n").is_ok() {
                    polacz_tcp_unix(serwer, klient);
                }
            }
            Err(_) => {
                let _ = klient.write_all(b"HTTP/1.1 502 Brak polaczenia\r\nContent-Length: 0\r\n\r\n");
            }
        }
    }

    fn sluchaj_unix(p: &Path, obsluga: impl Fn(UnixStream) + Send + Sync + 'static) -> Result<(), Blad> {
        let gniazdo = UnixListener::bind(p).map_err(|e| Blad::systemu(e, p))?;
        let obsluga = Arc::new(obsluga);
        thread::spawn(move || {
            for s in gniazdo.incoming().flatten() {
                let obsluga = Arc::clone(&obsluga);
                thread::spawn(move || obsluga(s));
            }
        });
        Ok(())
    }

    /// Port na 127.0.0.1, którego połączenia idą do gniazda `cel`.
    fn sluchaj_tcp(port: u16, cel: PathBuf) -> Result<(), Blad> {
        let gniazdo = TcpListener::bind(("127.0.0.1", port)).map_err(|e| zle(format!("port {port}: {e}")))?;
        thread::spawn(move || {
            for s in gniazdo.incoming().flatten() {
                let cel = cel.clone();
                thread::spawn(move || {
                    if let Ok(u) = UnixStream::connect(cel) {
                        polacz_tcp_unix(s, u);
                    }
                });
            }
        });
        Ok(())
    }

    // --------------------------------------------------------------------------------------------- wewnątrz

    fn panel_odpowiada(port: u16) -> bool {
        let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
            return false;
        };
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut odp = [0u8; 12];
        s.write_all(format!("GET /jarvo HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes())
            .and_then(|()| s.read_exact(&mut odp))
            .is_ok_and(|()| odp.ends_with(b"200"))
    }

    /// Pierwszy proces piaskownicy: pośrednik wyjścia, usługi Jarva i polecenie. `argv`: gniazda, porty z zewnątrz po
    /// przecinku, port panelu albo `-`, program usług, polecenie.
    fn wewnatrz(argv: &[String]) -> Result<i32, Blad> {
        let [gniazda, porty, port, jarvo, polecenie @ ..] = argv else {
            return Err(zle("wejście wewnętrzne bez argumentów"));
        };
        let gniazda = Path::new(gniazda);
        sluchaj_tcp(PORT_WYJSCIA, gniazda.join("wyjscie"))?;
        for p in porty.split(',').filter_map(|p| p.parse().ok()) {
            sluchaj_tcp(p, gniazda.join(format!("port-{p}")))?;
        }
        let mut serwis = None;
        if let Ok(port) = port.parse::<u16>() {
            sluchaj_unix(&gniazda.join("panel"), move |u| {
                if let Ok(t) = TcpStream::connect(("127.0.0.1", port)) {
                    polacz_tcp_unix(t, u);
                }
            })?;
            let mut dziecko = Command::new(jarvo)
                .arg("serwis")
                .env("JARVO_PANEL_PORT", port.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .map_err(|e| Blad::systemu(e, Path::new(jarvo)))?;
            let start = Instant::now();
            while !panel_odpowiada(port) {
                if let Ok(Some(status)) = dziecko.try_wait() {
                    return Err(zle(format!(
                        "usługi Jarva zakończyły się przy starcie (kod {})",
                        proces::kod(status)
                    )));
                }
                if start.elapsed() > START_PANELU {
                    return Err(zle(format!("panel nie odpowiedział w {} s", START_PANELU.as_secs())));
                }
                thread::sleep(Duration::from_millis(300));
            }
            eprintln!(
                "piaskownica: panel http://127.0.0.1:{port}/jarvo ({:.0} s)",
                start.elapsed().as_secs_f64()
            );
            serwis = Some(dziecko);
        }
        let status = match (polecenie, &mut serwis) {
            ([program, argumenty @ ..], _) => Command::new(program)
                .args(argumenty)
                .status()
                .map_err(|e| Blad::systemu(e, Path::new(program)))?,
            ([], Some(dziecko)) => dziecko.wait().map_err(Blad::bez_sciezki)?,
            ([], None) => return Err(zle("brak polecenia")),
        };
        Ok(proces::kod(status)) // z tym procesem jądro kończy całą piaskownicę, więc usług nie trzeba zatrzymywać
    }

    // --------------------------------------------------------------------------------------------- na zewnątrz

    extern "C" fn na_sygnal(_: libc::c_int) {
        PRZERWANE.store(true, Ordering::Relaxed);
    }

    fn argumenty_bwrap(
        u: &Uklad,
        m: &Path,
        kopia: &Kopia,
        o: &Opcje,
        baza: Option<&Uklad>,
    ) -> Result<Vec<OsString>, Blad> {
        // SAFETY: getuid nie ma argumentów i zawsze się udaje.
        let uid = unsafe { libc::getuid() };
        let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;
        let mut a: Vec<OsString> = Vec::new();
        let mut dodaj = |czesci: &[&dyn AsRef<std::ffi::OsStr>]| a.extend(czesci.iter().map(|c| c.as_ref().to_owned()));
        dodaj(&[&"--ro-bind", &"/", &"/", &"--dev", &"/dev", &"--proc", &"/proc"]);
        dodaj(&[&"--tmpfs", &"/tmp", &"--tmpfs", &"/var/tmp", &"--tmpfs", &"/run"]);
        dodaj(&[&"--perms", &"0700", &"--dir", &format!("/run/user/{uid}")]);
        dodaj(&[&"--ro-bind", &exe, &"/run/jarvo-piaskownica"]);
        if let Some(b) = baza {
            zaslon_dom(u, &mut dodaj)?;
            dodaj(&[&"--ro-bind", &b.build, &u.build]);
        }
        if u.program.is_dir() {
            // programy bez kopiowania; to, co proces do nich dopisze, zostaje w pamięci piaskownicy
            dodaj(&[&"--overlay-src", &u.program, &"--tmp-overlay", &u.program]);
        }
        for (nazwa, cel) in [
            ("dane", &u.dane),
            ("stan", &u.stan),
            ("logi", &u.logi),
            ("cache", &u.cache),
        ] {
            if cel.is_dir() || baza.is_some() {
                dodaj(&[&"--bind", &m.join(nazwa), cel]);
            }
        }
        for (p, zapis) in &kopia.podpiecia {
            dodaj(&[if *zapis { &"--bind" } else { &"--ro-bind" }, p, p]);
        }
        dodaj(&[&"--bind", &m.join("gniazda"), &m.join("gniazda")]);
        for p in &o.zapis {
            dodaj(&[&"--bind", p, p]);
        }
        dodaj(&[
            &"--unshare-net",
            &"--unshare-pid",
            &"--unshare-ipc",
            &"--die-with-parent",
        ]);
        let port = o.serwis.map_or_else(|| "-".to_owned(), |p| p.to_string());
        let porty: Vec<String> = o.porty.iter().map(u16::to_string).collect();
        let jarvo = u.program.join("app").join("current").join("bin").join("jarvo");
        dodaj(&[
            &"--",
            &"/run/jarvo-piaskownica",
            &"skrypt",
            &"piaskownica",
            &WEWNATRZ,
            &m.join("gniazda"),
            &porty.join(","),
            &port,
            &jarvo,
        ]);
        a.extend(o.polecenie.iter().map(OsString::from));
        Ok(a)
    }

    /// Katalog domowy i korzeń instalacji puste: w czystej piaskownicy nie widać żadnego pliku użytkownika.
    fn zaslon_dom(u: &Uklad, dodaj: &mut dyn FnMut(&[&dyn AsRef<std::ffi::OsStr>])) -> Result<(), Blad> {
        let dom = system::dom()?;
        dodaj(&[&"--tmpfs", &dom]);
        if !u.root.starts_with(&dom) {
            dodaj(&[&"--tmpfs", &u.root]);
        }
        Ok(())
    }

    /// Świeża flota z kodu instalacji w `katalog` (dane, stan, build): budowana raz na wersję kodu, tymi samymi krokami co
    /// instalator (`jarvo agent wdroz`), na pustych danych i bez nakładki właściciela.
    fn czysta_baza(u: &Uklad, katalog: &Path) -> Result<Uklad, Blad> {
        let k = |nazwa: &str| katalog.join(nazwa);
        let baza = Uklad::z_pol([
            katalog.to_path_buf(),
            u.program.clone(),
            k("dane"),
            k("stan"),
            k("logi"),
            k("cache"),
            k("build"),
        ]);
        let app = u.program.join("app").join("current");
        let wersja = fs::canonicalize(&app).map_err(|e| Blad::systemu(e, &app))?;
        let wersja = system::nazwa(&wersja).to_string_lossy().into_owned();
        // niżej znikają podkatalogi o zwykłych nazwach (`build`, `dane`), więc katalog musi być nasz albo pusty
        let pusty = fs::read_dir(katalog).map_or(true, |mut d| d.next().is_none());
        if !pusty && !k("zamek").exists() {
            return Err(zle(format!(
                "--czysto {}: w tym katalogu są już inne pliki. Podaj pusty albo nowy katalog. / \
                 This folder already has other files in it. Give an empty or a new one.",
                katalog.display()
            )));
        }
        utworz(katalog)?;
        let _blokada = Zamek::new(&k("zamek"), true).zajmij(&mut || Ok(()))?;
        if fs::read_to_string(k("gotowe")).is_ok_and(|g| g == wersja) {
            return Ok(baza);
        }
        eprintln!("piaskownica: buduję czystą flotę z kodu {wersja} w {}", katalog.display());
        let _ = fs::remove_file(k("gotowe"));
        for nazwa in ["dane", "stan", "build"] {
            if k(nazwa).is_dir() {
                usun_drzewo::<Blad>(&k(nazwa), Prawa::Zachowaj, &mut || Ok(()))?;
            }
        }
        for nazwa in ["dane", "stan", "logi", "cache", "build"] {
            utworz(&k(nazwa))?;
        }
        // ścieżki programów i pobrane źródła skilli są z tej instalacji; bez kluczy i ustawień właściciela
        let zwykle = |rel: &Path, _| match system::nazwa(rel).to_string_lossy() {
            n if n.contains(".lock") => Los::Pomin,
            _ => Los::Kopiuj,
        };
        for nazwa in ["narzedzia.json", "srodowisko.json"] {
            let p = u.stan.join(nazwa);
            fs::copy(&p, k("stan").join(nazwa)).map_err(|e| Blad::systemu(e, &p))?;
        }
        for (z, na) in [
            (u.stan.join("hermes-pm"), k("stan").join("hermes-pm")),
            (u.cache.join("build"), k("cache").join("build")),
        ] {
            if z.is_dir() && !na.is_dir() {
                kopiuj(&z, &na, Path::new(""), &mut Kopia::default(), &zwykle)?;
            }
        }
        let mut a: Vec<OsString> = Vec::new();
        let mut dodaj = |czesci: &[&dyn AsRef<std::ffi::OsStr>]| a.extend(czesci.iter().map(|c| c.as_ref().to_owned()));
        dodaj(&[&"--ro-bind", &"/", &"/", &"--dev", &"/dev", &"--proc", &"/proc", &"--tmpfs", &"/tmp"]);
        zaslon_dom(u, &mut dodaj)?;
        dodaj(&[&"--overlay-src", &u.program, &"--tmp-overlay", &u.program]);
        for (z, na) in [
            (&baza.dane, &u.dane),
            (&baza.stan, &u.stan),
            (&baza.logi, &u.logi),
            (&baza.cache, &u.cache),
            (&baza.build, &u.build),
        ] {
            dodaj(&[&"--bind", z, na]);
        }
        dodaj(&[&"--unshare-pid", &"--unshare-ipc", &"--die-with-parent", &"--"]);
        dodaj(&[&app.join("bin").join("jarvo"), &"agent", &"wdroz"]);
        let dziennik = fs::File::create(k("budowa.log")).map_err(|e| Blad::systemu(e, &k("budowa.log")))?;
        let mut cmd = Command::new("bwrap");
        cmd.args(a).stdout(dziennik.try_clone().map_err(Blad::bez_sciezki)?).stderr(dziennik);
        srodowisko_czyste(&mut cmd, u);
        let kod = czekaj(&mut cmd.spawn().map_err(|e| Blad::systemu(e, Path::new("bwrap")))?)?;
        if kod != 0 {
            return Err(zle(format!(
                "czysta flota nie powstała (kod {kod}), dziennik: {}",
                k("budowa.log").display()
            )));
        }
        fs::write(k("gotowe"), &wersja).map_err(|e| Blad::systemu(e, &k("gotowe")))?;
        Ok(baza)
    }

    /// Ze środowiska właściciela zostają tylko nazwy, bez których programy nie działają, a zmienne Jarva są z instalacji.
    fn srodowisko_czyste(cmd: &mut Command, u: &Uklad) {
        cmd.env_clear();
        for n in ["HOME", "PATH", "LANG", "LC_ALL", "TERM", "TZ", "USER"] {
            if let Some(w) = std::env::var_os(n) {
                cmd.env(n, w);
            }
        }
        let jarva = fs::read_to_string(u.stan.join("srodowisko.json")).unwrap_or_default();
        if let Ok(serde_json::Value::Object(zmienne)) = serde_json::from_str(&jarva) {
            for (n, w) in zmienne.iter().filter(|(n, _)| n.as_str() != "PATH") {
                if let Some(w) = w.as_str() {
                    cmd.env(n, w);
                }
            }
        }
        cmd.env("JARVO_ROOT", &u.root);
    }

    fn czekaj(dziecko: &mut Child) -> Result<i32, Blad> {
        loop {
            if let Some(status) = dziecko.try_wait().map_err(Blad::bez_sciezki)? {
                return Ok(proces::kod(status));
            }
            if PRZERWANE.load(Ordering::Relaxed) {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Ok(130);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn na_zewnatrz(o: &Opcje) -> Result<i32, Blad> {
        for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: obsługa tylko ustawia flagę atomową, co wolno w sygnale.
            unsafe { libc::signal(s, na_sygnal as *const () as libc::sighandler_t) };
        }
        let u = sciezki::uklad(&Proces)?;
        if !u.jarvo_dane().is_dir() {
            return Err(zle(format!("nie ma instalacji Jarva w {}", u.root.display())));
        }
        posprzataj_porzucone();
        let baza = o.czysto.as_deref().map(|k| czysta_baza(&u, k)).transpose()?;
        let zrodlo = baza.as_ref().unwrap_or(&u);
        let start = Instant::now();
        let m = Miejsce::nowe()?;
        for nazwa in ["gniazda", "logi", "cache"] {
            utworz(&m.katalog.join(nazwa))?;
        }
        let mut kopia = Kopia::default();
        let dane = m.katalog.join("dane");
        kopiuj(&zrodlo.dane, &dane, Path::new(""), &mut kopia, &|rel, katalog| {
            match los(rel, katalog, o.historia) {
                // klucze czystej floty są jej własne, wymyślone przy budowie
                Los::Klucz(_) if baza.is_some() => Los::Kopiuj,
                los => los,
            }
        })?;
        przerwij_tury(&dane.join("jarvo").join("state").join("rozmowy.db"))?;
        if zrodlo.stan.is_dir() {
            // stan nadzorcy opisuje żywe procesy, a jego klucz otwiera żywe gniazdo
            kopiuj(
                &zrodlo.stan,
                &m.katalog.join("stan"),
                Path::new(""),
                &mut kopia,
                &|rel, _| {
                    let nazwa = system::nazwa(rel).to_string_lossy();
                    let zywy = ["nadzorca", "gateway-locks", "telefon-zadania"]
                        .iter()
                        .any(|n| nazwa.starts_with(n));
                    if zywy || nazwa.contains(".lock") {
                        Los::Pomin
                    } else {
                        Los::Kopiuj
                    }
                },
            )?;
        }
        eprintln!(
            "piaskownica: kopia {} MB, {} plików, {:.1} s{}",
            kopia.bajty >> 20,
            kopia.pliki,
            start.elapsed().as_secs_f64(),
            if kopia.za_duze.is_empty() {
                String::new()
            } else {
                format!("; bez plików ponad {} MB: {}", MAKS_PLIK >> 20, kopia.za_duze.len())
            }
        );
        let przed = if o.kontrola {
            Some(crate::przyrost::migawka(&dane)?)
        } else {
            None
        };
        let odmowy = Odmowy::default();
        let (hosty, odmowy2) = (o.hosty.clone(), Arc::clone(&odmowy));
        sluchaj_unix(&m.katalog.join("gniazda").join("wyjscie"), move |s| {
            wyjscie(s, &hosty, &odmowy2)
        })?;
        if let Some(port) = o.serwis {
            sluchaj_tcp(port, m.katalog.join("gniazda").join("panel"))?;
        }
        for &port in &o.porty {
            sluchaj_unix(&m.katalog.join("gniazda").join(format!("port-{port}")), move |u| {
                if let Ok(t) = TcpStream::connect(("127.0.0.1", port)) {
                    polacz_tcp_unix(t, u);
                }
            })?;
        }
        let mut cmd = Command::new("bwrap");
        cmd.args(argumenty_bwrap(&u, &m.katalog, &kopia, o, baza.as_ref())?);
        if baza.is_some() {
            srodowisko_czyste(&mut cmd, &u);
        }
        for (nazwa, _) in std::env::vars_os() {
            // piaskownica nie jest dalszym ciągiem sesji ani karty, z której ją uruchomiono
            let n = nazwa.to_string_lossy();
            if [
                "HERMES_KANBAN_",
                "HERMES_SESSION_",
                "DBUS_",
                "SSH_AUTH",
                "INVOCATION_ID",
            ]
            .iter()
            .any(|p| n.starts_with(p))
            {
                cmd.env_remove(&nazwa);
            }
        }
        let posrednik = format!("http://127.0.0.1:{PORT_WYJSCIA}");
        for nazwa in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            cmd.env(nazwa, &posrednik).env(nazwa.to_lowercase(), &posrednik);
        }
        for nazwa in ["NO_PROXY", "no_proxy"] {
            cmd.env(nazwa, "127.0.0.1,localhost,::1");
        }
        let mut sciezka = u.bin_floty().into_os_string();
        if let Some(p) = std::env::var_os("PATH") {
            sciezka.push(":");
            sciezka.push(p);
        }
        cmd.env("PATH", sciezka).env("TMPDIR", "/tmp");
        cmd.env("PYTHONDONTWRITEBYTECODE", "1").env("JARVO_PIASKOWNICA", "1");
        przerwij()?;
        let kod = czekaj(&mut cmd.spawn().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => zle("brak programu bwrap (pakiet bubblewrap)"),
            _ => Blad::systemu(e, Path::new("bwrap")),
        })?)?;
        let odmowy = odmowy.lock().unwrap_or_else(PoisonError::into_inner);
        if !odmowy.is_empty() {
            let lista: Vec<String> = odmowy.iter().map(|(h, n)| format!("{h} ({n}×)")).collect();
            eprintln!("piaskownica: zatrzymane połączenia: {}", lista.join(", "));
        }
        if let Some(przed) = przed {
            crate::przyrost::pokaz(&przed, &crate::przyrost::migawka(&dane)?);
        }
        Ok(kod)
    }

    const WEWNATRZ: &str = "--wewnatrz";

    pub(crate) fn uruchom(argv: &[String]) -> i32 {
        let wynik = match argv.split_first() {
            Some((a, reszta)) if a == WEWNATRZ => wewnatrz(reszta),
            _ => Opcje::czytaj(argv).and_then(|o| match o {
                Some(o) => na_zewnatrz(&o),
                None => {
                    print!("{POMOC}");
                    Ok(0)
                }
            }),
        };
        match wynik {
            Ok(kod) => kod,
            Err(_) if PRZERWANE.load(Ordering::Relaxed) => 130,
            Err(e) => {
                eprintln!("piaskownica: {e}");
                2
            }
        }
    }

    #[cfg(test)]
    mod testy {
        use super::*;
        use jarvo_fundament::testowe::Katalog;

        #[test]
        fn czysta_flota_nie_kasuje_cudzego_katalogu() {
            let t = Katalog::nowy();
            let program = t.sciezka().join("program");
            fs::create_dir_all(program.join("app/current")).unwrap();
            let pole = |n: &str| t.sciezka().join(n);
            let u = Uklad::z_pol([
                pole("root"),
                program,
                pole("dane"),
                pole("stan"),
                pole("logi"),
                pole("cache"),
                pole("build"),
            ]);
            let projekt = pole("projekt");
            fs::create_dir_all(projekt.join("build")).unwrap();
            fs::write(projekt.join("build/wazne.txt"), "x").unwrap();
            assert!(czysta_baza(&u, &projekt).is_err());
            assert!(projekt.join("build/wazne.txt").is_file(), "cudzy plik zostaje");
            assert!(!projekt.join("dane").exists(), "i nic w nim nie powstaje");
        }

        #[test]
        fn historia_kolejki_i_poswiadczenia_nie_trafiaja_do_kopii() {
            let plik = |p: &str| los(Path::new(p), false, false);
            let katalog = |p: &str| los(Path::new(p), true, false);
            for p in [
                "kanban.db",
                "state.db",
                "profiles/jarvo/state.db",
                "jarvo/state/rozmowy.db",
                "gateway.lock",
                ".env.bak-2",
            ] {
                assert_eq!(plik(p), Los::Pomin, "{p}");
            }
            assert_eq!(los(Path::new("jarvo/state/rozmowy.db"), false, true), Los::Baza);
            assert_eq!(los(Path::new("kanban.db"), false, true), Los::Pomin);
            assert_eq!(plik("jarvo/state/wiedza.db"), Los::Baza);
            for p in [
                "cron",
                "profiles/jarvo/cron",
                "kanban",
                "profiles/jarvo/home",
                "jarvo/konfig",
                "jarvo/state/wiedza-bufor",
            ] {
                assert_eq!(katalog(p), Los::Pusty, "{p}");
            }
            assert_eq!(katalog("profiles/.usuniete"), Los::Pomin);
            assert_eq!(katalog("jarvo/models"), Los::Podepnij);
            for p in [
                "jarvo/knowledge",
                "jarvo/state",
                "profiles/jarvo/memories",
                "profiles/jarvo/skills/cache",
            ] {
                assert_eq!(katalog(p), Los::Kopiuj, "{p}");
            }
            for p in [
                ".env",
                "profiles/jarvo/.env",
                ".jarvo-shared-keys.json",
                "jarvo/state/x.token",
            ] {
                assert_eq!(plik(p), Los::Klucz(false), "{p}");
            }
            assert_eq!(plik("profiles/jarvo/auth.json"), Los::Klucz(true));
        }

        #[test]
        fn wyjscie_tylko_do_dostawcow_modeli() {
            let dodatkowe = ["example.org".to_owned()];
            for h in [
                "api.deepseek.com",
                "openrouter.ai",
                "API.OpenAI.com",
                "example.org",
                "a.example.org",
            ] {
                assert!(dozwolony(h, &dodatkowe), "{h}");
            }
            for h in [
                "api.telegram.org",
                "gmail.googleapis.com",
                "github.com",
                "evilopenrouter.ai",
                "openrouter.ai.evil.com",
                "",
            ] {
                assert!(!dozwolony(h, &dodatkowe), "{h}");
            }
        }

        #[test]
        fn posrednik_odmawia_i_zapisuje_nazwe() {
            let odmowy = Odmowy::default();
            for (zapytanie, nazwa) in [
                ("CONNECT api.telegram.org:443 HTTP/1.1\r\n\r\n", "api.telegram.org:443"),
                ("CONNECT openrouter.ai:25 HTTP/1.1\r\n\r\n", "openrouter.ai:25"),
                (
                    "GET http://example.com/x HTTP/1.1\r\nHost: example.com\r\n\r\n",
                    "example.com",
                ),
            ] {
                let (mut klient, serwer) = UnixStream::pair().unwrap();
                klient.write_all(zapytanie.as_bytes()).unwrap();
                wyjscie(serwer, &[], &odmowy);
                let mut odp = String::new();
                klient.read_to_string(&mut odp).unwrap();
                assert!(odp.starts_with("HTTP/1.1 403 "), "{odp}");
                assert_eq!(odmowy.lock().unwrap()[nazwa], 1);
            }
        }

        #[test]
        fn kopia_z_historia_nie_wykona_cudzych_tur() {
            let t = Katalog::nowy();
            let (z, na) = (t.sciezka().join("z"), t.sciezka().join("na"));
            let stan = z.join("jarvo/state");
            fs::create_dir_all(&stan).unwrap();
            fs::write(z.join(".env"), "KLUCZ=tajne").unwrap();
            let db = Connection::open(stan.join("rozmowy.db")).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE przebiegi (id TEXT, stan TEXT);
                 INSERT INTO przebiegi VALUES ('a', 'gotowe'), ('b', 'pracuje'), ('c', 'kolejka');",
            )
            .unwrap();
            let mut k = Kopia::default();
            kopiuj(&z, &na, Path::new(""), &mut k, &|rel, katalog| los(rel, katalog, true)).unwrap();
            assert_eq!(fs::read_to_string(na.join(".env")).unwrap(), ""); // treść klucza zostaje w żywym pliku
            assert_eq!(k.podpiecia, [(z.join(".env"), false)]);
            let kopia = na.join("jarvo/state/rozmowy.db");
            przerwij_tury(&kopia).unwrap();
            let stany = |db: &Connection| -> String {
                db.query_row(
                    "SELECT group_concat(stan) FROM (SELECT stan FROM przebiegi ORDER BY id)",
                    [],
                    |w| w.get(0),
                )
                .unwrap()
            };
            assert_eq!(stany(&Connection::open(kopia).unwrap()), "gotowe,przerwane,przerwane");
            assert_eq!(stany(&db), "gotowe,pracuje,kolejka");
        }
    }
}
