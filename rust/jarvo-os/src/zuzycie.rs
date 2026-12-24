//! Kto naprawdę zajmuje maszynę: procesor i pamięć z grup systemowych (cgroup v2) i drzewa procesów, przypisane do
//! agenta i zadania (docs/HQ.md „Teraz we flocie: kto, co, czym”).
//!
//! Prawdą jest licznik grupy (`cpu.stat`): obejmuje też procesy, które zdążyły się skończyć między pomiarami.
//! Procesy grupy dzielą go między siebie, a reszta należy do właściciela grupy, więc suma zgadza się z systemem.
//! Właściciela procesu daje kolejno: zgłoszona praca w tle, grupa zadania, plik sesji podagenta omp
//! (`PI_SESSION_FILE`), rodzic, karta i sesja Hermesa, profil. Z otoczenia procesu czytane są tylko te nazwy; reszta
//! bufora przepada w tej samej funkcji.
//!
//! Tylko Linux z cgroup v2; gdzie indziej `Pomiar::nowy()` zwraca `None`, a oś pokazuje prace bez zużycia.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Zużycie wygładzone: tyle sekund ma pamięć średniej (skok jednego pomiaru nie robi z wolnej maszyny zajętej).
const WYGLADZANIE_S: f64 = 15.0;
/// Pamięć procesów czytana co tyle pomiarów; procesor w każdym.
const PAMIEC_CO: u32 = 3;
const POLECENIE_MAKS: usize = 120;
/// Prace, które zaczęły się i skończyły między pomiarami: liczą się do sumy, ale nie wiadomo czyje.
pub const KROTKIE: &str = "j:krotkie";

/// Sesja omp z `sesje.json`: klucz rozmówcy (`op`) i katalog transkryptów.
#[derive(Debug, Clone, PartialEq)]
pub struct Sesja {
    pub klucz: String,
    pub katalog: String,
}

/// Maszyna poza serwerem i napisy, po których poznać polecenie, które na niej pracuje.
#[derive(Debug, Clone, PartialEq)]
pub struct Zdalna {
    pub id: String,
    pub wzory: Vec<String>,
}

/// Skąd wiadomo, czyj jest proces.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reguly {
    pub sesje: Vec<Sesja>,
    /// Jednostka systemd zgłoszonej pracy → jej właściciel (`w:op/123`).
    pub jednostki: HashMap<String, String>,
    /// Główny proces zgłoszonej pracy bez jednostki → jej właściciel.
    pub korzenie: HashMap<i32, String>,
    pub zdalne: Vec<Zdalna>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proces {
    pub pid: i32,
    pub polecenie: String,
    pub cpu: f64,
    pub pamiec: u64,
}

/// Zużycie jednego właściciela: `cpu` w rdzeniach (1,0 = jeden pełny rdzeń), pamięć w bajtach.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Zuzycie {
    pub cpu: f64,
    pub pamiec: u64,
    pub zdalne: BTreeSet<String>,
    /// Najcięższe procesy, od największego zużycia.
    pub procesy: Vec<Proces>,
}

#[derive(Debug, Clone, Default)]
pub struct Obraz {
    pub rdzenie: usize,
    /// Zajęte rdzenie całej maszyny według `/proc/stat`, wygładzone jak zużycie prac.
    pub zajete: f64,
    /// Rdzenie, których gospodarz maszyny wirtualnej teraz nie daje (`steal`): nikt z floty ich nie używa, ale wolne nie są.
    pub zabrane: f64,
    pub pamiec_razem: u64,
    pub pamiec_zajeta: u64,
    /// Jaką część czasu (0 do 1, z ostatnich 10 s) żywy Jarvo czekał na procesor; brak, gdy system tego nie mierzy.
    pub jarvo_czeka: Option<f64>,
    /// Właściciel (`s:op/Nazwa`, `w:op/123`, `karta:t_…`, `sesja:…`, `profil:…`, `silnik`, `j:usługa`, `system`).
    pub prace: BTreeMap<Arc<str>, Zuzycie>,
}

/// Podagent albo sesja z pliku transkryptu: `<katalog>/<sesja>.jsonl` → `s:op`, `<katalog>/<sesja>/<Nazwa>…` → `s:op/Nazwa`.
pub(crate) fn z_pliku_sesji(plik: &str, sesje: &[Sesja]) -> Option<String> {
    sesje.iter().find_map(|s| {
        let reszta = plik.strip_prefix(s.katalog.trim_end_matches('/'))?.strip_prefix('/')?;
        Some(match reszta.split_once('/') {
            None => format!("s:{}", s.klucz),
            Some((_, podagent)) => {
                let nazwa = podagent.split('/').next().unwrap_or(podagent);
                format!("s:{}/{}", s.klucz, nazwa.strip_suffix(".jsonl").unwrap_or(nazwa))
            }
        })
    })
}

/// `hermes-worker-kanban-t_092f0509-run-331.scope` → `t_092f0509`.
fn karta_z_jednostki(jednostka: &str) -> Option<&str> {
    let reszta = jednostka.strip_prefix("hermes-worker-kanban-")?;
    Some(&reszta[..reszta.find("-run-")?])
}

/// Polecenie do pokazania: program bez katalogu i to, co mówi, co robi (bez flag powłoki i ścieżek przed nazwą).
fn skrot_polecenia(argi: &[&str]) -> String {
    const POWLOKI: [&str; 12] = [
        "bash", "sh", "dash", "zsh", "env", "nice", "timeout", "setsid", "python", "python3", "node", "bwrap",
    ];
    let slowa: Vec<&str> = argi
        .iter()
        .flat_map(|a| a.split_whitespace())
        .map(|s| {
            if s.starts_with('/') {
                s.rsplit('/').next().unwrap_or(s)
            } else {
                s
            }
        })
        .filter(|s| !s.is_empty())
        .collect();
    let od = slowa
        .iter()
        .position(|s| !POWLOKI.contains(s) && !s.starts_with('-') && !s.contains('=') && s.parse::<f64>().is_err())
        .unwrap_or(0);
    slowa[od.min(slowa.len())..]
        .join(" ")
        .chars()
        .take(POLECENIE_MAKS)
        .collect()
}

#[cfg(target_os = "linux")]
pub use linux::{Pomiar, podagent_procesu};

#[cfg(not(target_os = "linux"))]
pub fn podagent_procesu(_pid: i32, _sesje: &[Sesja]) -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct Pomiar;

#[cfg(not(target_os = "linux"))]
impl Pomiar {
    pub fn nowy() -> Option<Self> {
        None
    }

    pub fn zmierz(&mut self, _reguly: &Reguly) -> Option<Obraz> {
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    #[derive(Debug)]
    struct Znany {
        start: u64,
        rodzic: i32,
        nazwa: String,
        kto: Arc<str>,
        /// Prowadzi wielu agentów naraz (omp, brama Hermesa): czas skończonych dzieci nie jest jego.
        wspolny: bool,
        pracownik: bool,
        grupa: usize,
        wlasne: u64,
        dzieci: u64,
        cpu: f64,
        pamiec: u64,
        polecenie: String,
        zdalna: Option<usize>,
        runda: u32,
    }

    /// Sam fakt o procesie z otoczenia: czyja to sesja, karta, profil.
    #[derive(Debug, Default)]
    struct Otoczenie {
        sesja_omp: Option<String>,
        karta: Option<String>,
        sesja: Option<String>,
        profil: Option<String>,
    }

    #[derive(Debug)]
    struct Grupa {
        sciezka: PathBuf,
        jednostka: String,
        zuzyte_us: u64,
        runda: u32,
        /// Właściciel z ostatniego pomiaru, w którym grupa żyła.
        kto: Option<Arc<str>>,
    }

    struct Stat<'a> {
        nazwa: &'a str,
        rodzic: i32,
        wlasne: u64,
        dzieci: u64,
        start: u64,
    }

    fn stat_procesu(tekst: &str) -> Option<Stat<'_>> {
        let (od, konc) = (tekst.find('(')?, tekst.rfind(')')?);
        let mut pola = tekst.get(konc + 2..)?.split(' ').skip(1);
        let rodzic = pola.next()?.parse().ok()?;
        let mut pola = pola.skip(9);
        let mut liczba = || pola.next()?.parse::<u64>().ok();
        let (utime, stime, cutime, cstime) = (liczba()?, liczba()?, liczba()?, liczba()?);
        Some(Stat {
            nazwa: &tekst[od + 1..konc],
            rodzic,
            wlasne: utime + stime,
            dzieci: cutime + cstime,
            start: pola.nth(4)?.parse().ok()?,
        })
    }

    #[derive(Debug)]
    pub struct Pomiar {
        /// Grupy tego użytkownika (`…/user.slice/user-1000.slice`); reszta maszyny to `system`.
        korzen: PathBuf,
        wlasna: String,
        procesy: HashMap<i32, Znany>,
        grupy: Vec<Grupa>,
        zuzycie: HashMap<Arc<str>, f64>,
        zajete: f64,
        zabrane: f64,
        zegar: [u64; 3],
        korzen_us: u64,
        kiedy: Option<Instant>,
        runda: u32,
        takt: f64,
        strona: u64,
        rdzenie: usize,
        reguly: Reguly,
        bufor: String,
    }

    const CGROUP: &str = "/sys/fs/cgroup";

    fn czytaj(plik: impl AsRef<Path>, bufor: &mut String) -> Option<&str> {
        bufor.clear();
        File::open(plik).ok()?.read_to_string(bufor).ok()?;
        Some(bufor)
    }

    fn zuzyte_us(grupa: &Path, bufor: &mut String) -> Option<u64> {
        czytaj(grupa.join("cpu.stat"), bufor)?
            .lines()
            .find_map(|l| l.strip_prefix("usage_usec "))?
            .parse()
            .ok()
    }

    /// Takty zajęte, zabrane przez gospodarza maszyny (`steal`) i wszystkie z `/proc/stat`.
    fn zegar(bufor: &mut String) -> Option<[u64; 3]> {
        let pola: Vec<u64> = czytaj("/proc/stat", bufor)?
            .lines()
            .next()?
            .split_whitespace()
            .skip(1)
            .take(8)
            .filter_map(|x| x.parse().ok())
            .collect();
        let razem: u64 = pola.iter().sum();
        let zabrane = *pola.get(7).unwrap_or(&0);
        Some([razem - pola.get(3)? - pola.get(4)? - zabrane, zabrane, razem])
    }

    /// Rdzenie maszyny, a nie te, których wolno użyć temu procesowi (`available_parallelism` liczy limity grupy).
    fn rdzenie(bufor: &mut String) -> Option<usize> {
        let n = czytaj("/proc/stat", bufor)?
            .lines()
            .skip(1)
            .take_while(|l| l.starts_with("cpu"))
            .count();
        (n > 0).then_some(n)
    }

    fn pamiec(bufor: &mut String) -> Option<(u64, u64)> {
        let tekst = czytaj("/proc/meminfo", bufor)?;
        let kb = |nazwa: &str| -> Option<u64> {
            let l = tekst.lines().find_map(|l| l.strip_prefix(nazwa))?;
            Some(l.trim().trim_end_matches(" kB").parse::<u64>().ok()? * 1024)
        };
        let razem = kb("MemTotal:")?;
        Some((razem, razem.saturating_sub(kb("MemAvailable:")?)))
    }

    /// `some avg10=1.60 …` z `cpu.pressure` grupy: część czasu, w której coś w niej czekało na procesor.
    fn cisnienie(grupa: &Path, bufor: &mut String) -> Option<f64> {
        let l = czytaj(grupa.join("cpu.pressure"), bufor)?.lines().next()?;
        let v: f64 = l.strip_prefix("some avg10=")?.split(' ').next()?.parse().ok()?;
        Some(v / 100.0)
    }

    impl Otoczenie {
        fn procesu(pid: i32) -> Self {
            let mut o = Otoczenie::default();
            let Ok(surowe) = fs::read(format!("/proc/{pid}/environ")) else {
                return o;
            };
            for zmienna in surowe.split(|b| *b == 0) {
                let po = |nazwa: &[u8]| -> Option<String> {
                    let v = std::str::from_utf8(zmienna.strip_prefix(nazwa)?).ok()?.trim();
                    (!v.is_empty()).then(|| v.to_owned())
                };
                if let Some(v) = po(b"PI_SESSION_FILE=") {
                    o.sesja_omp = Some(v);
                } else if let Some(v) = po(b"HERMES_KANBAN_TASK=") {
                    o.karta = Some(v);
                } else if let Some(v) = po(b"HERMES_SESSION_ID=") {
                    o.sesja = Some(v);
                } else if let Some(v) = po(b"HERMES_HOME=") {
                    o.profil = v
                        .rsplit_once("/profiles/")
                        .map(|(_, p)| p.trim_end_matches('/').to_owned());
                }
            }
            o
        }
    }

    /// Podagent albo sesja omp, z której ruszył proces.
    pub fn podagent_procesu(pid: i32, sesje: &[Sesja]) -> Option<String> {
        z_pliku_sesji(&Otoczenie::procesu(pid).sesja_omp?, sesje)
    }

    /// Właściciel, którego nie przebija nic z otoczenia procesu poniżej.
    fn konkretny(kto: &str) -> bool {
        ["w:", "s:", "karta:", "sesja:"].iter().any(|p| kto.starts_with(p))
    }

    impl Pomiar {
        pub fn nowy() -> Option<Self> {
            let wlasna = fs::read_to_string("/proc/self/cgroup").ok()?;
            let wlasna = wlasna.lines().find_map(|l| l.strip_prefix("0::"))?.to_owned();
            // SAFETY: getuid i sysconf nie mają warunków wstępnych i nie dotykają pamięci wywołującego.
            let (uid, takt, strona) = unsafe {
                (
                    libc::getuid(),
                    libc::sysconf(libc::_SC_CLK_TCK),
                    libc::sysconf(libc::_SC_PAGESIZE),
                )
            };
            let uzytkownika = PathBuf::from(format!("{CGROUP}/user.slice/user-{uid}.slice"));
            let korzen = if uzytkownika.is_dir() {
                uzytkownika
            } else {
                PathBuf::from(CGROUP)
            };
            let mut bufor = String::new();
            zuzyte_us(&korzen, &mut bufor)?;
            Some(Pomiar {
                korzen,
                wlasna,
                procesy: HashMap::new(),
                grupy: Vec::new(),
                zuzycie: HashMap::new(),
                zajete: 0.0,
                zabrane: 0.0,
                zegar: [0; 3],
                korzen_us: 0,
                kiedy: None,
                runda: 0,
                takt: takt.max(1) as f64,
                strona: strona.max(1) as u64,
                rdzenie: rdzenie(&mut bufor)?,
                reguly: Reguly::default(),
                bufor,
            })
        }

        /// Grupy z procesami: (numer, procesy, zużycie od poprzedniego pomiaru). Skończona grupa zostawia swój czas
        /// w grupie nadrzędnej, więc reszta grupy nadrzędnej też wraca jako osobna pozycja.
        fn przejdz(&mut self, sciezka: PathBuf, out: &mut Vec<(usize, Vec<i32>, u64)>) -> Option<u64> {
            let teraz_us = zuzyte_us(&sciezka, &mut self.bufor)?;
            let (nr, przyrost) = match self.grupy.iter().position(|g| g.sciezka == sciezka) {
                Some(i) => {
                    let g = &mut self.grupy[i];
                    let d = teraz_us.saturating_sub(g.zuzyte_us);
                    (g.zuzyte_us, g.runda) = (teraz_us, self.runda);
                    (i, d)
                }
                None => {
                    let jednostka = sciezka
                        .iter()
                        .rev()
                        .filter_map(|c| c.to_str())
                        .find(|c| c.ends_with(".service") || c.ends_with(".scope"))
                        .unwrap_or("")
                        .to_owned();
                    self.grupy.push(Grupa {
                        sciezka: sciezka.clone(),
                        jednostka,
                        zuzyte_us: teraz_us,
                        runda: self.runda,
                        kto: None,
                    });
                    // grupa nowa od poprzedniego pomiaru: całe jej zużycie jest z tego okna
                    (self.grupy.len() - 1, if self.runda > 1 { teraz_us } else { 0 })
                }
            };
            let mut w_dzieciach = 0;
            // katalog bez podkatalogów ma dwa dowiązania: nie trzeba go listować
            if fs::metadata(&sciezka).is_ok_and(|m| m.nlink() > 2) {
                for d in fs::read_dir(&sciezka).ok()?.flatten() {
                    if d.file_type().is_ok_and(|t| t.is_dir()) {
                        w_dzieciach += self.przejdz(d.path(), out).unwrap_or(0);
                    }
                }
            }
            let nr = if w_dzieciach > 0 {
                self.po_kim_reszta(nr, &sciezka)
            } else {
                nr
            };
            let pidy: Vec<i32> = czytaj(sciezka.join("cgroup.procs"), &mut self.bufor)
                .map(|t| t.lines().filter_map(|l| l.parse().ok()).collect())
                .unwrap_or_default();
            let reszta = przyrost.saturating_sub(w_dzieciach);
            if !pidy.is_empty() || reszta > 0 {
                out.push((nr, pidy, reszta));
            }
            Some(przyrost)
        }

        /// Reszta grupy nadrzędnej to czas podgrupy, która się właśnie skończyła: idzie na jej konto.
        fn po_kim_reszta(&self, nr: usize, sciezka: &Path) -> usize {
            self.grupy
                .iter()
                .position(|g| g.runda + 1 == self.runda && g.sciezka.parent() == Some(sciezka))
                .unwrap_or(nr)
        }

        /// Właściciel tego, co w grupie zostaje bez procesu.
        fn kto_grupy(&self, nr: usize) -> Arc<str> {
            let g = &self.grupy[nr];
            if let Some(kto) = g.kto.as_ref().filter(|_| g.runda != self.runda) {
                return kto.clone();
            }
            // sama grupa zbiorcza (`app.slice`): praca krótsza niż przerwa między pomiarami
            if g.sciezka.extension().is_some_and(|r| r == "slice") {
                return Arc::from(KROTKIE);
            }
            if let Some(kto) = self.reguly.jednostki.get(&g.jednostka) {
                return Arc::from(kto.as_str());
            }
            if let Some(karta) = karta_z_jednostki(&g.jednostka) {
                return Arc::from(format!("karta:{karta}"));
            }
            if let Some(p) = self
                .procesy
                .values()
                .find(|p| p.grupa == nr && p.wspolny && p.kto.starts_with("s:"))
            {
                return p.kto.clone();
            }
            if g.sciezka.to_string_lossy().ends_with(&self.wlasna) || g.jednostka == "jarvo.service" {
                return Arc::from("silnik");
            }
            Arc::from(if g.jednostka.is_empty() {
                "j:inne".to_owned()
            } else {
                format!("j:{}", g.jednostka)
            })
        }

        fn rozpoznaj(&self, pid: i32, rodzic: i32, grupa: usize, o: &Otoczenie, argi: &[&str]) -> Arc<str> {
            if let Some(kto) = self.reguly.korzenie.get(&pid) {
                return Arc::from(kto.as_str());
            }
            // sam omp sesji: jego otoczenie jest otoczeniem usługi, a nie podagenta
            if let Some(i) = argi.iter().position(|a| *a == "--session-dir")
                && let Some(s) = argi.get(i + 1).and_then(|k| {
                    let k = k.trim_end_matches('/');
                    self.reguly.sesje.iter().find(|s| s.katalog.trim_end_matches('/') == k)
                })
            {
                return Arc::from(format!("s:{}", s.klucz));
            }
            let z_grupy = self.kto_grupy(grupa);
            if z_grupy.starts_with("w:") || z_grupy.starts_with("karta:") {
                return z_grupy;
            }
            let z_rodzica = self.procesy.get(&rodzic).map(|r| r.kto.clone());
            if let Some(k) = z_rodzica.as_ref().filter(|k| k.starts_with("w:")) {
                return k.clone();
            }
            if let Some(k) = o
                .sesja_omp
                .as_deref()
                .and_then(|p| z_pliku_sesji(p, &self.reguly.sesje))
            {
                return Arc::from(k);
            }
            if let Some(k) = z_rodzica.as_ref().filter(|k| konkretny(k)) {
                return k.clone();
            }
            if z_grupy.starts_with("j:") && !z_grupy.starts_with("j:hermes-worker-") {
                return z_grupy;
            }
            if let Some(k) = &o.karta {
                return Arc::from(format!("karta:{k}"));
            }
            if let Some(s) = &o.sesja {
                return Arc::from(format!("sesja:{s}"));
            }
            if let Some(p) = &o.profil {
                return Arc::from(format!("profil:{p}"));
            }
            // rodzic spoza grupy (systemd użytkownika) nic nie mówi o właścicielu
            match self.procesy.get(&rodzic) {
                Some(r) if r.grupa == grupa => r.kto.clone(),
                _ => z_grupy,
            }
        }

        /// Nowy proces albo ten sam po `exec`: polecenie, otoczenie i właściciel. Rodzic musi być już rozpoznany.
        fn poznaj(&mut self, pid: i32, s: &Stat<'_>, grupa: usize) {
            let o = Otoczenie::procesu(pid);
            let surowe = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let tekst = String::from_utf8_lossy(&surowe);
            let argi: Vec<&str> = tekst.split('\0').filter(|a| !a.is_empty()).collect();
            let kto = self.rozpoznaj(pid, s.rodzic, grupa, &o, &argi);
            let ma = |x: &str| argi.contains(&x);
            let omp = ma("--session-dir") || ma("__omp_worker_daemon");
            let brama = ma("hermes_cli.main");
            let pracownik = ma("agent.managed_worker");
            // tunel i samo połączenie nie są pracą na tamtej maszynie
            let tunel = ma("-N") || ma("port-forward") || argi.iter().any(|a| a.contains("w-tle-jednostka"));
            let zdalna = if tunel {
                None
            } else {
                self.reguly
                    .zdalne
                    .iter()
                    .position(|z| z.wzory.iter().any(|w| argi.iter().any(|a| a.contains(w.as_str()))))
            };
            // pracownik Hermesa zna swoją kartę dopiero w procesach, które sam uruchomi
            if (o.karta.is_some() || o.sesja.is_some())
                && let Some(r) = self.procesy.get_mut(&s.rodzic)
                && r.pracownik
                && konkretny(&kto)
            {
                r.kto = kto.clone();
            }
            // proces, którego rodzic już nie żyje, zostaje przy właścicielu znanym z czasu, gdy żył
            let kto = match self.procesy.get(&pid).filter(|p| p.start == s.start) {
                Some(p) if konkretny(&p.kto) && !konkretny(&kto) => p.kto.clone(),
                _ => kto,
            };
            let mut nowy = Znany {
                start: s.start,
                rodzic: s.rodzic,
                nazwa: s.nazwa.to_owned(),
                kto,
                wspolny: omp || brama,
                pracownik,
                grupa,
                wlasne: 0,
                dzieci: 0,
                cpu: 0.0,
                pamiec: 0,
                polecenie: skrot_polecenia(&argi),
                zdalna,
                runda: 0,
            };
            // ten sam proces po `exec` zachowuje liczniki
            if let Some(p) = self.procesy.get(&pid).filter(|p| p.start == s.start) {
                (nowy.wlasne, nowy.dzieci, nowy.cpu, nowy.pamiec) = (p.wlasne, p.dzieci, p.cpu, p.pamiec);
            }
            self.procesy.insert(pid, nowy);
        }

        /// Jeden pomiar. Pierwszy tylko ustawia liczniki: zużycie jest od drugiego.
        pub fn zmierz(&mut self, reguly: &Reguly) -> Option<Obraz> {
            self.runda += 1;
            if self.reguly != *reguly {
                // zgłoszona właśnie praca zmienia właściciela procesów, które już działają
                let zmiana = self.reguly.jednostki != reguly.jednostki
                    || self.reguly.korzenie != reguly.korzenie
                    || self.reguly.sesje != reguly.sesje
                    || self.reguly.zdalne != reguly.zdalne;
                self.reguly = reguly.clone();
                if zmiana {
                    for p in self.procesy.values_mut() {
                        p.nazwa.clear();
                    }
                }
            }
            let teraz = Instant::now();
            let takty = zegar(&mut self.bufor)?;
            let korzen_us = zuzyte_us(Path::new(CGROUP), &mut self.bufor)?;
            let mut grupy = Vec::with_capacity(self.grupy.len() + 4);
            let uzytkownik_us = self.przejdz(self.korzen.clone(), &mut grupy)?;

            // stan procesów; rodzic przed dzieckiem, bo właściciel przechodzi w dół
            let mut stany: Vec<(i32, usize, String)> = Vec::with_capacity(self.procesy.len() + 32);
            for (nr, pidy, _) in &grupy {
                for pid in pidy {
                    if let Some(t) = czytaj(format!("/proc/{pid}/stat"), &mut self.bufor) {
                        stany.push((*pid, *nr, t.to_owned()));
                    }
                }
            }
            let start = |t: &str| stat_procesu(t).map_or(u64::MAX, |s| s.start);
            stany.sort_by_cached_key(|(pid, _, t)| (start(t), *pid));

            let z_pamiecia = self.runda <= 2 || self.runda.is_multiple_of(PAMIEC_CO);
            let mut przyrosty: Vec<(i32, u64, u64)> = Vec::with_capacity(stany.len());
            for (pid, nr, tekst) in &stany {
                let Some(s) = stat_procesu(tekst) else { continue };
                let znany = self.procesy.get(pid).filter(|p| p.start == s.start);
                let nowy = znany.is_none();
                if znany.is_none_or(|p| p.nazwa != s.nazwa || p.grupa != *nr) {
                    self.poznaj(*pid, &s, *nr);
                }
                let nowa_pamiec = z_pamiecia
                    .then(|| czytaj(format!("/proc/{pid}/statm"), &mut self.bufor))
                    .flatten()
                    .and_then(|t| {
                        let mut p = t.split(' ').skip(1).map(|x| x.parse::<u64>().unwrap_or(0));
                        Some(p.next()?.saturating_sub(p.next()?) * self.strona)
                    });
                let Some(p) = self.procesy.get_mut(pid) else { continue };
                let (dw, dd) = if nowy && self.runda == 1 {
                    (0, 0)
                } else {
                    (s.wlasne.saturating_sub(p.wlasne), s.dzieci.saturating_sub(p.dzieci))
                };
                (p.wlasne, p.dzieci, p.rodzic, p.runda) = (s.wlasne, s.dzieci, s.rodzic, self.runda);
                if let Some(m) = nowa_pamiec {
                    p.pamiec = m;
                }
                przyrosty.push((*pid, dw, dd));
            }

            // skończone procesy: ich policzony już czas wchodzi do licznika dzieci rodzica
            let runda = self.runda;
            let mut skonczone: HashMap<i32, (u64, Vec<Arc<str>>)> = HashMap::new();
            self.procesy.retain(|_, p| {
                if p.runda == runda {
                    return true;
                }
                let r = skonczone.entry(p.rodzic).or_default();
                r.0 += p.wlasne + p.dzieci;
                r.1.push(p.kto.clone());
                false
            });

            let okno = self.kiedy.replace(teraz).map(|k| (teraz - k).as_secs_f64());
            let (zegar0, korzen0) = (
                std::mem::replace(&mut self.zegar, takty),
                std::mem::replace(&mut self.korzen_us, korzen_us),
            );
            let okno = okno.filter(|o| *o > 0.05)?;
            let waga = if runda == 2 {
                1.0
            } else {
                1.0 - (-okno / WYGLADZANIE_S).exp()
            };

            // podział licznika grupy między jej procesy
            let mut udzialy: HashMap<(usize, Arc<str>), f64> = HashMap::new();
            for (pid, dw, dd) in przyrosty {
                let Some(p) = self.procesy.get_mut(&pid) else { continue };
                let chwila = dw as f64 / self.takt / okno;
                p.cpu += (chwila - p.cpu) * waga;
                let (policzone, czyje) = skonczone.remove(&pid).unwrap_or_default();
                let po_dzieciach = dd.saturating_sub(policzone);
                *udzialy.entry((p.grupa, p.kto.clone())).or_default() += dw as f64 / self.takt;
                if po_dzieciach > 0 {
                    let czas = po_dzieciach as f64 / self.takt;
                    if p.wspolny && !czyje.is_empty() {
                        let po = czas / czyje.len() as f64;
                        for kto in czyje {
                            *udzialy.entry((p.grupa, kto)).or_default() += po;
                        }
                    } else {
                        *udzialy.entry((p.grupa, p.kto.clone())).or_default() += czas;
                    }
                }
            }
            let mut chwilowe: HashMap<Arc<str>, f64> = HashMap::new();
            for (nr, _, us) in &grupy {
                let kto_grupy = self.kto_grupy(*nr);
                self.grupy[*nr].kto = Some(kto_grupy.clone());
                let licznik = *us as f64 / 1e6;
                let suma: f64 = udzialy.iter().filter(|((g, _), _)| g == nr).map(|(_, v)| v).sum();
                let skala = if suma > licznik && suma > 0.0 {
                    licznik / suma
                } else {
                    1.0
                };
                for ((_, kto), v) in udzialy.iter().filter(|((g, _), _)| g == nr) {
                    *chwilowe.entry(kto.clone()).or_default() += v * skala / okno;
                }
                if licznik > suma {
                    *chwilowe.entry(kto_grupy).or_default() += (licznik - suma) / okno;
                }
            }
            let reszta = korzen_us.saturating_sub(korzen0).saturating_sub(uzytkownik_us);
            *chwilowe.entry(Arc::from("system")).or_default() += reszta as f64 / 1e6 / okno;

            for kto in chwilowe.keys() {
                self.zuzycie.entry(kto.clone()).or_insert(0.0);
            }
            self.zuzycie.retain(|kto, v| {
                *v += (chwilowe.get(kto).copied().unwrap_or(0.0) - *v) * waga;
                *v >= 0.001
            });
            let przyrost = |i: usize| takty[i].saturating_sub(zegar0[i]) as f64;
            if przyrost(2) > 0.0 {
                let rdzeni = |i: usize| przyrost(i) / przyrost(2) * self.rdzenie as f64;
                self.zajete += (rdzeni(0) - self.zajete) * waga;
                self.zabrane += (rdzeni(1) - self.zabrane) * waga;
            }
            self.sprzataj_grupy();
            Some(self.obraz())
        }

        /// Skończone grupy znikają, gdy jest ich dużo; numery grup w procesach przechodzą na nowe.
        fn sprzataj_grupy(&mut self) {
            let zywe = self.grupy.iter().filter(|g| g.runda == self.runda).count();
            if self.grupy.len() < 2 * zywe + 32 {
                return;
            }
            let mut nowe = HashMap::with_capacity(zywe);
            let mut zostaja = Vec::with_capacity(zywe);
            for (i, g) in std::mem::take(&mut self.grupy).into_iter().enumerate() {
                if g.runda == self.runda {
                    nowe.insert(i, zostaja.len());
                    zostaja.push(g);
                }
            }
            self.grupy = zostaja;
            self.procesy
                .retain(|_, p| nowe.get(&p.grupa).map(|n| p.grupa = *n).is_some());
        }

        fn obraz(&mut self) -> Obraz {
            let (pamiec_razem, pamiec_zajeta) = pamiec(&mut self.bufor).unwrap_or((0, 0));
            let mut prace: BTreeMap<Arc<str>, Zuzycie> = self
                .zuzycie
                .iter()
                .map(|(k, v)| {
                    let z = Zuzycie {
                        cpu: *v,
                        ..Zuzycie::default()
                    };
                    (k.clone(), z)
                })
                .collect();
            for (pid, p) in &self.procesy {
                let z = prace.entry(p.kto.clone()).or_default();
                z.pamiec += p.pamiec;
                if let Some(m) = p.zdalna.and_then(|i| self.reguly.zdalne.get(i)) {
                    z.zdalne.insert(m.id.clone());
                }
                z.procesy.push(Proces {
                    pid: *pid,
                    polecenie: p.polecenie.clone(),
                    cpu: p.cpu,
                    pamiec: p.pamiec,
                });
            }
            for z in prace.values_mut() {
                z.procesy
                    .sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.pamiec.cmp(&a.pamiec)));
                z.procesy.truncate(6);
            }
            let runda = self.runda;
            let jarvo = self
                .grupy
                .iter()
                .find(|g| g.runda == runda && g.jednostka == "jarvo.service")
                .or_else(|| {
                    self.grupy
                        .iter()
                        .find(|g| g.sciezka.to_string_lossy().ends_with(&self.wlasna))
                })
                .map(|g| g.sciezka.clone());
            let jarvo_czeka = jarvo.and_then(|g| cisnienie(&g, &mut self.bufor));
            let nazwane: u64 = prace.values().map(|z| z.pamiec).sum();
            prace.entry(Arc::from("system")).or_default().pamiec = pamiec_zajeta.saturating_sub(nazwane);
            Obraz {
                rdzenie: self.rdzenie,
                zajete: self.zajete,
                zabrane: self.zabrane,
                pamiec_razem,
                pamiec_zajeta,
                jarvo_czeka,
                prace,
            }
        }
    }

    #[cfg(test)]
    mod testy {
        use super::*;
        use std::process::{Child, Command, Stdio};
        use std::time::Duration;

        struct Ubij(Child);
        impl Drop for Ubij {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn petla(plik_sesji: &str) -> Ubij {
            Ubij(
                Command::new("sh")
                    .args(["-c", "while :; do :; done"])
                    .env("PI_SESSION_FILE", plik_sesji)
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap(),
            )
        }

        #[test]
        fn stat_z_nawiasem_i_spacja_w_nazwie() {
            let t = "42 (a) b (c) S 7 1 1 0 -1 4 0 0 0 0 11 22 33 44 20 0 1 0 987 0 0";
            let s = stat_procesu(t).unwrap();
            assert_eq!(
                (s.nazwa, s.rodzic, s.wlasne, s.dzieci, s.start),
                ("a) b (c", 7, 33, 77, 987)
            );
        }

        /// Prace rozdziela się w drzewie menedżera użytkownika; usługa systemowa (maszyna GitHuba) uruchamia testy poza
        /// nim, więc ich procesy są tam częścią „system”.
        fn w_drzewie_uzytkownika() -> bool {
            fs::read_to_string("/proc/self/cgroup").is_ok_and(|t| t.contains("/user@"))
        }

        /// Takty zabrane tej maszynie przez hosta: grupy liczą je jako pracę, a `/proc/stat` nie.
        fn zabrane() -> u64 {
            let t = fs::read_to_string("/proc/stat").unwrap();
            t.split_whitespace().nth(8).unwrap().parse().unwrap()
        }

        /// Dwa jednakowe programy dwóch podagentów: zużycie idzie po właścicielu, nie po nazwie programu, a suma
        /// zgadza się z tym, co mówi system.
        #[test]
        fn zuzycie_idzie_do_podagenta_a_suma_zgadza_sie_z_systemem() {
            let Some(mut p) = Pomiar::nowy().filter(|_| w_drzewie_uzytkownika()) else {
                return;
            };
            let reguly = Reguly {
                sesje: vec![Sesja {
                    klucz: "op".into(),
                    katalog: "/x/sesje".into(),
                }],
                ..Reguly::default()
            };
            assert!(p.zmierz(&reguly).is_none());
            let przed = zabrane();
            let _a = petla("/x/sesje/s1/Render.jsonl");
            let _b = petla("/x/sesje/s1/Testy.jsonl");
            std::thread::sleep(Duration::from_millis(1500));
            let o = p.zmierz(&reguly).unwrap();
            let cpu = |k: &str| o.prace.get(k).map_or(0.0, |z| z.cpu);
            assert!(cpu("s:op/Render") > 0.05, "{o:?}");
            assert!(cpu("s:op/Testy") > 0.05, "{o:?}");
            if zabrane() - przed > 5 {
                return;
            }
            let suma: f64 = o.prace.values().map(|z| z.cpu).sum();
            assert!(
                (suma - o.zajete).abs() / o.rdzenie as f64 <= 0.05,
                "suma prac {suma:.2}, system {:.2}",
                o.zajete
            );
        }

        /// Program żyjący krócej niż przerwa między pomiarami też jest policzony właścicielowi.
        #[test]
        fn krotkie_polecenia_powloki_nie_gina() {
            let Some(mut p) = Pomiar::nowy().filter(|_| w_drzewie_uzytkownika()) else {
                return;
            };
            let reguly = Reguly {
                sesje: vec![Sesja {
                    klucz: "op".into(),
                    katalog: "/x/sesje".into(),
                }],
                ..Reguly::default()
            };
            let _a = Ubij(
                Command::new("sh")
                    .args([
                        "-c",
                        "while :; do sh -c 'i=0; while [ $i -lt 60000 ]; do i=$((i+1)); done'; done",
                    ])
                    .env("PI_SESSION_FILE", "/x/sesje/s1/Budowa.jsonl")
                    .spawn()
                    .unwrap(),
            );
            std::thread::sleep(Duration::from_millis(200));
            p.zmierz(&reguly);
            std::thread::sleep(Duration::from_millis(1500));
            let o = p.zmierz(&reguly).unwrap();
            assert!(o.prace.get("s:op/Budowa").is_some_and(|z| z.cpu > 0.05), "{o:?}");
        }

        #[test]
        fn zmiana_listy_maszyn_przelicza_procesy() {
            let Some(mut p) = Pomiar::nowy() else {
                return;
            };
            let z = |id: &str, wzor: &str| Zdalna {
                id: id.into(),
                wzory: vec![wzor.into()],
            };
            let reguly_a = Reguly {
                zdalne: vec![z("a", "pierwsza"), z("b", "druga")],
                ..Reguly::default()
            };
            let reguly_b = Reguly {
                zdalne: vec![z("a", "pierwsza")],
                ..Reguly::default()
            };
            let pid = std::process::id() as i32;
            p.zmierz(&reguly_a);
            std::thread::sleep(Duration::from_millis(60));
            if let Some(znany) = p.procesy.get_mut(&pid) {
                znany.zdalna = Some(1);
            }
            // Po usunięciu drugiej maszyny zmiana `zdalne` musi przeliczyć procesy i nie panikować w obraz().
            let o = p.zmierz(&reguly_b).expect("obraz po zmianie listy maszyn");
            assert!(o.prace.values().all(|z| !z.zdalne.contains("b")));
            assert!(p.procesy.get(&pid).is_none_or(|x| x.zdalna != Some(1)));
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn plik_sesji_daje_sesje_i_podagenta() {
        let sesje = [Sesja {
            klucz: "op".into(),
            katalog: "/d/sesje/-tmp/".into(),
        }];
        let z = |p: &str| z_pliku_sesji(p, &sesje);
        assert_eq!(z("/d/sesje/-tmp/2026_a.jsonl").as_deref(), Some("s:op"));
        assert_eq!(z("/d/sesje/-tmp/2026_a/Render.jsonl").as_deref(), Some("s:op/Render"));
        assert_eq!(
            z("/d/sesje/-tmp/2026_a/Render/Pod.jsonl").as_deref(),
            Some("s:op/Render")
        );
        assert_eq!(z("/d/sesje/-tmpx/2026_a.jsonl"), None);
    }

    #[test]
    fn karta_z_nazwy_grupy_i_skrot_polecenia() {
        assert_eq!(karta_z_jednostki("hermes-worker-kanban-t_0a-run-3.scope"), Some("t_0a"));
        assert_eq!(karta_z_jednostki("jarvo.service"), None);
        assert_eq!(
            skrot_polecenia(&["/usr/bin/python3", "-u", "/home/x/render.py", "a"]),
            "render.py a"
        );
        assert_eq!(
            skrot_polecenia(&["/bin/bash", "-c", "cargo test -p x"]),
            "cargo test -p x"
        );
        assert_eq!(skrot_polecenia(&["bash"]), "bash");
    }
}
