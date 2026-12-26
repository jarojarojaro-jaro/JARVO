//! Pamięci podręczne panelu: limit w bajtach zamiast liczby wpisów i pakowanie danych, po które sięga się rzadko.

use std::cell::RefCell;

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use serde_json::Value;

/// Poniżej tylu bajtów pakowanie nic nie daje.
const PAKUJ_OD: usize = 1024;

thread_local! {
    // stan deflate zajmuje 256 KB, a pakowanie idzie seriami małych bloków
    static PAKOWANIE: RefCell<Option<Compress>> = const { RefCell::new(None) };
}

/// Zwalnia bufor pakowania tego wątku po serii bloków.
pub(crate) fn koniec_pakowania() {
    PAKOWANIE.with(|p| p.borrow_mut().take());
}

/// Bajty w pamięci: krótkie wprost, dłuższe spakowane.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Blok {
    Surowy(Box<[u8]>),
    Spakowany { dane: Box<[u8]>, dlugosc: u32 },
}

impl Blok {
    pub(crate) fn surowy(dane: &[u8]) -> Self {
        Blok::Surowy(dane.into())
    }

    pub(crate) fn spakowany(dane: &[u8]) -> Self {
        let Ok(dlugosc) = u32::try_from(dane.len()) else {
            return Blok::surowy(dane);
        };
        if dane.len() < PAKUJ_OD {
            return Blok::surowy(dane);
        }
        PAKOWANIE.with(|p| {
            let mut p = p.borrow_mut();
            let z = p.get_or_insert_with(|| Compress::new(Compression::fast(), false));
            z.reset();
            let mut out = Vec::with_capacity(dane.len() + dane.len() / 1000 + 64);
            match z.compress_vec(dane, &mut out, FlushCompress::Finish) {
                Ok(flate2::Status::StreamEnd) => Blok::Spakowany {
                    dane: out.as_slice().into(),
                    dlugosc,
                },
                _ => Blok::surowy(dane),
            }
        })
    }

    /// Cały blok; `None`, gdy leży wprost (`wprost`).
    pub(crate) fn rozpakuj(&self) -> Option<Vec<u8>> {
        let Blok::Spakowany { dane, dlugosc } = self else {
            return None;
        };
        let mut out = Vec::with_capacity(*dlugosc as usize);
        Decompress::new(false)
            .decompress_vec(dane, &mut out, FlushDecompress::Finish)
            .expect("własny blok");
        Some(out)
    }

    pub(crate) fn wprost(&self) -> Option<&[u8]> {
        match self {
            Blok::Surowy(b) => Some(b),
            Blok::Spakowany { .. } => None,
        }
    }

    pub(crate) fn bajty(&self) -> usize {
        match self {
            Blok::Surowy(b) => b.len(),
            Blok::Spakowany { dane, .. } => dane.len(),
        }
    }
}

/// Przybliżona pamięć wartości JSON na stercie.
pub(crate) fn rozmiar(v: &Value) -> usize {
    const WARTOSC: usize = size_of::<Value>();
    match v {
        Value::Null | Value::Bool(_) => 0,
        Value::Number(_) => 16,
        Value::String(s) => s.capacity(),
        Value::Array(a) => a.capacity() * WARTOSC + a.iter().map(rozmiar).sum::<usize>(),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| k.capacity() + size_of::<String>() + WARTOSC + 24 + rozmiar(v))
            .sum(),
    }
}

/// Pamięć z limitem bajtów: najdawniej użyte wpisy wypadają, ostatni zostaje zawsze.
#[derive(Debug)]
pub struct PamiecBajtow<K, V> {
    wpisy: Vec<(K, V, usize)>,
    suma: usize,
    limit: usize,
}

impl<K: PartialEq, V> PamiecBajtow<K, V> {
    pub const fn nowa(limit: usize) -> Self {
        PamiecBajtow {
            wpisy: Vec::new(),
            suma: 0,
            limit,
        }
    }

    /// Wpis spełniający warunek; staje się najświeższy.
    pub fn znajdz(&mut self, pasuje: impl Fn(&K, &V) -> bool) -> Option<&V> {
        let i = self.wpisy.iter().position(|(k, v, _)| pasuje(k, v))?;
        let wpis = self.wpisy.remove(i);
        self.wpisy.push(wpis);
        self.wpisy.last().map(|(_, v, _)| v)
    }

    pub fn pobierz(&mut self, klucz: &K) -> Option<&V> {
        self.znajdz(|k, _| k == klucz)
    }

    pub(crate) fn zabierz(&mut self, klucz: &K) -> Option<V> {
        let i = self.wpisy.iter().position(|(k, _, _)| k == klucz)?;
        let (_, wartosc, bajty) = self.wpisy.remove(i);
        self.suma -= bajty;
        Some(wartosc)
    }

    /// Zapisuje wpis i oddaje klucze tych, które przez niego wypadły.
    pub fn zapisz(&mut self, klucz: K, wartosc: V, bajty: usize) -> Vec<K> {
        self.zabierz(&klucz);
        self.wpisy.push((klucz, wartosc, bajty));
        self.suma += bajty;
        let mut ile = 0;
        while self.suma > self.limit && ile + 1 < self.wpisy.len() {
            self.suma -= self.wpisy[ile].2;
            ile += 1;
        }
        self.wpisy.drain(..ile).map(|(k, _, _)| k).collect()
    }

    pub(crate) fn zostaw(&mut self, zostaje: impl Fn(&K) -> bool) {
        self.wpisy.retain(|(k, _, _)| zostaje(k));
        self.suma = self.wpisy.iter().map(|(_, _, b)| b).sum();
    }

    pub(crate) fn clear(&mut self) {
        self.wpisy.clear();
        self.suma = 0;
    }

    pub(crate) fn len(&self) -> usize {
        self.wpisy.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.wpisy.is_empty()
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn blok_oddaje_te_same_bajty() {
        for n in [0, 1, PAKUJ_OD - 1, PAKUJ_OD, 300_000] {
            let mut x = 7u32;
            let losowe: Vec<u8> = (0..n)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (x >> 24) as u8
                })
                .collect();
            let powtarzalne = vec![b'a'; n];
            for dane in [losowe, powtarzalne] {
                let b = Blok::spakowany(&dane);
                let z = b.rozpakuj().unwrap_or_else(|| b.wprost().unwrap().to_vec());
                assert!(z == dane, "{n} bajtów");
            }
        }
        koniec_pakowania();
    }

    #[test]
    fn limit_bajtow_wypycha_najdawniej_uzyte() {
        let mut p = PamiecBajtow::nowa(100);
        assert!(p.zapisz("a", 1, 40).is_empty());
        assert!(p.zapisz("b", 2, 40).is_empty());
        assert_eq!(p.pobierz(&"a"), Some(&1));
        assert_eq!(p.zapisz("c", 3, 40), ["b"]);
        assert!(p.zapisz("a", 4, 10).is_empty(), "podmiana liczy się raz");
        assert_eq!(p.zapisz("d", 5, 500), ["c", "a"], "za duży wpis zostaje sam");
        assert_eq!((p.len(), p.pobierz(&"d")), (1, Some(&5)));
    }
}
