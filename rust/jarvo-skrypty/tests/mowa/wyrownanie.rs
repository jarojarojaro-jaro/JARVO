use super::mowa::{modul, sukces};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn slownik() -> Value {
    let mut v = json!({"<pad>":0,"<s>":1,"</s>":2,"<unk>":3,"|":4,"-":5});
    for (i, c) in "abcdefghijklmnoprstuvwxyzóąćęłńśźż".chars().enumerate() {
        v[c.to_string()] = json!(6 + i);
    }
    v
}

// Sesja ONNX zwraca prawdopodobne litery w ramkach z tonem, a blank w ciszy.
const SESJA: &str = r#"
import numpy as np
class Sesja:
    def __init__(self, path, **kw): Path('model.txt').write_text(Path(path).name)
    def get_inputs(self): return [SimpleNamespace(name='input_values')]
    def run(self, outputs, inputs):
        data = inputs['input_values'][0]
        v = np.array([data[i:i+400].var() for i in range(0, len(data)-399, 320)])
        tone = v > .3 * v.max()
        logits = np.full((1,len(v),len(x['slownik'])), -10., dtype=np.float32)
        logits[0,:,6:] = np.where(tone,6.,0.)[:,None]
        logits[0,:,0] = np.where(tone,0.,6.)
        logits[0,:,4] = np.where(tone,0.,4.)
        return [logits]
sys.modules['onnxruntime'] = SimpleNamespace(SessionOptions=SimpleNamespace, InferenceSession=Sesja)
"#;

fn transkrypcja(kat: &Path, segment: Value, model: &str, sesja: &str) -> Option<(Value, String)> {
    let adapter = r#"
import wave
with wave.open('nagranie.wav','wb') as w:
    w.setparams((1,2,16000,0,'NONE','NONE'))
    w.writeframes(Path('pcm').read_bytes())
def katalog():
    Path('wywolanie').touch()
    if x['blad']: raise m.BrakModelu(x['blad'])
    return Path('wav2vec2-pl')
m.katalog_wyrownania = katalog
m.to_wav = lambda src, *args: src
m.load = lambda: SimpleNamespace(recognize=lambda path: [SimpleNamespace(**x['odcinek'])])
sys.exit(m.main(x['args']))"#;
    let dane = json!({"odcinek":segment,"slownik":slownik(),"blad":model,
                      "args":["nagranie.wav","--json","s.json","--wyrownaj"]});
    let w = modul("jarvo-stt", &format!("{sesja}\n{adapter}"), dane)
        .current_dir(kat)
        .env("JARVO_STT_LOCK", kat.join("stt.lock"))
        .env("JARVO_MODELS_DIR", kat.join("models"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&w.stderr);
    if !sesja.is_empty() && err.contains("ModuleNotFoundError: No module named 'numpy'") {
        eprintln!("{err}");
        return None;
    }
    sukces(&w);
    let json = serde_json::from_slice(&fs::read(kat.join("s.json")).unwrap()).unwrap();
    Some((json, err.into_owned()))
}

#[test]
fn czasy_polskiej_mowy_wedlug_tonow() {
    let t = tempdir().unwrap();
    let kat = t.path();
    fs::create_dir(kat.join("wav2vec2-pl")).unwrap();
    fs::write(kat.join("wav2vec2-pl/vocab.json"), slownik().to_string()).unwrap();
    let mut pcm = vec![0; 64000];
    for (od, do_) in [(0.30, 0.50), (0.60, 0.70), (0.80, 1.10)] {
        for i in (od * 16000.) as usize..(do_ * 16000.) as usize {
            let fala = (std::f64::consts::TAU * 440. * i as f64 / 16000.).sin();
            pcm[2 * i..2 * i + 2].copy_from_slice(&((0.5 * fala * 32767.) as i16).to_le_bytes());
        }
    }
    fs::write(kat.join("pcm"), pcm).unwrap();
    let s = json!({"start":0.2,"end":1.3,"text":"Ala nie śpi.","tokens":[" Ala"," nie"," śpi."],
                   "timestamps":[0.38-0.2,0.68-0.2,0.88-0.2]});
    let Some((v, err)) = transkrypcja(kat, s, "", SESJA) else {
        return;
    };
    assert_eq!(fs::read_to_string(kat.join("model.txt")).unwrap(), "model_int8.onnx");
    assert_eq!(v["wyrownanie"], "wav2vec2-pl");
    assert_eq!(
        v["words"],
        json!([[0.28, 0.5, "Ala"], [0.58, 0.7, "nie"], [0.78, 1.1, "śpi."]])
    );
    assert!(err.contains("nowy czas ma 3 z 3 słów"));
}

#[test]
fn liczba_i_rozrzucone_litery() {
    let mut plan = ['-'; 70];
    for (start, tekst) in [
        (5, "mmaamm"),
        (12, "dwadzieściaaaa"),
        (27, "llaatt"),
        (34, "t"),
        (64, "ak"),
    ] {
        for (cel, c) in plan[start..].iter_mut().zip(tekst.chars()) {
            *cel = c;
        }
    }
    let slowa = json!([
        [0.15, 0.25, "mam"],
        [0.3, 0.5, "20"],
        [0.6, 0.7, "lat"],
        [0.8, 1.0, "tak"]
    ]);
    let dane = json!([plan.iter().collect::<String>(), slownik(), slowa]);
    let kod = r#"import numpy as np
plan, vocab, words = x
lp = np.zeros((len(plan),len(vocab)))
for i,c in enumerate(plan):
    lp[i,vocab['<pad>' if c=='-' else c]] = 6.
    if c=='-': lp[i,vocab['|']] = 4.
lp -= np.log(np.exp(lp).sum(-1, keepdims=True))
lp = np.concatenate([lp,lp[:,6:].max(-1,keepdims=True)],axis=1)
wynik(m.ctc_odcinek(lp,0.,words,vocab))"#;
    let w = modul("jarvo-stt", kod, dane).output().unwrap();
    if String::from_utf8_lossy(&w.stderr).contains("ModuleNotFoundError: No module named 'numpy'") {
        eprintln!("brak numpy");
        return;
    }
    assert_eq!(
        serde_json::from_str::<Value>(sukces(&w)).unwrap(),
        json!([
            [0.08, 0.22, "mam"],
            [0.22, 0.52, "20"],
            [0.52, 0.66, "lat"],
            [0.8, 1.0, "tak"]
        ])
    );
}

#[test]
fn inny_jezyk_i_brak_modelu_zostawiaja_czasy_parakeeta() {
    let brak = "model wav2vec2-pl się nie pobrał: brak sieci";
    for (slowa, blad, komunikat, koniec) in [
        (["this", "is", "fine"], "", "dla polskiej mowy", 0.92),
        (["nie", "ma", "się"], brak, "bez wyrównania słów", 0.845),
    ] {
        let t = tempdir().unwrap();
        let kat = t.path();
        fs::write(kat.join("pcm"), [0; 64000]).unwrap();
        let s = json!({"start":0.0,"end":1.0,"text":slowa.join(" "),"tokens":slowa.map(|w| format!(" {w}")),
                       "timestamps":[0.1,0.3,0.5]});
        let (v, err) = transkrypcja(kat, s, blad, "").unwrap();
        assert_eq!(kat.join("wywolanie").exists(), !blad.is_empty());
        assert!(v.get("wyrownanie").is_none());
        assert_eq!(
            v["words"],
            json!([[0.1, 0.3, slowa[0]], [0.3, 0.5, slowa[1]], [0.5, koniec, slowa[2]]])
        );
        assert!(err.contains(komunikat), "{err}");
    }
}
