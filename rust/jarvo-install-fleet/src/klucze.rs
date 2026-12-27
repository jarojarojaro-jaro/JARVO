//! Klucze i wpisy MCP w `config.yaml` zainstalowanych profili, dla `jarvo telefon` i `jarvo local-ai`.

use std::path::{Path, PathBuf};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne;
use serde_json::{Map, Value};

use crate::{operacje, yaml};

fn config(dane: &Path, agent: &str) -> PathBuf {
    dane.join("profiles").join(agent).join("config.yaml")
}

/// Ustawia klucze (`a.b.c`) w pliku; `true`, gdy plik się zmienił.
pub(crate) fn w_pliku(plik: &Path, klucze: &Map<String, Value>) -> Result<bool, Blad> {
    let blokada = operacje::zamek_configu(plik)?;
    let mut cfg = yaml::wczytaj_mape(plik)?;
    let zmiana = operacje::ustaw_klucze(&mut cfg, klucze) && yaml::zapisz_lf(plik, &Value::Object(cfg))?;
    blokada.zwolnij()?;
    Ok(zmiana)
}

/// `{agent: {klucz: wartość}}` w zainstalowanych profilach; zwraca zmienione profile.
pub fn w_profilach(dane: &Path, klucze: &Value) -> Result<Vec<String>, Blad> {
    let Value::Object(agenci) = klucze else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "klucze profili to nie słownik"));
    };
    let mut zmienione = Vec::new();
    for (agent, wartosci) in agenci {
        let plik = config(dane, agent);
        let Value::Object(wartosci) = wartosci else { continue };
        if !plik.is_file() {
            continue;
        }
        let dawne = przenosne::czytaj(&plik, 10)?;
        if w_pliku(&plik, wartosci)? && przenosne::czytaj(&plik, 10)? != dawne {
            zmienione.push(agent.clone());
        }
    }
    Ok(zmienione)
}

/// Wpis serwera MCP `nazwa` w profilach: słownik, `false` bez wpisu, `null` bez profilu.
pub fn wpisy_mcp(dane: &Path, agenci: &[String], nazwa: &str) -> Result<Value, Blad> {
    let mut wynik = Map::new();
    for agent in agenci {
        let wpis = match yaml::wczytaj_plik(&config(dane, agent))? {
            None => Value::Null,
            Some(cfg) => match cfg.get("mcp_servers").and_then(|s| s.get(nazwa)) {
                Some(w @ Value::Object(_)) => w.clone(),
                _ => Value::Bool(false),
            },
        };
        wynik.insert(agent.clone(), wpis);
    }
    Ok(Value::Object(wynik))
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn klucze_i_wpisy_profili() {
        let t = tempfile::tempdir().unwrap();
        for (agent, tresc) in [
            (
                "jarvo",
                "model:\n  default: a\nmcp_servers:\n  phone:\n    command: x\n",
            ),
            ("jarvo-a", "model:\n  default: a\n"),
        ] {
            fs::create_dir_all(t.path().join("profiles").join(agent)).unwrap();
            fs::write(config(t.path(), agent), tresc).unwrap();
        }
        let agenci = ["jarvo", "jarvo-a", "brak"].map(str::to_owned);
        assert_eq!(
            wpisy_mcp(t.path(), &agenci, "phone").unwrap(),
            json!({"jarvo": {"command": "x"}, "jarvo-a": false, "brak": null})
        );
        let klucze = json!({
            "jarvo": {"model.default": "a"},
            "jarvo-a": {"model.default": "b", "mcp_servers.phone.command": "y"},
            "brak": {"model.default": "b"}
        });
        assert_eq!(w_profilach(t.path(), &klucze).unwrap(), ["jarvo-a"]);
        assert!(w_profilach(t.path(), &klucze).unwrap().is_empty());
        assert_eq!(
            wpisy_mcp(t.path(), &agenci[1..2], "phone").unwrap(),
            json!({"jarvo-a": {"command": "y"}})
        );
        assert!(!t.path().join("profiles").join("brak").exists());
    }
}
