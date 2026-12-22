use super::*;

/// Ostatnie działania każdego zadania (klucz ekranu) i liczba powtórzeń ciągu na końcu historii.
pub(crate) struct Powtorki {
    historia: Mutex<IndexMap<KluczEkranu, VecDeque<(String, String)>>>,
}

impl Powtorki {
    pub(crate) fn nowy() -> Self {
        Self {
            historia: Mutex::new(IndexMap::new()),
        }
    }

    /// Ile razy pod rząd na końcu `historia` powtarza się ciąg (1 do MAKS_CYKL działań) z przejściem pod adres.
    pub(crate) fn ile(historia: &[(String, String)]) -> usize {
        let mut najwiecej = 1usize;
        for d in 1..=MAKS_CYKL {
            if historia.len() < d {
                continue;
            }
            let cykl = &historia[historia.len() - d..];
            if !cykl.iter().any(|z| z.0.as_str() == "navigate") {
                continue;
            }
            let mut n = 1usize;
            while historia.len() >= (n + 1) * d {
                let start = historia.len() - (n + 1) * d;
                let end = historia.len() - n * d;
                if &historia[start..end] == cykl {
                    n += 1;
                } else {
                    break;
                }
            }
            if n > najwiecej {
                najwiecej = n;
            }
        }
        najwiecej
    }

    pub(crate) fn gdyby(&self, klucz: &KluczEkranu, znak: &(String, String)) -> usize {
        let historia = {
            let mapa = zamek(&self.historia);
            mapa.get(klucz)
                .map(|d| d.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let mut z_znakiem = historia;
        z_znakiem.push(znak.clone());
        Self::ile(&z_znakiem)
    }

    pub(crate) fn dodaj(&self, klucz: &KluczEkranu, znak: (String, String)) -> usize {
        let mut mapa = zamek(&self.historia);
        if !mapa.contains_key(klucz) && mapa.len() >= 256 {
            mapa.shift_remove_index(0);
        }
        let maks = MAKS_CYKL * (PETLA_ODMOWA + 1);
        let deque = mapa
            .entry(klucz.clone())
            .or_insert_with(|| VecDeque::with_capacity(maks));
        if deque.len() >= maks {
            deque.pop_front();
        }
        deque.push_back(znak);
        let historia: Vec<(String, String)> = deque.iter().cloned().collect();
        Self::ile(&historia)
    }
}
