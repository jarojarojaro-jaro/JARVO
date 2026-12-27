mod mowa;
#[path = "mowa/wyrownanie.rs"]
mod wyrownanie;

use jarvo_narzedzia::infra_jarvo_tts_pl::normalizuj;
use mowa::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use tempfile::tempdir;

#[test]
fn daty_kwoty_godziny_numery_i_skroty() {
    for w in include_str!("mowa/normalizacja.tsv").lines() {
        let (tekst, oczekiwany) = w.split_once('\t').unwrap();
        assert_eq!(normalizuj(tekst), oczekiwany, "{tekst}");
    }
}

#[test]
fn angielskie_wstawki_i_zwykly_tekst() {
    for tekst in [
        "Dzięki za {feedback}, wrzucę to na {Slack}a.",
        "Zanim zaczniemy gotować, umyjmy ręce. Czy mam włączyć światło w kuchni?",
    ] {
        assert_eq!(normalizuj(tekst), tekst);
    }
    assert_eq!(normalizuj("Po {PDF}ie 5 zł."), "Po {PDF}ie pięć złotych.");
    let tekst = normalizuj("Mamy 7 dni, 24 h, 365 dni w roku i 1000 pomysłów.");
    assert!(!tekst.contains(char::is_numeric));
}

#[test]
fn symbole_matcha() {
    let kod = "wynik([m.SYMBOLE, m.SYMBOL_ID, *map(m.na_id, x)])";
    let v = wynik(&mut modul("jarvo_tts_matcha.py", kod, json!(["ab", "a☃b"])));
    assert_eq!(v[0].as_array().unwrap().len(), 179);
    assert_eq!(v[0][0], "_");
    assert_eq!(v[0][178], "̃");
    assert_eq!(v[1][" "], 16);
    assert_eq!(v[1]["'"], 176);
    assert_eq!(v[2], json!([0, v[1]["a"], 0, v[1]["b"], 0]));
    assert_eq!(v[3], v[2]);
}

#[test]
fn fonemy_espeak_jak_w_treningu() {
    let teksty = json!([
        "Cześć, jestem robotem. Czy mogę ci w czymś pomóc?",
        "Dr Nowak mówi: „to jest test” — naprawdę!",
        "Serio? To niesamowite!"
    ]);
    let kod = "import phonemizer, espeakng_loader\nwynik(list(map(m.fonemy, x)))";
    let w = modul("jarvo_tts_matcha.py", kod, teksty).output().unwrap();
    let err = String::from_utf8_lossy(&w.stderr);
    if ["phonemizer", "espeakng_loader"]
        .iter()
        .any(|p| err.contains(&format!("ModuleNotFoundError: No module named '{p}'")))
    {
        eprintln!("{err}");
        return;
    }
    assert_eq!(
        serde_json::from_str::<Value>(sukces(&w)).unwrap(),
        json!([
            "tʃˈɛɕtɕ, jˌɛstɛm rɔbˈɔtɛm. tʃɨ mˈɔɡɛ tɕi f tʃˈɨmɕ pˈɔmuts?",
            "dˈɔktɔr nˈɔvak mˈuvi: tɔ jɛst tˈɛst, naprˈavdɛ!",
            "sˈɛrjɔ? tɔ ɲʲˌɛsamɔvˈitɛ!"
        ])
    );
}

#[test]
fn glosy_domyslny_i_pauzy() {
    let kod =
        "wynik([m.DOMYSLNY_GLOS, sorted(m.GLOSY), sorted(g['katalog'] for g in m.MATCHA_GLOSY.values()), m.PAUZY_PL])";
    let v = wynik(&mut modul("jarvo-tts", kod, Value::Null));
    assert_eq!(v[0], "pl-PL-Matcha-Meski");
    assert_eq!(
        v[1],
        json!(["en-US-Paradee", "pl-PL-Matcha-Damski", "pl-PL-Matcha-Meski"])
    );
    assert_eq!(v[2], json!(["damski", "meski"]));
    assert_eq!(v[3]["zdanie"], 0.33);
    assert_eq!(v[3]["akapit"], 1.0);
}

#[test]
fn akapity_i_zdania() {
    let a = "Spotkanie 11.10.2026 r. o godz. 15:30, np. w HQ.";
    let b = "Nowy akapit: dr Nowak mówi.";
    let dane = json!([format!("{a} Potem przerwa.\n\n{b} Koniec!"), " \n\n "]);
    let v = wynik(&mut modul("jarvo-tts", "wynik(list(map(m.podziel_akapity, x)))", dane));
    assert_eq!(v, json!([[[a, "Potem przerwa."], [b, "Koniec!"]], []]));
}

#[test]
fn dlugie_zdanie_w_kawalkach() {
    let zdanie = ["to jest dość długi fragment zdania"; 30].join(", ") + ".";
    let v = wynik(&mut modul(
        "jarvo-tts",
        "wynik(m._kawalki_tekstu(*x))",
        json!([zdanie, 120]),
    ));
    let czesci: Vec<_> = v.as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(czesci.len() > 5 && czesci.iter().all(|s| s.chars().count() <= 120));
    assert_eq!(czesci.join(" ").replace(" ,", ","), zdanie);
}

fn odmowa(kat: &Path, args: &[&str], powod: &str) {
    let w = cli("jarvo-tts").current_dir(kat).args(args).output().unwrap();
    assert_eq!(w.status.code(), Some(2), "{w:?}");
    assert!(std::str::from_utf8(&w.stderr).unwrap().contains(powod), "{w:?}");
}

#[test]
fn nieznany_glos_w_zadaniu_i_argumentach() {
    let t = tempdir().unwrap();
    let wsad = json!([{"tekst":"Test.", "wyjscie":t.path().join("a.wav"), "glos":"pl-PL-Nikt"}]);
    fs::write(t.path().join("z.json"), wsad.to_string()).unwrap();
    odmowa(t.path(), &["--wsad", "z.json"], "pl-PL-Nikt");
    odmowa(
        t.path(),
        &["Test.", "-o", "a.wav", "--glos", "pl-PL-Nikt"],
        "pl-PL-Nikt",
    );
}

#[test]
fn tekst_z_pliku_hermesa() {
    let t = tempdir().unwrap();
    let a = t.path().join("a.wav");
    let glos = "pl-PL-Matcha-Damski";
    fs::write(t.path().join("input.txt"), "-5 stopni? Dzień dobry.\n").unwrap();
    fs::write(t.path().join("pusty.txt"), "  \n").unwrap();
    let args = json!(["--plik", t.path().join("input.txt"), "-o", a, "--glos", glos]);
    let kod = "m.wykonaj = lambda modele, zadania: zadania\nsys.exit(m.main(x))";
    let v = wynik(&mut modul("jarvo-tts", kod, args));
    assert_eq!(
        v,
        json!([{"tekst":"-5 stopni? Dzień dobry.","wyjscie":a,"szybkosc":1.0,"glos":glos}])
    );
    odmowa(t.path(), &["--plik", "pusty.txt", "-o", "b.wav"], "pusty tekst");
    odmowa(
        t.path(),
        &["Tekst.", "--plik", "input.txt", "-o", "b.wav"],
        "tekst albo --plik",
    );
}

#[test]
fn wynik_wsadu_z_ukosnikami_i_czasem() {
    let t = tempdir().unwrap();
    let a = t.path().join("a.wav");
    let kod = r#"model = SimpleNamespace(rate=22050, mow=lambda s, tempo: ([0.] * 2205, [(0., .1, s)]))
m.zapisz_wav = lambda *a: None
wynik(m.wykonaj({m.DOMYSLNY_GLOS: model}, x))"#;
    let v = wynik(&mut modul(
        "jarvo-tts",
        kod,
        json!([{"tekst":"Dzień dobry.","wyjscie":a}]),
    ));
    let sciezka = a.to_str().unwrap().replace('\\', "/");
    assert_eq!(
        v,
        json!([{"wyjscie":sciezka,"sekundy":0.1,"zdania":[[0.0,0.1,"Dzień dobry."]]}])
    );
}

#[test]
fn pomoc_utf8() {
    let w = cli("jarvo-tts").arg("--help").output().unwrap();
    let pomoc = sukces(&w);
    assert!(pomoc.contains("Głosy:") && pomoc.contains("syntetyczny głos żeński"));
}

#[test]
fn modele_przypiete_w_manifescie() {
    let kod = "wynik([m.wpisy_modeli(Path(x)), sorted(m.MODELE), m.QUANT])";
    let v = wynik(&mut modul("jarvo-stt", kod, json!(repo())));
    assert_eq!(v[1], json!(["parakeet", "silero-vad"]));
    assert_eq!(v[2], "int8");
    assert_eq!(v[0].as_object().unwrap().len(), 2);
    let parakeet = [
        "encoder-model.int8.onnx",
        "decoder_joint-model.int8.onnx",
        "vocab.txt",
        "config.json",
    ];
    for (nazwa, cele) in [("parakeet", &parakeet[..]), ("silero-vad", &["silero_vad.onnx"][..])] {
        let wpis = &v[0][nazwa];
        let rev = wpis["rewizja"].as_str().unwrap();
        assert_eq!(rev.len(), 40);
        assert_eq!(wpis["kiedy"], "przy-uzyciu");
        let pliki = wpis["pliki"].as_array().unwrap();
        for p in pliki {
            let url = p["url"].as_str().unwrap();
            assert!(url.starts_with("https://huggingface.co/") && url.contains(&format!("/resolve/{rev}/")));
            assert_eq!(p["sha256"].as_str().unwrap().len(), 64);
            assert!(p["rozmiar"].as_u64().unwrap() > 0);
        }
        for cel in cele {
            assert!(pliki.iter().any(|p| p["cel"] == *cel), "{cel}");
        }
    }
}

#[test]
fn bez_manifestu_nie_pobiera() {
    let t = tempdir().unwrap();
    let kod = "m.__file__ = x\nwynik(m.repo_jarva())";
    let mut cmd = modul("jarvo-stt", kod, json!(t.path().join("infra/bin/jarvo-stt")));
    let w = cmd.output().unwrap();
    assert!(!w.status.success());
    let err = String::from_utf8_lossy(&w.stderr);
    assert!(err.contains("BrakModelu:") && err.contains("niczego nie pobiera"));
    assert_eq!(wynik(cmd.env("JARVO_REPO", repo())), json!(repo()));
}

#[test]
fn cache_hugging_face_sprawdza_sume_dowiazuje_lub_kopiuje() {
    let t = tempdir().unwrap();
    let modele = t.path().join("models");
    let hf = modele.join("huggingface/hub/models--istupakov--parakeet");
    let blobs = hf.join("blobs");
    let snapshot = hf.join("snapshots").join("d".repeat(40));
    fs::create_dir_all(&blobs).unwrap();
    fs::create_dir_all(&snapshot).unwrap();
    let dobry = b"model".repeat(100);
    let zly = b"inny".repeat(100);
    let konfig = br#"{"model_type": "nemo"}"#;
    let suma = format!("{:x}", Sha256::digest(&dobry));
    let blob = blobs.join(&suma);
    fs::write(&blob, &dobry).unwrap();
    fs::write(blobs.join("c".repeat(64)), &zly).unwrap();
    fs::write(snapshot.join("config.json"), konfig).unwrap();
    fs::write(snapshot.join("vocab.txt"), &zly).unwrap();
    let plik = |cel: &str, hash: &str, bajty: usize| {
        let url = format!(
            "https://huggingface.co/istupakov/parakeet/resolve/{}/{cel}",
            "b".repeat(40)
        );
        json!({"cel":cel,"sha256":hash,"rozmiar":bajty,"url":url})
    };
    let encoder = "encoder-model.int8.onnx";
    let wpis = json!({"pliki":[
        plik(encoder, &suma, dobry.len()), plik("vocab.txt", &"c".repeat(64), zly.len()),
        plik("config.json", &format!("{:x}", Sha256::digest(konfig)), konfig.len())
    ]});
    let kat = modele.join("parakeet");
    let cel = kat.join(encoder);
    for link in [true, false] {
        let kod = r#"from unittest.mock import patch
from contextlib import nullcontext
with nullcontext() if x[4] else patch('os.link', side_effect=OSError(18, 'Invalid cross-device link')):
    n = m.z_cache_hf(Path(x[0]), x[1])
wynik([n, os.path.samefile(x[2], x[3])])"#;
        let w = modul("jarvo-stt", kod, json!([kat, wpis, blob, cel, link]))
            .env("JARVO_MODELS_DIR", &modele)
            .output()
            .unwrap();
        let v: Value = serde_json::from_str(sukces(&w)).unwrap();
        assert_eq!(v, json!([if link { 2 } else { 1 }, link]));
        assert_eq!(fs::read(&cel).unwrap(), dobry);
        assert_eq!(fs::read(kat.join("config.json")).unwrap(), konfig);
        assert!(!kat.join("vocab.txt").exists());
        assert_eq!(fs::read_dir(&kat).unwrap().count(), 2);
        if link {
            let log = String::from_utf8_lossy(&w.stderr);
            assert!(log.contains("suma zgodna") && log.contains("twarde dowiązanie"));
            fs::remove_file(&cel).unwrap();
        }
    }
}

#[test]
fn modele_z_dysku_bez_huggingface() {
    let t = tempdir().unwrap();
    let p = t.path().join("p");
    let s = t.path().join("s");
    let kod = r#"from unittest.mock import Mock
asr = sys.modules['onnx_asr'] = Mock()
sys.modules['onnxruntime'] = Mock()
asr.load_vad.return_value = 'vad'
model = asr.load_model.return_value
model.with_vad.return_value.with_timestamps.return_value = 'gotowy'
result = m.load({k: Path(v) for k,v in x.items()})
a, b, c = asr.load_model.call_args, asr.load_vad.call_args, model.with_vad.call_args
wynik([result, a.args, a.kwargs.get('quantization'), b.args, c.args, c.kwargs, os.environ['HF_HUB_OFFLINE']])"#;
    let v = wynik(modul("jarvo-stt", kod, json!({"parakeet":p, "silero-vad":s})).env("HF_HUB_OFFLINE", "0"));
    assert_eq!(
        v,
        json!(["gotowy", ["nemo-parakeet-tdt-0.6b-v3",p], "int8", ["silero",s], ["vad"], {"max_speech_duration_s":20}, "1"])
    );
}
