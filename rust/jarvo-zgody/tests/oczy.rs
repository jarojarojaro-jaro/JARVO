use base64::{Engine, engine::general_purpose::STANDARD};
use jarvo_zgody::{dyspozytor, ustaw_zwrotny};
use serde_json::{Value, json};
use std::path::Path;

const SHOT: &str = "mcp__phone__shot";
const JPEG: &str = "data:image/jpeg;base64,";
const KATALOG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/obrazy");

fn wynik_mcp(tekst: &str) -> Value {
    Value::String(json!({"result":tekst}).to_string())
}

fn obraz(nazwa: &str, wynik: Value) -> Value {
    dyspozytor("obraz_mcp", &[json!(nazwa), wynik]).unwrap()
}

#[test]
fn poza_mcp_lub_bez_obrazu_nie_zastepuje_wyniku() {
    let _styk = ustaw_zwrotny(Box::new(|nazwa, _| {
        assert_eq!(nazwa, "obraz_natywny");
        Ok(json!(true))
    }));
    for (nazwa, wynik) in [
        ("terminal", wynik_mcp("MEDIA:/tmp/x.jpg")),
        ("mcp__phone__screen", wynik_mcp("1 [Button]")),
        (SHOT, json!({"_multimodal":true, "content":[]})),
        (SHOT, wynik_mcp("MEDIA:/nie/ma/takiego.jpg\nopis")),
        (SHOT, json!("{MEDIA:urwany.jpg")),
        (SHOT, json!("")),
    ] {
        assert!(obraz(nazwa, wynik).is_null());
    }
}

#[test]
fn model_bez_obrazu_lub_brak_decyzji_bramki_zostawia_tekst() {
    let tmp = tempfile::tempdir().unwrap();
    let plik = tmp.path().join("a.jpg");
    std::fs::write(&plik, include_bytes!("obrazy/shot.jpg")).unwrap();
    for decyzja in [json!(false), Value::Null] {
        let _styk = ustaw_zwrotny(Box::new(move |nazwa, _| {
            assert_eq!(nazwa, "obraz_natywny", "nie należy wywoływać konwersji");
            Ok(decyzja.clone())
        }));
        assert!(obraz(SHOT, wynik_mcp(&format!("MEDIA:{}", plik.display()))).is_null());
    }
}

#[test]
fn manifest_samodzielnej_wtyczki_udostepnia_middleware_i_haki() {
    let manifest: Value = serde_yaml::from_str(include_str!("../../../zgody/plugin/plugin.yaml")).unwrap();
    assert_eq!(manifest["name"], "jarvo-zgody");
    assert_eq!(manifest["kind"], "standalone");
    assert_eq!(manifest["provides_middleware"], json!(["tool_execution"]));
    let mut haki: Vec<_> = manifest["provides_hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hak| hak.as_str().unwrap())
        .collect();
    haki.sort_unstable();
    assert_eq!(
        haki,
        [
            "on_session_end",
            "pre_api_request",
            "pre_tool_call",
            "transform_terminal_output",
            "transform_tool_result"
        ]
    );
}

fn jpeg(w: &Value) -> Vec<u8> {
    let obraz = &w["content"][1];
    assert_eq!(obraz["type"], "image_url");
    let url = obraz["image_url"]["url"].as_str().unwrap();
    STANDARD.decode(url.strip_prefix(JPEG).unwrap()).unwrap()
}

#[test]
fn shot_z_tekstem_ekranu_i_koperta_duzego_obrazu() {
    // Za dekodowanie i zmianę rozmiaru odpowiada Pillow. Rust wybiera plik i zleca konwersję
    // do 1280 px; z odpowiedzi styku składa kopertę dla modelu.
    let maly = Path::new(KATALOG).join("shot.jpg");
    let duzy = Path::new(KATALOG).join("ekran.png");
    let _styk = ustaw_zwrotny(Box::new(move |nazwa, args| {
        if nazwa == "obraz_natywny" {
            return Ok(json!(true));
        }
        assert_eq!(nazwa, "jpeg");
        let plik = Path::new(args[0].as_str().unwrap());
        assert_eq!(args[1], 1280);
        assert_eq!(args[2], 80);
        let bajty: &[u8] = if plik == Path::new(KATALOG).join("shot.jpg") {
            include_bytes!("obrazy/shot.jpg")
        } else {
            assert_eq!(plik, Path::new(KATALOG).join("ekran.png"));
            include_bytes!("obrazy/miniatura.jpg")
        };
        Ok(json!(format!("{JPEG}{}", STANDARD.encode(bajty))))
    }));
    let tekst = format!(
        "MEDIA:{}\njpeg 360x800 of the 720x1600 screen\n1 [Button] \"Pomiń\" @360,1500",
        maly.display()
    );
    let wynik = obraz(SHOT, wynik_mcp(&tekst));
    assert_eq!(wynik["_multimodal"], true);
    assert_eq!(wynik["content"][0], json!({"type":"text", "text":tekst}));
    assert_eq!(wynik["text_summary"], wynik_mcp(&tekst));
    assert_eq!(jpeg(&wynik), include_bytes!("obrazy/shot.jpg").as_slice());
    let koperta = dyspozytor("koperta", &[wynik_mcp(&format!("MEDIA:{}", duzy.display()))]).unwrap();
    assert_eq!(jpeg(&koperta), include_bytes!("obrazy/miniatura.jpg").as_slice());
}
