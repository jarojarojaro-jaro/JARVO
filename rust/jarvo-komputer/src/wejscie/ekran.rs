use super::*;
use std::io;

/// Zastępstwo AT-SPI z kontenera: drzewo dostępności daje przeglądarka (CDP), więc „działa”, gdy ona działa.
pub(crate) struct DostepnoscNatywna {
    sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>>,
}

impl DostepnoscNatywna {
    pub(crate) fn nowa(sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>>) -> Self {
        Self { sterownik }
    }

    pub(crate) fn dziala(&self) -> bool {
        let s = { zamek(&self.sterownik).clone() };
        match s {
            Some(s) => s.dziala(),
            None => false,
        }
    }
}

#[derive(Default)]
struct StanEkranu {
    dzialania: VecDeque<f64>,
    zajete: Option<(KluczEkranu, f64, String)>,
    #[cfg(feature = "proby")]
    ostatni: Option<KluczEkranu>,
    #[cfg(feature = "proby")]
    stracili: IndexMap<KluczEkranu, String>,
    kolejka: IndexMap<KluczEkranu, f64>,
}

#[derive(Debug, Clone)]
#[cfg(feature = "proby")]
pub(crate) enum WynikZajecia {
    Zajete {
        przez: String,
        temu: f64,
        za: Option<f64>,
        kolejka: usize,
        wolny: bool,
    },
    Zmieniony(String),
}

/// Pauza (z autorem i powodem), sesja przy ekranie i limit działań; pauza w `<dane>/jarvo/komputer/pauza`.
pub(crate) struct EkranNatywny {
    dostepnosc: DostepnoscNatywna,
    plik_pauzy: PathBuf,
    pauza: Mutex<Option<Map<String, Value>>>,
    stan_sesji: Mutex<StanEkranu>,
    #[cfg(feature = "proby")]
    zajete_s: f64,
    limit_dzialan: usize,
}

impl EkranNatywny {
    pub(crate) fn nowy(sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>>, plik_pauzy: PathBuf) -> Self {
        Self::nowy_z_ustawieniami(
            sterownik,
            plik_pauzy,
            #[cfg(feature = "proby")]
            ZAJETE_S,
            LIMIT_DZIALAN,
            true,
        )
    }

    pub(crate) fn nowy_z_ustawieniami(
        sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>>,
        plik_pauzy: PathBuf,
        #[cfg(feature = "proby")] zajete_s: f64,
        limit_dzialan: usize,
        czytaj_pauze: bool,
    ) -> Self {
        let pauza = if czytaj_pauze { Self::wczytaj(&plik_pauzy) } else { None };
        Self {
            dostepnosc: DostepnoscNatywna::nowa(sterownik),
            plik_pauzy,
            pauza: Mutex::new(pauza),
            stan_sesji: Mutex::new(StanEkranu::default()),
            #[cfg(feature = "proby")]
            zajete_s,
            limit_dzialan,
        }
    }

    #[cfg(feature = "proby")]
    pub(crate) fn ustaw_stale(&mut self, zajete_s: f64, limit_dzialan: usize) {
        self.zajete_s = zajete_s;
        self.limit_dzialan = limit_dzialan;
    }

    fn wczytaj(plik_pauzy: &Path) -> Option<Map<String, Value>> {
        let tresc = match std::fs::read_to_string(plik_pauzy) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(_) => {
                let mut m = Map::new();
                m.insert("kto".to_owned(), Value::String("wlasciciel".to_owned()));
                m.insert("powod".to_owned(), Value::String(String::new()));
                return Some(m);
            }
        };
        let stan = serde_json::from_str::<Value>(&tresc).ok();
        let Some(Value::Object(mapa)) = stan else {
            let mut m = Map::new();
            m.insert("kto".to_owned(), Value::String("wlasciciel".to_owned()));
            m.insert(
                "od".to_owned(),
                Value::String(przyciety(jarvo_fundament::system::py_strip(&tresc), 40)),
            );
            m.insert("powod".to_owned(), Value::String(String::new()));
            return Some(m);
        };
        let kto = match mapa.get("kto") {
            Some(v) if prawda(v) => tekst_py(Some(v)),
            _ => "wlasciciel".to_owned(),
        };
        let od = match mapa.get("od") {
            Some(v) if prawda(v) => tekst_py(Some(v)),
            _ => String::new(),
        };
        let powod = czysty_powod(mapa.get("powod"));
        let mut wynik = Map::new();
        wynik.insert("kto".to_owned(), Value::String(kto));
        wynik.insert("od".to_owned(), Value::String(od));
        wynik.insert("powod".to_owned(), Value::String(powod));
        Some(wynik)
    }

    pub(crate) fn wstrzymane(&self) -> bool {
        zamek(&self.pauza).is_some()
    }

    pub(crate) fn pauza_istnieje(&self) -> bool {
        self.wstrzymane()
    }

    pub(crate) fn pauza_snapshot(&self) -> Option<Map<String, Value>> {
        zamek(&self.pauza).clone()
    }

    pub(crate) fn dostepnosc_dziala(&self) -> bool {
        self.dostepnosc.dziala()
    }

    pub(crate) fn powod_pauzy(&self) -> String {
        let pauza = zamek(&self.pauza).clone();
        let Some(p) = pauza else {
            return String::new();
        };
        let kto = p.get("kto").and_then(Value::as_str).unwrap_or("");
        let powod = p.get("powod").and_then(Value::as_str).unwrap_or("");
        if kto == "flota" {
            format!(
                "Jarvo czeka na właściciela: {}",
                if powod.is_empty() { "bez opisu" } else { powod }
            )
        } else if powod.is_empty() {
            "właściciel zatrzymał Komputer".to_owned()
        } else {
            format!("właściciel zatrzymał Komputer: {powod}")
        }
    }

    pub(crate) fn wstrzymane_dla(&self, rozmowa: Option<&str>) -> bool {
        let wartosc = rozmowa.map(|s| Value::String(s.to_owned()));
        self.wstrzymane_dla_wartosc(wartosc.as_ref())
    }

    pub(crate) fn wstrzymane_dla_wartosc(&self, rozmowa: Option<&Value>) -> bool {
        let pauza = zamek(&self.pauza).clone();
        let Some(p) = pauza else {
            return false;
        };
        let pusta = |v: Option<&Value>| match v {
            None => true,
            Some(Value::Null) => true,
            Some(x) => !prawda(x),
        };
        if pusta(rozmowa) {
            return true;
        }
        let p_rozmowa = p.get("rozmowa");
        if pusta(p_rozmowa) {
            return true;
        }
        p_rozmowa == rozmowa
    }

    pub(crate) fn ustaw_pauze(
        &self,
        tak: bool,
        powod: Option<&Value>,
        kto: &str,
        rozmowa: Option<&str>,
    ) -> io::Result<()> {
        if tak {
            let mut stan = Map::new();
            stan.insert("kto".to_owned(), Value::String(kto.to_owned()));
            stan.insert("od".to_owned(), Value::String(format_iso_utc_now()));
            stan.insert("powod".to_owned(), Value::String(czysty_powod(powod)));
            if let Some(parent) = self.plik_pauzy.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            let nazwa = {
                let mut n = self
                    .plik_pauzy
                    .file_name()
                    .map(|x| x.to_os_string())
                    .unwrap_or_default();
                n.push(".tmp");
                n
            };
            let tmp = self.plik_pauzy.with_file_name(nazwa);
            let json = jarvo_fundament::json::dumps(&Value::Object(stan.clone()), false, false, None);
            let tekst = if cfg!(windows) {
                format!("{json}\r\n")
            } else {
                format!("{json}\n")
            };
            std::fs::write(&tmp, tekst.as_bytes())?;
            jarvo_fundament::przenosne::zamien(&tmp, &self.plik_pauzy)?;
            // Po restarcie nie mamy już mapy właścicieli okien, więc zapisana pauza jest globalna.
            if kto == "flota"
                && let Some(rozmowa) = rozmowa.filter(|s| !s.is_empty())
            {
                stan.insert("rozmowa".to_owned(), Value::String(rozmowa.to_owned()));
            }
            *zamek(&self.pauza) = Some(stan);
        } else {
            match std::fs::remove_file(&self.plik_pauzy) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            *zamek(&self.pauza) = None;
            self.po_pauzie();
        }
        Ok(())
    }

    /// Po wznowieniu sesja, która miała ekran przed pauzą, ma go jeszcze ZAJETE_S s.
    fn po_pauzie(&self) {
        let teraz = czas();
        let mut stan = zamek(&self.stan_sesji);
        if let Some((k, _, opis)) = stan.zajete.clone() {
            stan.zajete = Some((k, teraz, opis));
        }
    }

    /// Sesja patrzy na stronę albo ją zmienia. `None`: wolno, ekran jest odtąd jej.
    #[cfg(feature = "proby")]
    pub(crate) fn zajmij(&self, klucz: &KluczEkranu, opis: &str, widok: bool) -> Option<WynikZajecia> {
        let teraz = czas();
        let pauza = self.wstrzymane();
        let mut stan = zamek(&self.stan_sesji);
        let do_usuniecia: Vec<KluczEkranu> = stan
            .kolejka
            .iter()
            .filter(|item| {
                let (k, termin) = *item;
                *termin < teraz && k != klucz
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in do_usuniecia {
            stan.kolejka.shift_remove(&k);
        }
        let z = stan.zajete.clone();
        let trzyma = z
            .as_ref()
            .map(|(_, t, _)| pauza || teraz - *t < self.zajete_s)
            .unwrap_or(false);
        let czekajace: Vec<KluczEkranu> = stan.kolejka.keys().cloned().collect();
        let przed: Vec<KluczEkranu> = match czekajace.iter().position(|k| k == klucz) {
            Some(i) => czekajace[..i].to_vec(),
            None => czekajace.clone(),
        };
        let inna = trzyma && z.as_ref().map(|(k, _, _)| k != klucz).unwrap_or(false);
        if inna || (!trzyma && !przed.is_empty()) {
            let (przez, temu, za) = if trzyma {
                let (_, t, opis_z) = z.as_ref().unwrap();
                let temu = teraz - *t;
                let za = if pauza { None } else { Some(self.zajete_s - temu) };
                (opis_z.clone(), temu, za)
            } else {
                let termin = stan.kolejka.get(&przed[0]).copied().unwrap_or(teraz);
                ("sesja Jarva przed Tobą w kolejce".to_owned(), 0.0, Some(termin - teraz))
            };
            if stan.kolejka.contains_key(klucz) || stan.kolejka.len() < MAKS_KOLEJKA {
                let biezacy = stan.kolejka.get(klucz).copied().unwrap_or(0.0);
                let nowy = teraz + za.unwrap_or(self.zajete_s) + KOLEJKA_S;
                let termin = if biezacy > nowy { biezacy } else { nowy };
                stan.kolejka.insert(klucz.clone(), termin);
            }
            let miejsce = stan
                .kolejka
                .get_index_of(klucz)
                .map(|i| i + 1)
                .unwrap_or(stan.kolejka.len() + 1);
            return Some(WynikZajecia::Zajete {
                przez,
                temu,
                za,
                kolejka: miejsce,
                wolny: !trzyma,
            });
        }
        stan.kolejka.shift_remove(klucz);
        if let Some(ostatni) = stan.ostatni.clone()
            && ostatni != *klucz
        {
            stan.stracili.insert(ostatni, opis.to_owned());
            while stan.stracili.len() > MAKS_STRACONYCH {
                stan.stracili.shift_remove_index(0);
            }
        }
        stan.zajete = Some((klucz.clone(), teraz, opis.to_owned()));
        stan.ostatni = Some(klucz.clone());
        if widok {
            stan.stracili.shift_remove(klucz);
            None
        } else {
            stan.stracili.get(klucz).cloned().map(WynikZajecia::Zmieniony)
        }
    }

    /// Wynik `zajmij` jako słownik JSON dla próby starego wejścia (te same pola co w Pythonie).
    #[cfg(feature = "proby")]
    pub(crate) fn zajmij_wynik(&self, klucz: &KluczEkranu, opis: &str, widok: bool) -> Option<Value> {
        match self.zajmij(klucz, opis, widok) {
            None => None,
            Some(WynikZajecia::Zmieniony(opis)) => Some(json!({"zmieniony": opis})),
            Some(WynikZajecia::Zajete {
                przez,
                temu,
                za,
                kolejka,
                wolny,
            }) => Some(json!({
                "przez": przez,
                "temu": temu,
                "za": za,
                "kolejka": kolejka,
                "wolny": wolny,
            })),
        }
    }

    /// Koniec ostatniej sesji grupy: ekran wolny od razu.
    pub(crate) fn zwolnij(&self, klucz: &KluczEkranu) {
        let teraz = czas();
        let mut stan = zamek(&self.stan_sesji);
        stan.kolejka.shift_remove(klucz);
        if stan.zajete.as_ref().map(|(k, _, _)| k == klucz).unwrap_or(false) {
            stan.zajete = None;
            let limit = teraz + KOLEJKA_S;
            for (_, termin) in stan.kolejka.iter_mut() {
                if *termin > limit {
                    *termin = limit;
                }
            }
        }
    }

    /// True, gdy w ostatniej minucie było już LIMIT_DZIALAN działań.
    pub(crate) fn limit(&self) -> bool {
        let teraz = czas();
        let mut stan = zamek(&self.stan_sesji);
        while let Some(&pierwszy) = stan.dzialania.front() {
            if teraz - pierwszy > 60.0 {
                stan.dzialania.pop_front();
            } else {
                break;
            }
        }
        if stan.dzialania.len() >= self.limit_dzialan {
            return true;
        }
        stan.dzialania.push_back(teraz);
        false
    }
}
