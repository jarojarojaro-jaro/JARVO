//! Model multilingual-e5-small w ONNX (int8) z tokenizerem Hugging Face.

use std::fmt;
use std::path::Path;
use std::slice;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::wczytaj_json;
use jarvo_fundament::skrot;
use jarvo_skarbiec::wektory::Osadzacz;
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use serde_json::Value;
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

use crate::blad;

const NAZWA: &str = "multilingual-e5-small";
const PLIK_MODELU: &str = "model_quantized.onnx";
/// Dłuższy tekst obcina tokenizer.
const MAX_TOKENOW: usize = 512;

pub(crate) struct Model {
    id: String,
    wymiar: usize,
    tokenizer: Tokenizer,
    typy_tokenow: bool,
    sesja: Mutex<Session>,
    pytania: Pierwszenstwo,
}

/// Licznik pytań, na które ktoś czeka przed turą: wektory notatek ustępują im po każdym tekście.
#[derive(Default)]
struct Pierwszenstwo(AtomicUsize);

impl Pierwszenstwo {
    fn pytanie<T>(&self, licz: impl FnOnce() -> T) -> T {
        struct Zwolnij<'a>(&'a AtomicUsize);
        impl Drop for Zwolnij<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Release);
            }
        }
        self.0.fetch_add(1, Ordering::Release);
        let _zwolnij = Zwolnij(&self.0);
        licz()
    }

    fn ustap(&self) {
        while self.0.load(Ordering::Acquire) > 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)
    }
}

/// `multilingual-e5-small@<rewizja>` ze znacznika instalatora, a bez niego z sumy pliku modelu.
fn id_modelu(katalog: &Path) -> Result<String, Blad> {
    let znacznik = wczytaj_json(&katalog.join(".jarvo-model.json"));
    let rewizja = znacznik.get("rewizja").and_then(Value::as_str).unwrap_or_default();
    if !rewizja.is_empty() {
        return Ok(format!("{NAZWA}@{}", rewizja.chars().take(12).collect::<String>()));
    }
    let suma = skrot::plik_hex(&katalog.join(PLIK_MODELU), &mut || Ok(()))?;
    Ok(format!("{NAZWA}@sha256-{}", &suma[..12]))
}

fn blad_modelu(e: impl fmt::Display) -> Blad {
    blad(format!("model: {e}"))
}

impl Model {
    pub(crate) fn wczytaj(katalog: &Path, biblioteka: &Path, watki: usize) -> Result<Self, Blad> {
        let srodowisko = ort::init_from(biblioteka)
            .map_err(blad_modelu)?
            .with_telemetry(false)
            .build()
            .map_err(blad_modelu)?;
        let sesja = Session::builder(&srodowisko)
            .map_err(blad_modelu)?
            // bez areny pamięć po dużej paczce wraca do systemu
            .with_execution_providers([ep::CPU::default().with_arena_allocator(false).build()])
            .map_err(blad_modelu)?
            .with_intra_threads(watki.max(1))
            .map_err(blad_modelu)?
            .with_inter_threads(1)
            .map_err(blad_modelu)?
            .commit_from_file(katalog.join(PLIK_MODELU))
            .map_err(blad_modelu)?;
        let mut tokenizer = Tokenizer::from_file(katalog.join("tokenizer.json")).map_err(blad_modelu)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENOW,
                ..Default::default()
            }))
            .map_err(blad_modelu)?
            .with_padding(Some(PaddingParams::default()));
        let mut model = Self {
            id: id_modelu(katalog)?,
            wymiar: 0,
            typy_tokenow: sesja.inputs().iter().any(|w| w.name() == "token_type_ids"),
            tokenizer,
            sesja: Mutex::new(sesja),
            pytania: Pierwszenstwo::default(),
        };
        model.wymiar = model.osadz(&["query: test".to_owned()])?[0].len();
        Ok(model)
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn wymiar(&self) -> usize {
        self.wymiar
    }

    /// Wektory pytania, na które czeka przypomnienie: wyprzedzają wektory notatek.
    pub(crate) fn osadz_pytanie(&self, teksty: &[String]) -> Result<Vec<Vec<f32>>, Blad> {
        self.pytania.pytanie(|| self.osadz(teksty))
    }

    /// Wektory notatek po jednym tekście, żeby pytanie czekało najwyżej na jeden.
    pub(crate) fn osadz_notatki(&self, teksty: &[String]) -> Result<Vec<Vec<f32>>, Blad> {
        let mut wektory = Vec::with_capacity(teksty.len());
        for tekst in teksty {
            self.pytania.ustap();
            wektory.append(&mut self.osadz(slice::from_ref(tekst))?);
        }
        Ok(wektory)
    }

    /// Średnia ukrytych stanów po tokenach z maską, znormalizowana do długości 1.
    fn osadz(&self, teksty: &[String]) -> Result<Vec<Vec<f32>>, Blad> {
        if teksty.is_empty() {
            return Ok(Vec::new());
        }
        let kodowania = self
            .tokenizer
            .encode_batch(teksty.iter().map(String::as_str).collect(), true)
            .map_err(blad_modelu)?;
        let dlugosc = kodowania[0].len();
        let pole = |wartosci: fn(&tokenizers::Encoding) -> &[u32]| -> Vec<i64> {
            kodowania
                .iter()
                .flat_map(|k| wartosci(k).iter().map(|x| i64::from(*x)))
                .collect()
        };
        let ksztalt = [teksty.len(), dlugosc];
        let maska = pole(tokenizers::Encoding::get_attention_mask);
        let mut wejscia = ort::inputs![
            "input_ids" => Tensor::from_array((ksztalt, pole(tokenizers::Encoding::get_ids))).map_err(blad_modelu)?,
            "attention_mask" => Tensor::from_array((ksztalt, maska.clone())).map_err(blad_modelu)?,
        ];
        if self.typy_tokenow {
            let typy = Tensor::from_array((ksztalt, vec![0i64; maska.len()])).map_err(blad_modelu)?;
            wejscia.push(("token_type_ids".into(), typy.into()));
        }
        let mut sesja = self.sesja.lock().unwrap_or_else(PoisonError::into_inner);
        let wynik = sesja.run(wejscia).map_err(blad_modelu)?;
        let (_, ukryte) = wynik[0].try_extract_tensor::<f32>().map_err(blad_modelu)?;
        let wymiar = ukryte.len() / maska.len();
        Ok(ukryte
            .chunks_exact(dlugosc * wymiar)
            .zip(maska.chunks_exact(dlugosc))
            .map(|(stany, maska)| srednia(stany, maska, wymiar))
            .collect())
    }
}

fn srednia(stany: &[f32], maska: &[i64], wymiar: usize) -> Vec<f32> {
    let mut suma = vec![0f32; wymiar];
    for (token, _) in stany.chunks_exact(wymiar).zip(maska).filter(|(_, m)| **m != 0) {
        for (s, x) in suma.iter_mut().zip(token) {
            *s += x;
        }
    }
    let ile = maska.iter().sum::<i64>().max(1) as f32;
    suma.iter_mut().for_each(|x| *x /= ile);
    let norma = suma.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    suma.iter_mut().for_each(|x| *x /= norma);
    suma
}

impl Osadzacz for Model {
    fn model(&self) -> String {
        self.id.clone()
    }

    fn osadz(&self, teksty: &[String], _czas_s: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad> {
        self.osadz_notatki(teksty).map(Some)
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn srednia_pomija_dopelnienie_i_ma_dlugosc_jeden() {
        let v = srednia(&[3.0, 0.0, 3.0, 8.0, 100.0, 100.0], &[1, 1, 0], 2);
        assert_eq!(v, [0.6, 0.8]);
    }

    #[test]
    fn notatki_ustepuja_pytaniu_i_ruszaja_po_nim() {
        let p = Pierwszenstwo::default();
        let kolejnosc = Mutex::new(Vec::new());
        thread::scope(|s| {
            p.pytanie(|| {
                s.spawn(|| {
                    p.ustap();
                    kolejnosc.lock().unwrap().push("notatki");
                });
                thread::sleep(Duration::from_millis(50));
                kolejnosc.lock().unwrap().push("pytanie");
            });
        });
        assert_eq!(*kolejnosc.lock().unwrap(), ["pytanie", "notatki"]);
        // błąd albo panika w pytaniu nie zatrzymuje notatek
        let panika = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.pytanie(|| panic!("model"))));
        assert!(panika.is_err());
        p.ustap();
    }
}
