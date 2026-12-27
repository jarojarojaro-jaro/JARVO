use super::dziennik::DziennikNatywny;
use super::powtorki::Powtorki;
use super::*;
use std::io;

struct StanWejscia {
    sesje: Vec<Weak<SesjaNatywna>>,
    weryfikacje: IndexMap<KluczWeryfikacji, HashMap<String, i64>>,
    okna_platnosci: HashMap<u64, f64>,
    bez_klikania: HashMap<KluczEkranu, (f64, u64, String)>,
}

/// Kanały `cua` (sesje MCP) i `ster` (stan, pauza, wznowienie, dziennik, polecenia usługi).
pub(crate) struct Wejscie {
    sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>>,
    pub(super) dziennik: DziennikNatywny,
    pub(super) ekran: EkranNatywny,
    wewnetrzne: Mutex<StanWejscia>,
    token: String,
    polecenie_uslugi: Arc<dyn Fn(&str, &Value) -> Value + Send + Sync>,
    pub(super) kanban: Option<PathBuf>,
    pub(crate) powtorki: Powtorki,
    plik_platnosci: PathBuf,
}

impl Wejscie {
    pub(crate) fn nowe(
        katalog_danych: PathBuf,
        token: String,
        polecenie_uslugi: Arc<dyn Fn(&str, &Value) -> Value + Send + Sync>,
        kanban: Option<PathBuf>,
    ) -> Arc<Self> {
        let dziennik = DziennikNatywny::nowy(katalog_danych.join("dziennik.jsonl"));
        let sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>> = Arc::new(Mutex::new(None));
        let ekran = EkranNatywny::nowy(Arc::clone(&sterownik), katalog_danych.join("pauza"));
        let plik_platnosci = katalog_danych.join("platnosci.json");
        Arc::new(Self {
            sterownik,
            dziennik,
            ekran,
            wewnetrzne: Mutex::new(StanWejscia {
                sesje: Vec::new(),
                weryfikacje: IndexMap::new(),
                okna_platnosci: HashMap::new(),
                bez_klikania: HashMap::new(),
            }),
            token,
            polecenie_uslugi,
            kanban,
            powtorki: Powtorki::nowy(),
            plik_platnosci,
        })
    }

    pub(crate) fn ustaw_sterownik(&self, sterownik: Option<Arc<dyn SterownikWejscia>>) {
        *zamek(&self.sterownik) = sterownik;
    }

    pub(crate) fn sterownik(&self) -> Option<Arc<dyn SterownikWejscia>> {
        zamek(&self.sterownik).clone()
    }

    pub(crate) fn zapisz(&self, wpis: Value) {
        self.dziennik.zapisz(wpis);
    }

    #[cfg(feature = "proby")]
    pub(crate) fn dziennik_ostatnie(&self) -> Vec<Value> {
        self.dziennik.ostatnie()
    }

    #[cfg(feature = "proby")]
    pub(crate) fn ekran(&self) -> &EkranNatywny {
        &self.ekran
    }

    pub(crate) fn wstrzymane(&self) -> bool {
        self.ekran.wstrzymane()
    }

    pub(crate) fn sesje(&self) -> Vec<Arc<SesjaNatywna>> {
        let stan = zamek(&self.wewnetrzne);
        stan.sesje.iter().filter_map(Weak::upgrade).collect()
    }

    pub(crate) fn zamknij_sesje(&self) {
        for s in self.sesje() {
            s.zamknij();
        }
    }

    pub(crate) fn oznacz_platnosc(&self, nr: Option<u64>) {
        if let Some(nr) = nr {
            let mut stan = zamek(&self.wewnetrzne);
            stan.okna_platnosci.insert(nr, czas());
        }
    }

    pub(crate) fn oznacz_bez_klikania(&self, klucz: Option<&KluczEkranu>, nr: Option<u64>, adres: &str) {
        let Some(klucz) = klucz else {
            return;
        };
        let mut stan = zamek(&self.wewnetrzne);
        if nr.is_none() || adres.is_empty() {
            stan.bez_klikania.remove(klucz);
        } else {
            stan.bez_klikania
                .insert(klucz.clone(), (czas(), nr.unwrap_or_default(), adres.to_owned()));
        }
    }

    pub(crate) fn karta_bez_klikania(&self, klucz: Option<&KluczEkranu>, nr: Option<u64>, adres: &str) -> bool {
        let (Some(klucz), Some(nr)) = (klucz, nr) else {
            return false;
        };
        if adres.is_empty() {
            return false;
        }
        let wpis = {
            let stan = zamek(&self.wewnetrzne);
            stan.bez_klikania.get(klucz).cloned()
        };
        let Some((t, nr_w, adres_w)) = wpis else {
            return false;
        };
        if !(czas() - t < OKNO_PLATNOSCI && nr_w == nr && adres_w == adres) {
            return false;
        }
        match self.kanban.as_deref() {
            None => true,
            Some(dane) => !zgoda::blokada_sejfu(dane, adres),
        }
    }

    pub(crate) fn platnosc_w_toku(&self, nr: u64) -> bool {
        let t = {
            let stan = zamek(&self.wewnetrzne);
            stan.okna_platnosci.get(&nr).copied()
        };
        t.map(|t| czas() - t < OKNO_PLATNOSCI).unwrap_or(false)
    }

    fn _ta_sama_proba(w: &Map<String, Value>, strona: &str, tytul: &str, teraz: f64) -> bool {
        if w.get("strona").and_then(Value::as_str) != Some(strona) || w.contains_key("odrzucona") {
            return false;
        }
        // Zmiana tytułu po przejściu do banku ani upływ doby nie są dowodem odmowy.
        if w.get("stan").and_then(Value::as_str) == Some("wynik_nieznany") {
            return true;
        }
        let tytul_w = w.get("tytul").and_then(Value::as_str).unwrap_or("");
        let t = w.get("t").and_then(Value::as_f64).unwrap_or(f64::NAN);
        tytul_w == przyciety(tytul, 120) && teraz - t < PLATNOSC_ODSTEP
    }

    pub(crate) fn _platnosci(&self) -> Result<Vec<Map<String, Value>>, zgoda::BladZgody> {
        let dane = match std::fs::read(&self.plik_platnosci) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(zgoda::BladZgody::Io(e.to_string())),
        };
        let tekst = String::from_utf8(dane).map_err(|_| zgoda::BladZgody::Wartosc("Niepoprawny JSON".to_owned()))?;
        let tekst = jarvo_fundament::przenosne::nowe_linie(&tekst);
        let wartosc = zgoda::parsuj_json_python(&tekst)?;
        let Value::Array(lista) = wartosc else {
            return Err(zgoda::BladZgody::Wartosc(
                "Niepoprawna historia prób płatności".to_owned(),
            ));
        };
        let mut wynik = Vec::with_capacity(lista.len());
        for w in lista {
            let Some(mapa) = w.as_object() else {
                return Err(zgoda::BladZgody::Wartosc(
                    "Niepoprawna historia prób płatności".to_owned(),
                ));
            };
            let t_ok = match mapa.get("t") {
                Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f > 0.0 && f < 1e12),
                _ => false,
            };
            let strona_ok = matches!(
                mapa.get("strona"),
                Some(Value::String(s)) if !s.is_empty()
            );
            let tytul_ok = matches!(mapa.get("tytul"), Some(Value::String(_)));
            let stan_ok = match mapa.get("stan") {
                None => true,
                Some(Value::String(s)) => s == "wynik_nieznany",
                Some(_) => false,
            };
            if !(t_ok && strona_ok && tytul_ok && stan_ok) {
                return Err(zgoda::BladZgody::Wartosc(
                    "Niepoprawna historia prób płatności".to_owned(),
                ));
            }
            wynik.push(mapa.clone());
        }
        Ok(wynik)
    }

    pub(crate) fn poprzednia_platnosc(
        &self,
        strona: &str,
        tytul: &str,
    ) -> Result<Option<Map<String, Value>>, zgoda::BladZgody> {
        let wpisy = self.platnosci_strony(strona, tytul)?;
        Ok(wpisy.last().cloned())
    }

    pub(crate) fn platnosci_strony(
        &self,
        strona: &str,
        tytul: &str,
    ) -> Result<Vec<Map<String, Value>>, zgoda::BladZgody> {
        let _guard = zamek(&self.wewnetrzne);
        let teraz = czas_epoch();
        let wpisy = self._platnosci()?;
        Ok(wpisy
            .into_iter()
            .filter(|w| Self::_ta_sama_proba(w, strona, tytul, teraz))
            .collect())
    }

    /// `zuzyj_zgode` rusza na końcu, pod blokadą historii i po jej zapisie: gdy próby nie da się zapisać, jednorazowa
    /// zgoda właściciela zostaje nieużyta. Gdy to zgoda się nie da zużyć, próba znika z historii (kliknięcia nie ma).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn zapisz_platnosc(
        &self,
        strona: &str,
        tytul: &str,
        karta: &str,
        z_sejfu: bool,
        zadanie: &str,
        zgoda_kliku: Option<&Map<String, Value>>,
        polecenie: Option<&str>,
        zuzyj_zgode: impl FnOnce() -> Result<(), zgoda::BladZgody>,
    ) -> Result<(), zgoda::BladZgody> {
        if strona.is_empty() {
            return Err(zgoda::BladZgody::Wartosc("Brak strony płatności".to_owned()));
        }
        {
            let _guard = zamek(&self.wewnetrzne);
            let _blokada = self.blokada_platnosci()?;
            let mut wpisy = self._platnosci()?;
            let teraz = czas_epoch();
            let bez_polecenia = polecenie.map(|p| p.is_empty()).unwrap_or(true);
            if bez_polecenia {
                let utworzona = zgoda_kliku.and_then(|z| z.get("utworzona").and_then(Value::as_f64));
                for x in wpisy.iter().rev() {
                    if Self::_ta_sama_proba(x, strona, tytul, teraz) {
                        let warunek = match (zgoda_kliku, utworzona) {
                            (None, _) => true,
                            (Some(_), Some(u)) => x.get("t").and_then(Value::as_f64).map(|t| t >= u).unwrap_or(false),
                            (Some(_), None) => false,
                        };
                        if warunek {
                            return Err(zgoda::BladZgody::Wartosc("Istnieje już próba tej płatności".to_owned()));
                        }
                    }
                }
            }
            let mut wpis = Map::new();
            wpis.insert("t".to_owned(), json!(teraz));
            wpis.insert("strona".to_owned(), Value::String(strona.to_owned()));
            wpis.insert("tytul".to_owned(), Value::String(przyciety(tytul, 120)));
            wpis.insert("karta".to_owned(), Value::String(karta.to_owned()));
            wpis.insert("z_sejfu".to_owned(), Value::Bool(z_sejfu));
            wpis.insert("zadanie".to_owned(), Value::String(zadanie.to_owned()));
            let zgoda_id = zgoda_kliku.and_then(|z| z.get("id")).cloned().unwrap_or(Value::Null);
            wpis.insert("zgoda".to_owned(), zgoda_id);
            wpis.insert("stan".to_owned(), Value::String("wynik_nieznany".to_owned()));
            wpis.insert(
                "polecenie".to_owned(),
                match polecenie {
                    Some(p) => Value::String(p.to_owned()),
                    None => Value::Null,
                },
            );
            wpisy.push(wpis);
            self.podmien_platnosci(&wpisy)?;
            if let Err(e) = zuzyj_zgode() {
                wpisy.pop();
                self.podmien_platnosci(&wpisy)?;
                return Err(e);
            }
        }
        self.dziennik.zapisz(json!({
            "narzedzie": "platnosc",
            "decyzja": "zapisana",
            "cel": format!("{strona} „{}”", przyciety(tytul, 60))
        }));
        Ok(())
    }

    /// Próba zatrzymana przed kliknięciem, bo zgoda nie dała się zużyć. Zostaje w historii, ale nie liczy się jako
    /// płatność o nieznanym wyniku.
    pub(crate) fn zapisz_odrzucona_platnosc(
        &self,
        strona: &str,
        tytul: &str,
        zadanie: &str,
        polecenie: Option<&str>,
    ) -> Result<(), zgoda::BladZgody> {
        if strona.is_empty() {
            return Err(zgoda::BladZgody::Wartosc("Brak strony płatności".to_owned()));
        }
        let _guard = zamek(&self.wewnetrzne);
        let _blokada = self.blokada_platnosci()?;
        let mut wpisy = self._platnosci()?;
        wpisy.push(Map::from_iter([
            ("t".to_owned(), json!(czas_epoch())),
            ("strona".to_owned(), json!(strona)),
            ("tytul".to_owned(), json!(przyciety(tytul, 120))),
            ("zadanie".to_owned(), json!(zadanie)),
            ("polecenie".to_owned(), json!(polecenie)),
            ("odrzucona".to_owned(), json!(true)),
        ]));
        self.podmien_platnosci(&wpisy)
    }

    fn blokada_platnosci(&self) -> Result<jarvo_fundament::przenosne::Blokada, zgoda::BladZgody> {
        jarvo_fundament::przenosne::Zamek::new(&self.plik_platnosci.with_extension("lock"), true)
            .zajmij(&mut || Ok::<(), io::Error>(()))
            .map_err(zgoda::BladZgody::from)
    }

    fn podmien_platnosci(&self, wpisy: &[Map<String, Value>]) -> Result<(), zgoda::BladZgody> {
        let wartosc = Value::Array(wpisy.iter().cloned().map(Value::Object).collect());
        let json = jarvo_fundament::json::dumps(&wartosc, false, false, None);
        jarvo_fundament::przenosne::zapisz_atomowo(&self.plik_platnosci, json.as_bytes(), Some(0o600), 20)
            .map_err(zgoda::BladZgody::from)?;
        zgoda::utrwal_katalog(&self.plik_platnosci)
    }

    pub(crate) fn proby_weryfikacji(&self, klucz: &KluczWeryfikacji, strona: &str) -> i64 {
        let stan = zamek(&self.wewnetrzne);
        stan.weryfikacje
            .get(klucz)
            .and_then(|m| m.get(strona))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn zapisz_weryfikacje(&self, klucz: &KluczWeryfikacji, strona: &str) {
        let mut stan = zamek(&self.wewnetrzne);
        if !stan.weryfikacje.contains_key(klucz) && stan.weryfikacje.len() >= 256 {
            stan.weryfikacje.shift_remove_index(0);
        }
        let strony = stan.weryfikacje.entry(klucz.clone()).or_default();
        *strony.entry(strona.to_owned()).or_insert(0) += 1;
    }

    pub(crate) fn zgoda_platnosci(&self, strona: Option<&str>) -> Option<Map<String, Value>> {
        let dane = self.kanban.as_deref()?;
        zgoda::zgoda_platnosci(dane, strona, None)
    }

    pub(crate) fn koniec_sesji(&self, sesja: &SesjaNatywna) {
        let klucz = sesja.klucz_ekranu();
        let inna = |s: &SesjaNatywna| s.numer() != sesja.numer() && s.klucz_ekranu() == klucz;
        let (ostatnia, usunieta) = {
            let mut stan = zamek(&self.wewnetrzne);
            let ostatnia = !stan.sesje.iter().filter_map(Weak::upgrade).any(|s| inna(&s));
            if ostatnia {
                stan.bez_klikania.remove(&klucz);
                self.ekran.zwolnij(&klucz);
            }
            let mut usunieta = false;
            let mut pozostale = Vec::with_capacity(stan.sesje.len());
            for w in stan.sesje.drain(..) {
                match w.upgrade() {
                    Some(s) if s.numer() == sesja.numer() => usunieta = true,
                    Some(_) => pozostale.push(w),
                    None => {}
                }
            }
            stan.sesje = pozostale;
            (ostatnia, usunieta)
        };
        if usunieta {
            log(&format!("sesja {}: koniec", sesja.numer()));
        }
        if ostatnia && let Some(s) = self.sterownik() {
            s.zwolnij_okna(&klucz.to_wl(), &|| !self.sesje().iter().any(|s| inna(s)));
        }
    }

    pub(crate) fn w_uzyciu(&self, cisza: f64, teraz: f64) -> bool {
        if self.ekran_wstrzymane() {
            return true;
        }
        let stan = zamek(&self.wewnetrzne);
        stan.sesje
            .iter()
            .filter_map(Weak::upgrade)
            .any(|s| teraz - s.ostatnio() < cisza)
    }

    fn ekran_wstrzymane(&self) -> bool {
        self.ekran.wstrzymane()
    }

    pub(crate) fn obsluz_cua(self: &Arc<Self>, strumien: jarvo_logika_komputera::komputer_kanal::Strumien) {
        let sesja = {
            let mut stan = zamek(&self.wewnetrzne);
            stan.sesje.retain(|w| w.upgrade().is_some());
            if stan.sesje.len() >= MAKS_SESJE {
                drop(stan);
                strumien.zamknij();
                return;
            }
            let sesja = SesjaNatywna::nowa(strumien, Arc::clone(self));
            stan.sesje.push(Arc::downgrade(&sesja));
            sesja
        };
        log(&format!(
            "sesja {}: start (PID klienta {})",
            sesja.numer(),
            opt_pid_str(sesja.pid_klienta())
        ));
        sesja.obsluz();
    }

    fn wlasciciel(&self, polecenie: &Value) -> bool {
        let Some(token) = polecenie.get("token").and_then(Value::as_str) else {
            return false;
        };
        if self.token.is_empty() || !token.is_ascii() || !self.token.is_ascii() {
            return false;
        }
        porownaj_stale(token.as_bytes(), self.token.as_bytes())
    }

    pub(crate) fn stan(&self) -> Value {
        let sesje = {
            let mut stan = zamek(&self.wewnetrzne);
            stan.sesje.retain(|w| w.upgrade().is_some());
            stan.sesje.len()
        };
        let atspi = self.ekran.dostepnosc_dziala();
        let cdp = self.ekran.dostepnosc_dziala();
        let pauza = self.ekran.pauza_snapshot();
        let mut odp = Map::new();
        odp.insert("ok".to_owned(), Value::Bool(true));
        odp.insert("wstrzymane".to_owned(), Value::Bool(pauza.is_some()));
        odp.insert("sesje".to_owned(), json!(sesje));
        odp.insert("atspi".to_owned(), Value::Bool(atspi));
        odp.insert("cdp".to_owned(), Value::Bool(cdp));
        if let Some(p) = pauza {
            let opis = self.ekran.powod_pauzy();
            let mut p_opis = p.clone();
            p_opis.insert("opis".to_owned(), Value::String(opis));
            let przejete = p.get("kto").and_then(Value::as_str) == Some("wlasciciel")
                && p.get("powod").and_then(Value::as_str) == Some(POWOD_PRZEJECIA);
            odp.insert("pauza".to_owned(), Value::Object(p_opis));
            odp.insert("przejete".to_owned(), Value::Bool(przejete));
        }
        Value::Object(odp)
    }

    pub(crate) fn obsluz_ster(self: &Arc<Self>, strumien: jarvo_logika_komputera::komputer_kanal::Strumien) {
        if strumien.ustaw_timeout(Some(5.0)).is_err() {
            strumien.zamknij();
            return;
        }
        let wynik = (|| -> Result<(), ()> {
            let wiersz = jarvo_logika_komputera::komputer_kanal::czytaj_wiersz(
                |n| strumien.recv(n, &mut || Ok::<(), std::io::Error>(())),
                1 << 16,
            )
            .map_err(|_| ())?;
            let polecenie_val = if wiersz.is_empty() {
                json!({})
            } else {
                match serde_json::from_slice::<Value>(&wiersz) {
                    Ok(v) if v.is_object() => v,
                    _ => json!({}),
                }
            };
            let pid = strumien.pid_drugiej_strony(false);
            let odp = self.polecenie(&polecenie_val, pid).map_err(|_| ())?;
            let tekst = format!("{}\n", jarvo_fundament::json::dumps(&odp, false, false, None));
            let _ = strumien.sendall(tekst.as_bytes(), &mut || Ok::<(), std::io::Error>(()));
            Ok(())
        })();
        let _ = wynik;
        strumien.zamknij();
    }

    pub(crate) fn wznow_po_wiadomosci(&self, rozmowa: Option<&str>) -> io::Result<bool> {
        let pauza = match self.ekran.pauza_snapshot() {
            Some(p) => p,
            None => return Ok(false),
        };
        if pauza.get("kto").and_then(Value::as_str) != Some("flota") {
            return Ok(false);
        }
        let Some(kanban) = self.kanban.as_deref() else {
            return Ok(false);
        };
        let od_tekst = match pauza.get("od") {
            Some(v) if prawda(v) => tekst_py(Some(v)),
            _ => String::new(),
        };
        let Some(od) = parse_iso_timestamp(&od_tekst) else {
            return Ok(false);
        };
        let od = od + 1e-6;
        if !zgoda::wiadomosc_wlasciciela_po(Some(kanban), rozmowa, od) {
            return Ok(false);
        }
        {
            let _guard = zamek(&self.wewnetrzne);
            // Pauza ustawiona w trakcie sprawdzania jest nowsza od tej wiadomości, więc zostaje.
            if self.ekran.pauza_snapshot().as_ref() != Some(&pauza) {
                return Ok(false);
            }
            self.ekran.ustaw_pauze(false, None, "wlasciciel", None)?;
        }
        self.dziennik.zapisz(json!({
            "narzedzie": "ster",
            "decyzja": "wznow",
            "kto": "wiadomosc_wlasciciela"
        }));
        Ok(true)
    }

    pub(crate) fn polecenie(&self, p: &Value, pid: Option<i32>) -> io::Result<Value> {
        let co = p.get("polecenie").and_then(Value::as_str);
        let wlasciciel = self.wlasciciel(p);
        if let Some(co) = co
            && TYLKO_WLASCICIEL.contains(&co)
            && !wlasciciel
        {
            if co != "klatka" {
                self.dziennik.zapisz(json!({
                    "narzedzie": "ster",
                    "decyzja": "odmowa",
                    "zasada": format!("{co}_bez_tokenu"),
                    "pid": pid
                }));
            }
            let blad = if matches!(co, "klatka" | "przejmij" | "wejscie") {
                format!("{co}: tylko właściciel (Ekran w HQ po zalogowaniu)")
            } else {
                format!("to polecenie wydaje tylko właściciel: jarvo komputer {co}")
            };
            return Ok(json!({
                "ok": false,
                "wstrzymane": self.ekran.wstrzymane(),
                "blad": blad
            }));
        }
        if co == Some("pauza") {
            let kto = if wlasciciel { "wlasciciel" } else { "flota" };
            {
                let stan = zamek(&self.wewnetrzne);
                let rozmowa_val = p.get("rozmowa");
                let rozmowa = match rozmowa_val.and_then(Value::as_str) {
                    Some(r) => {
                        let jest = stan
                            .sesje
                            .iter()
                            .filter_map(Weak::upgrade)
                            .any(|s| s.rozmowa().as_deref() == Some(r));
                        if jest { r.to_owned() } else { String::new() }
                    }
                    None => String::new(),
                };
                if kto == "flota" && self.ekran.pauza_istnieje() {
                    let wstrzymane = self.ekran.wstrzymane_dla(if rozmowa.is_empty() {
                        None
                    } else {
                        Some(rozmowa.as_str())
                    });
                    if !wstrzymane {
                        return Ok(json!({
                            "ok": false,
                            "blad": "Inna rozmowa już czeka na przejęcie. Nie oddano okna."
                        }));
                    }
                } else {
                    self.ekran.ustaw_pauze(
                        true,
                        p.get("powod"),
                        kto,
                        if rozmowa.is_empty() {
                            None
                        } else {
                            Some(rozmowa.as_str())
                        },
                    )?;
                }
            }
            self.dziennik.zapisz(json!({
                "narzedzie": "ster",
                "decyzja": "pauza",
                "kto": kto
            }));
            return Ok(self.stan());
        }
        if co == Some("wznow") {
            {
                let _guard = zamek(&self.wewnetrzne);
                self.ekran.ustaw_pauze(false, None, "wlasciciel", None)?;
            }
            self.dziennik.zapisz(json!({"narzedzie": "ster", "decyzja": "wznow"}));
            return Ok(self.stan());
        }
        if co == Some("przejmij") {
            {
                let _guard = zamek(&self.wewnetrzne);
                self.ekran.ustaw_pauze(
                    true,
                    Some(&Value::String(POWOD_PRZEJECIA.to_owned())),
                    "wlasciciel",
                    None,
                )?;
            }
            self.dziennik.zapisz(json!({
                "narzedzie": "ster",
                "decyzja": "przejmij",
                "kto": "wlasciciel"
            }));
            return Ok(self.stan());
        }
        if co == Some("klatka") {
            return Ok(self._klatka(p));
        }
        if co == Some("wejscie") {
            return Ok(self._wejscie_wlasciciela(p));
        }
        if co == Some("stan") {
            let rozmowa_raw = p.get("rozmowa");
            self.wznow_po_wiadomosci(rozmowa_raw.and_then(Value::as_str))?;
            let mut odp = self.stan();
            if zgoda::polecenie_rozmowy(self.kanban.as_deref(), rozmowa_raw.and_then(Value::as_str)).is_some()
                && let Value::Object(map) = &mut odp
            {
                map.insert("platnosci_na_polecenie".to_owned(), Value::Bool(true));
            }
            if !wlasciciel
                && !self.ekran.wstrzymane_dla_wartosc(rozmowa_raw)
                && let Value::Object(map) = &mut odp
            {
                map.insert("wstrzymane".to_owned(), Value::Bool(false));
                map.shift_remove("pauza");
                map.shift_remove("przejete");
            }
            let wynik_uslugi =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.polecenie_uslugi)("stan", p)));
            if let Ok(v) = wynik_uslugi
                && let Value::Object(map) = &mut odp
            {
                map.insert("usluga".to_owned(), v);
            }
            return Ok(odp);
        }
        if co == Some("dziennik") {
            let n = p
                .get("n")
                .and_then(int_jezyka)
                .filter(|n| *n > 0 && *n <= 200)
                .unwrap_or(50) as usize;
            let ostatnie = self.dziennik.ostatnie();
            let start = ostatnie.len().saturating_sub(n);
            return Ok(json!({
                "ok": true,
                "wpisy": ostatnie[start..].to_vec()
            }));
        }
        if let Some(co) = co
            && matches!(co, "stop" | "okno" | "wyczysc" | "restart")
        {
            self.dziennik.zapisz(json!({"narzedzie": "ster", "decyzja": co}));
            return Ok((self.polecenie_uslugi)(co, p));
        }
        Ok(json!({
            "ok": false,
            "blad": "polecenia: stan, pauza, wznow, dziennik (właściciel: stop, okno, wyczysc, klatka, przejmij, wejscie)"
        }))
    }

    fn _klatka(&self, p: &Value) -> Value {
        let Some(s) = self.sterownik() else {
            return json!({"ok": false, "blad": "przeglądarka Jarva właśnie startuje"});
        };
        let po = p.get("po").and_then(int_jezyka).and_then(|i| u64::try_from(i).ok());
        let jakosc = p.get("jakosc").and_then(int_jezyka);
        let maks = p.get("maks").and_then(int_jezyka);
        let klatki = p.get("klatki").and_then(int_jezyka);
        let czekaj = liczba_py(p.get("czekaj"), 1.0);
        let k = match s.podglad(po, czekaj, jakosc, maks, klatki) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "blad": e.tekst}),
        };
        if k.is_null() {
            return json!({
                "ok": false,
                "blad": "przeglądarka nie ma otwartej karty albo nie dała obrazu"
            });
        }
        let pauza = self.ekran.pauza_snapshot();
        let przejete = pauza
            .as_ref()
            .map(|p| p.get("kto").and_then(Value::as_str) == Some("wlasciciel"))
            .unwrap_or(false);
        json!({
            "ok": true,
            "klatka": k,
            "wstrzymane": self.ekran.wstrzymane(),
            "przejete": przejete
        })
    }

    fn _wejscie_wlasciciela(&self, p: &Value) -> Value {
        let pauza = self.ekran.pauza_snapshot();
        let wlasciciel_pauza = pauza.as_ref().and_then(|m| m.get("kto")).and_then(Value::as_str) == Some("wlasciciel");
        if !wlasciciel_pauza {
            return json!({
                "ok": false,
                "wstrzymane": self.ekran.wstrzymane(),
                "blad": "najpierw przejmij ekran (polecenie przejmij albo jarvo komputer pauza): agent i właściciel nie działają naraz"
            });
        }
        let Some(s) = self.sterownik() else {
            return json!({"ok": false, "blad": "przeglądarka Jarva właśnie startuje"});
        };
        let z = p
            .get("zdarzenie")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let wynik = match s.wejscie_wlasciciela(&z) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "blad": e.tekst}),
        };
        let typ = match z.get("typ") {
            Some(v) if prawda(v) => tekst_py(Some(v)),
            _ => String::new(),
        };
        if !BEZ_WPISU.contains(&typ.as_str()) {
            let decyzja = if wynik.get("ok").map(prawda).unwrap_or(false) {
                "wejscie"
            } else {
                "blad"
            };
            let mut wpis = Map::new();
            wpis.insert("narzedzie".to_owned(), Value::String("wlasciciel".to_owned()));
            wpis.insert("decyzja".to_owned(), Value::String(decyzja.to_owned()));
            wpis.insert("typ".to_owned(), Value::String(przyciety(&typ, 20)));
            if typ == "adres" {
                let url = match z.get("url") {
                    Some(v) if prawda(v) => tekst_py(Some(v)),
                    _ => String::new(),
                };
                let host = zgoda::hostname_z_url(&url).unwrap_or_default();
                wpis.insert("cel".to_owned(), Value::String(przyciety(&host, 100)));
            } else if typ == "tekst" {
                let tekst = match z.get("tekst") {
                    Some(v) if prawda(v) => tekst_py(Some(v)),
                    _ => String::new(),
                };
                wpis.insert("znaki".to_owned(), json!(tekst.chars().count()));
            } else if typ == "klawisz" {
                let lista = lista_wartosci(z.get("modyfikatory"));
                let mody: Vec<String> = lista
                    .iter()
                    .take(4)
                    .map(|m| {
                        let tekst = tekst_py(Some(m));
                        przyciety(&jarvo_fundament::system::py_strip(&tekst).to_lowercase(), 10)
                    })
                    .collect();
                let klawisz = match z.get("klawisz") {
                    Some(v) if prawda(v) => tekst_py(Some(v)),
                    _ => String::new(),
                };
                let ma_skrot = mody.iter().any(|m| {
                    matches!(
                        m.as_str(),
                        "ctrl" | "control" | "alt" | "option" | "cmd" | "command" | "meta" | "super" | "win"
                    )
                });
                let wartosc = if klawisz.chars().count() == 1 && !ma_skrot {
                    "znak".to_owned()
                } else {
                    let mut czesci = mody.clone();
                    czesci.push(przyciety(&klawisz, 20));
                    czesci.join("+")
                };
                wpis.insert("klawisze".to_owned(), Value::String(wartosc));
            }
            self.dziennik.zapisz(Value::Object(wpis));
        }
        wynik
    }
}

#[cfg(test)]
mod testy {
    use super::super::pomoc_testow::rozmowa_wlasciciela;
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::time::Duration;

    #[test]
    fn wiadomosc_nie_zdejmuje_pauzy_ustawionej_w_trakcie_sprawdzania() {
        let k = Katalog::nowy();
        let dane = k.sciezka().to_owned();
        let wejscie = Wejscie::nowe(
            dane.join("komputer"),
            "t".to_owned(),
            Arc::new(|_, _| json!({})),
            Some(dane.clone()),
        );
        let rozmowa = rozmowa_wlasciciela(&dane, 60.0);
        let oddaj = json!("Zaloguj się do sklepu");
        wejscie.ekran.ustaw_pauze(true, Some(&oddaj), "flota", None).unwrap();
        assert!(wejscie.wznow_po_wiadomosci(Some(&rozmowa)).unwrap());
        assert!(!wejscie.wstrzymane());

        wejscie.ekran.ustaw_pauze(true, Some(&oddaj), "flota", None).unwrap();
        let blokada = zamek(&wejscie.wewnetrzne);
        let watek = {
            let (wejscie, rozmowa) = (Arc::clone(&wejscie), rozmowa.clone());
            std::thread::spawn(move || wejscie.wznow_po_wiadomosci(Some(&rozmowa)).unwrap())
        };
        // wiadomość jest już sprawdzona, a zdjęcie pauzy czeka na blokadę
        std::thread::sleep(Duration::from_millis(500));
        wejscie.ekran.ustaw_pauze(true, None, "wlasciciel", None).unwrap();
        drop(blokada);
        assert!(!watek.join().unwrap());
        let pauza = wejscie.ekran.pauza_snapshot().expect("pauza właściciela zniknęła");
        assert_eq!(pauza["kto"], "wlasciciel");
    }
}
