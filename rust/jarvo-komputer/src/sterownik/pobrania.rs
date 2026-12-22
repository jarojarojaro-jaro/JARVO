use super::*;

impl Sterownik {
    pub(crate) fn pobranie_start(&self, p: &Value) {
        let guid = tekst_lub_pusty(p.get("guid"));
        let nazwa = tekst_lub(p.get("suggestedFilename"), "pobrany-plik");
        {
            let mut stan = self.stan();
            stan.pobrania_start += 1;
        }
        for okno in self.okna() {
            let mut d = okno.stan();
            d.laduje = 0.0;
        }
        if crate::przegladarka::wykonywalny(&nazwa) {
            {
                let mut stan = self.stan();
                stan.pobrania.insert(
                    guid.clone(),
                    json!({"nazwa": &nazwa, "odrzucone": true}),
                );
                zwieksz_statystyke_w(&mut stan, "odrzucone");
            }
            self.log(format!(
                "sterownik: pobranie odrzucone (plik wykonywalny .{})",
                crate::przegladarka::rozszerzenie(&nazwa)
            ));
            let _ = self.cdp_czas(
                "",
                "Browser.cancelDownload",
                json!({"guid": &guid}),
                5.0,
            );
            return;
        }
        {
            let mut stan = self.stan();
            stan.pobrania.insert(
                guid,
                json!({"nazwa": &nazwa, "odrzucone": false}),
            );
        }
    }

    pub(crate) fn pobranie_postep(&self, p: &Value) {
        let guid = tekst_lub_pusty(p.get("guid"));
        let stan_wart = p.get("state").and_then(Value::as_str);
        let (wpis_nazwa, wpis_odrzucone) = {
            let stan = self.stan();
            match stan.pobrania.get(&guid) {
                Some(wpis) => (
                    wpis
                        .get("nazwa")
                        .and_then(Value::as_str)
                        .unwrap_or("pobrany-plik")
                        .to_owned(),
                    wpis
                        .get("odrzucone")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                ),
                None => ("pobrany-plik".to_owned(), false),
            }
        };
        let file_path = tekst_lub_pusty(p.get("filePath"));
        let plik = if file_path.is_empty() {
            self.w_toku.join(&guid)
        } else {
            PathBuf::from(file_path)
        };
        match stan_wart {
            Some("completed") => {
                let cel_nazwa =
                    crate::przegladarka::bezpieczna_nazwa(&wpis_nazwa, &self.pobrane);
                let cel = self.pobrane.join(&cel_nazwa);
                let cel_nazwa_str = cel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                if wpis_odrzucone
                    || crate::przegladarka::wykonywalny(&wpis_nazwa)
                    || crate::przegladarka::wykonywalny(cel_nazwa_str)
                {
                    let _ = std::fs::remove_file(&plik);
                    return;
                }
                match std::fs::rename(&plik, &cel) {
                    Ok(()) => {
                        {
                            let mut stan = self.stan();
                            zwieksz_statystyke_w(&mut stan, "pobrane");
                        }
                        self.log(format!(
                            "sterownik: pobrany plik zapisany ({cel_nazwa_str})"
                        ));
                    }
                    Err(e) => {
                        self.log(format!(
                            "sterownik: nie przeniosłem pobranego pliku ({e})"
                        ));
                    }
                }
                {
                    let mut stan = self.stan();
                    stan.pobrania.remove(&guid);
                }
            }
            Some("canceled") => {
                {
                    let mut stan = self.stan();
                    stan.pobrania.remove(&guid);
                }
                let _ = std::fs::remove_file(&plik);
            }
            _ => {}
        }
    }
}
