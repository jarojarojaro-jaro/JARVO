//! Rozmowa po restarcie bramy. Turę urwaną restartem Hermes oznacza `unknown` i wstrzymuje za nią całą rozmowę, aż
//! klient potwierdzi, że o tym wie (`POST /v1/runs/{id}/resolve-unknown`). Potwierdzenie niczego nie odtwarza: urwana
//! tura kończy się jako `przerwane`, a powtórzyć ją może tylko właściciel przyciskiem Ponów.
//!
//! Wiadomość, która trafiła na taką blokadę, dostaje `unknown_execution`, ale zostaje w kolejce Hermesa i po
//! potwierdzeniu ruszyłaby sama. Dlatego panel najpierw ją stamtąd zdejmuje, a dopiero potem odblokowuje rozmowę
//! i wysyła ją raz jeszcze.

use super::*;

const ZABLOKOWANA: &str = "unknown_execution";
const PONOWIONA: &str = "ponowiona_po_restarcie";
/// Po nieudanym potwierdzeniu następna próba najwcześniej po tylu sekundach.
const POTWIERDZ_PONOW_S: f64 = 10.0;

pub(super) fn blad_przerwanej() -> BladPrzebiegu {
    BladPrzebiegu::nowy(
        "przerwana_restartem",
        "Restart Jarva przerwał tę pracę. Nie została wykonana ponownie. Kliknij Ponów, jeśli ma ruszyć jeszcze raz.",
        "A Jarvo restart interrupted this work. It was not run again. Click Retry if you want to start it once more.",
    )
}

fn blad_ponowionej() -> BladPrzebiegu {
    BladPrzebiegu::nowy(
        PONOWIONA,
        "Poprzednia praca, przerwana restartem, blokowała tę rozmowę. Rozmowa jest odblokowana, wysyłam wiadomość jeszcze raz.",
        "Earlier work interrupted by a restart was blocking this conversation. It is unblocked now, sending the message again.",
    )
}

fn blad_zablokowanej() -> BladPrzebiegu {
    BladPrzebiegu::nowy(
        "rozmowa_zablokowana",
        "Ta wiadomość nie została wykonana: rozmowę blokuje wcześniejsza praca przerwana restartem i nie udało się jej \
zamknąć. Kliknij Ponów za chwilę, a jeśli to nie pomoże, zacznij nową sesję poleceniem /new.",
        "This message was not run: earlier work interrupted by a restart is blocking the conversation and could not be \
closed. Click Retry in a moment, and if that does not help, start a new session with /new.",
    )
}

pub(super) fn blad_blokady(surowy: &str) -> Option<BladPrzebiegu> {
    surowy
        .starts_with(ZABLOKOWANA)
        .then(|| blad_zablokowanej().z("szczegoly", surowy))
}

/// Wiadomość ponowiona po odblokowaniu rozmowy zachowuje miejsce w kolejce przed tymi, które przyszły po niej.
pub(super) fn miejsce_ponowionej(p: &Map<String, Value>) -> Option<f64> {
    let kod = p.get("blad").and_then(|b| b.get("kod")).and_then(Value::as_str);
    (kod == Some(PONOWIONA))
        .then(|| jako_f64(p.get("utworzony_at")))
        .flatten()
        .map(|t| t + 0.001)
}

/// Zwalnia przejęcie także po błędzie odczytu, zapisu albo anulowaniu zadania.
struct Odblokowanie<'a> {
    rej: &'a Rejestr,
    pid: &'a str,
}

impl Drop for Odblokowanie<'_> {
    fn drop(&mut self) {
        let mut st = self.rej.stan_lock();
        if st.odblokowywane.get(self.pid) == Some(&true) {
            st.odblokowywane.remove(self.pid);
        }
    }
}

impl Rejestr {
    /// Czy koniec przebiegu przejmuje odblokowanie rozmowy. Drugi raz ten sam przebieg kończy się zwykłym błędem.
    pub(super) fn przejmij_zablokowana_wew(&self, st: &mut StanWewnetrzny, pid: &str, status_map: &Value) -> bool {
        match st.odblokowywane.get(pid) {
            Some(w_toku) => *w_toku,
            None if st_txt(status_map, "status") == "failed"
                && st_txt(status_map, "error").starts_with(ZABLOKOWANA) =>
            {
                let Ok(handle) = Handle::try_current() else {
                    return false;
                };
                st.odblokowywane.insert(pid.to_owned(), true);
                let rej = self.clone();
                let pid = pid.to_owned();
                handle.spawn(async move { rej.odblokuj_i_ponow(&pid).await });
                true
            }
            None => false,
        }
    }

    /// Kończy przebieg, gdy pozwala na to status z bramy. `true`: rozstrzygnięty.
    pub(super) async fn koniec_z_bramy(&self, p: &Map<String, Value>, status_map: &Value) -> bool {
        let s = st_txt(status_map, "status");
        if BRAMA_KONCOWE.contains(&s.as_str()) {
            self.koniec_ze_statusu_async(Some(p), status_map).await;
            return true;
        }
        s == "unknown" && self.potwierdz_przerwana(p, status_map).await
    }

    /// Potwierdza bramie turę urwaną restartem i kończy jej przebieg, jeśli jeszcze trwa. Każda tura raz.
    async fn potwierdz_przerwana(&self, p: &Map<String, Value>, status_map: &Value) -> bool {
        let pid = jako_tekst(p.get("id"));
        let run_id = jako_tekst(p.get("run_id"));
        let zamek = {
            let mut st = self.stan_lock();
            if st.odblokowywane.get(&pid) == Some(&true) {
                return false;
            }
            Arc::clone(st.potwierdzane.entry(run_id.clone()).or_default())
        };
        let mut od = zamek.lock().await;
        if zegar() < *od {
            return od.is_infinite();
        }
        let profil = self.profil_bramy(p);
        if let Err(e) = self.wewn.brama.potwierdz_przerwana(&profil, &run_id, status_map).await {
            *od = zegar() + POTWIERDZ_PONOW_S;
            self.loguj(&format!(
                "jarvo-hq: przebieg {pid}: brama nie przyjęła potwierdzenia przerwanej tury ({})",
                e.kod
            ));
            return false;
        }
        *od = f64::INFINITY;
        drop(od);
        self.loguj(&format!(
            "jarvo-hq: przebieg {pid}: tura przerwana restartem bramy potwierdzona, bez powtarzania"
        ));
        // tura mogła się skończyć, a zginął tylko zapis jej końca: wtedy brama oddaje teraz wynik
        let wynik = self.wewn.brama.stan(&profil, &run_id).await.ok();
        let wynik = wynik.filter(|w| matches!(st_txt(w, "status").as_str(), "completed" | "failed"));
        let status = wynik.unwrap_or_else(|| {
            let stop = self.przebieg(&pid).is_some_and(|p| jako_prawda(p.get("stop_lokalny")));
            json!({"status": if stop { "cancelled" } else { "interrupted" }})
        });
        self.koniec_ze_statusu_async(Some(p), &status).await;
        true
    }

    /// Zamyka przerwane tury tej rozmowy wysłane przed `p`. `false`: któraś mogła zostać i dalej blokuje.
    pub(super) async fn zamknij_wczesniejsze(&self, p: &Map<String, Value>) -> bool {
        let Ok(db) = self.db() else {
            return false;
        };
        let Ok(mut lista) = db.przebiegi_watku(db.polaczenie(), &jako_tekst(p.get("watek_id")), false) else {
            return false;
        };
        let sesje = self.rodowod(p);
        let profil = self.profil_bramy(p);
        lista.retain(|q| {
            q.get("id") != p.get("id")
                && q.get("run_id").is_some_and(prawdziwa)
                && sesje.contains(&jako_tekst(q.get("sesja_id")))
        });
        lista.sort_by(|a, b| {
            let kiedy = |q: &Map<String, Value>| jako_f64(q.get("wyslany_at")).unwrap_or(0.0);
            kiedy(b).total_cmp(&kiedy(a))
        });
        let mut przerwane = Vec::new();
        let mut czekajace = Vec::new();
        for q in lista {
            // tura wykonana do końca: przed nią nic już nie blokowało
            if jako_tekst(q.get("stan")) == "gotowe" {
                break;
            }
            let run_id = jako_tekst(q.get("run_id"));
            match self.wewn.brama.stan(&profil, &run_id).await {
                Ok(s) => match st_txt(&s, "status").as_str() {
                    "unknown" => przerwane.push((q, s)),
                    "queued" if hq_rozmowy_koncowy(&q) => czekajace.push(run_id),
                    _ => {}
                },
                Err(e) if e.kod == "brak" => {}
                Err(_) => return false,
            }
        }
        // wiadomości, które w panelu dawno się nie udały, po odblokowaniu ruszyłyby w Hermesie same
        for run_id in czekajace {
            if self.wewn.brama.stop(&profil, &run_id).await.is_err() {
                return false;
            }
        }
        let mut wszystkie = true;
        for (q, s) in przerwane {
            wszystkie &= self.potwierdz_przerwana(&q, &s).await;
        }
        wszystkie
    }

    async fn odblokuj_i_ponow(&self, pid: &str) {
        let _przejecie = Odblokowanie { rej: self, pid };
        let Some(p) = self.przebieg(pid) else {
            return;
        };
        let profil = self.profil_bramy(&p);
        let run_id = jako_tekst(p.get("run_id"));
        let status = self.wewn.brama.stan(&profil, &run_id).await;
        let czeka = status.as_ref().is_ok_and(|s| st_txt(s, "status") == "queued");
        let zdjeta = czeka
            && self
                .wewn
                .brama
                .stop(&profil, &run_id)
                .await
                .is_ok_and(|s| st_txt(&s, "status") == "cancelled");
        if !zdjeta {
            // Hermes sam ją wykona albo już zaczął: ponowna wysyłka zrobiłaby to samo drugi raz
            self.stan_lock().odblokowywane.insert(pid.to_owned(), false);
            if let Ok(s) = &status
                && self.koniec_z_bramy(&p, s).await
            {
                return;
            }
            self.zamknij_wczesniejsze(&p).await;
            self.zmien(&p, mapa_z_pol(vec![("odlaczony", Value::Bool(true))]));
            self.odpytuj_start(pid);
            return;
        }
        let odblokowana = self.zamknij_wczesniejsze(&p).await;
        // Wiadomość jest już zdjęta. Ponawiamy tylko zapis, nie operacje w bramie.
        for pauza in [0, 100, 500, 2000] {
            if pauza > 0 {
                tokio::time::sleep(Duration::from_millis(pauza)).await;
            }
            if self.zapisz_odblokowanie(pid, odblokowana) {
                return;
            }
        }
        self.odpytuj_start(pid);
    }

    fn zapisz_odblokowanie(&self, pid: &str, odblokowana: bool) -> bool {
        let mut st = self.stan_lock();
        let Some(p) = self.przebieg(pid) else {
            return false;
        };
        if hq_rozmowy_koncowy(&p) {
            return true;
        }
        let zablokowana = || blad_zablokowanej().z("szczegoly", ZABLOKOWANA);
        let (stan, blad) = if jako_prawda(p.get("stop_lokalny")) {
            ("zatrzymane", None)
        } else {
            let drugi_raz = if let Some(id) = p.get("ponowienie_z").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let Some(q) = self.przebieg(id) else {
                    return false;
                };
                miejsce_ponowionej(&q).is_some()
            } else {
                false
            };
            let blad = if odblokowana && !drugi_raz {
                blad_ponowionej()
            } else {
                zablokowana()
            };
            ("blad", Some(blad))
        };
        let Some(koniec) = self.koniec_wew(&mut st, Some(&p), stan, blad, None) else {
            return false;
        };
        if jako_tekst(koniec.get("stan")) != stan {
            return false;
        }
        // To przywrócenie niewykonanej wiadomości na jej miejsce w kolejce, nie „Ponów” właściciela.
        // Następna wiadomość może już czekać za nią.
        if miejsce_ponowionej(&koniec).is_some() && self.ponow_zlecenie_wew(&mut st, pid, &koniec).is_err() {
            self.zmien_wew(
                &mut st,
                &koniec,
                mapa_z_pol(vec![("blad", Value::Object(zablokowana().0))]),
            );
        }
        true
    }

    /// Czy proces bramy, który prowadził turę, już nie żyje. `gateway.pid` zakłada każda brama przy starcie, dopiero gdy
    /// poprzednia zniknie; razem z nią przepada jej bufor dopisków.
    pub(super) fn brama_nowsza_niz_tura(&self, tura: Option<&Map<String, Value>>) -> bool {
        let Some(przyjeta) = tura.and_then(|p| jako_f64(p.get("przyjety_at"))) else {
            return false;
        };
        std::fs::metadata(self.wewn.home.join("gateway.pid"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|t| t.as_secs_f64() > przyjeta)
    }
}
