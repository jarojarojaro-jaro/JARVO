use regex::Regex;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn tekst(plik: &str) -> String {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    fs::read_to_string(repo.join(plik)).unwrap()
}

fn yaml(plik: &str) -> Value {
    jarvo_build::yaml::parsuj(&tekst(plik)).unwrap()
}

#[test]
fn indra_przypieta_bez_huggingface_hub() {
    let lock = tekst("infra/python/requirements-ocr.txt").replace("\r\n", "\n");
    let pin = Regex::new(r"(?m)^([a-z0-9-]+)==(\S+)(?: ;[^\\]*)? \\\n((?:    --hash=sha256:[0-9a-f]{64}(?: \\)?\n?)+)")
        .unwrap();
    let paczki: Vec<_> = pin.captures_iter(&lock).collect();
    assert_eq!(
        paczki.len(),
        Regex::new(r"(?m)^[a-z0-9-]+==").unwrap().find_iter(&lock).count()
    );
    let pakiet = |nazwa: &str| paczki.iter().find(|p| &p[1] == nazwa);
    assert_eq!(&pakiet("indra-ocr").unwrap()[2], "0.3.2");
    assert_eq!(&pakiet("onnxruntime").unwrap()[2], "1.31.0");
    for p in ["numpy", "opencv-python-headless", "pypdfium2"] {
        assert!(pakiet(p).is_some(), "{p}");
    }
    for p in ["huggingface-hub", "hf-xet", "httpx2", "requests", "fsspec", "tqdm"] {
        assert!(pakiet(p).is_none(), "{p}");
    }
    assert!(lock.contains("d55ad2be54c45df80e977626bcf0d64cf6df7aa20eecf608f90669c90057eed2"));
}

#[test]
fn odczyt_ekranu_u_osmiu_agentow() {
    let lock = yaml("vendor/skills.lock.yaml");
    let wpis = json!({"source":"jarvo","path":"shared/skills/odczyt-ekranu","dest":"pliki/odczyt-ekranu"});
    for agent in [
        "jarvo",
        "jarvo-sherlock",
        "jarvo-web",
        "jarvo-studio",
        "jarvo-wideo",
        "jarvo-ads",
        "jarvo-mobile",
        "jarvo-lowca",
    ] {
        assert!(lock["agents"][agent].as_array().unwrap().contains(&wpis), "{agent}");
        let tb = yaml(&format!("profiles/{agent}/toolbox.yaml"));
        assert!(
            tb["tools"].as_array().unwrap().iter().any(|t| t["name"] == "indra-ocr"),
            "{agent}"
        );
        assert!(tekst(&format!("profiles/{agent}/CHANGELOG.md")).contains("odczyt-ekranu"));
    }
    let skill = tekst("shared/skills/odczyt-ekranu/SKILL.md");
    let meta = jarvo_build::yaml::parsuj(skill.split("---").nth(1).unwrap()).unwrap();
    assert_eq!(meta["name"], "odczyt-ekranu");
    assert!(meta["description"].as_str().unwrap().chars().count() <= 60);
    assert!(skill.contains("jarvo skrypt ocr"));
    let zr = &yaml("vendor/zrodla.yaml")["zrodla"];
    assert_eq!(zr["indra"]["status"], "uzywane");
    assert!(zr["indra-ocr-modele"]["notatka"].as_str().unwrap().contains("OpenRAIL"));
}
