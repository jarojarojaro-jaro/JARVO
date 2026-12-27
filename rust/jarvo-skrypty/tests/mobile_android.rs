use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn proba() -> Command {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let mut cmd = Command::new(if cfg!(windows) { "python" } else { "python3" });
    cmd.args(["-B", "-X", "utf8"])
        .current_dir(repo.join("tests/live"))
        .env_remove("JARVO_ROOT")
        .env_remove("HERMES_HOME");
    cmd
}

#[test]
fn json_po_postepie_dopuszczenia_i_roznice_telefonu() {
    let tekst = concat!(
        "venv cad: pierwsze użycie, instaluję {56 paczek}\n  three 0.186.1: 100%\n",
        "{\n  \"silnik\": \"x\",\n  \"stan\": {\n    \"podglad\": {\"sposob\": \"python\"}\n  }\n}\n"
    );
    let dane = json!([tekst,"bez JSON","manimgx=render bez GPU; film=","",{"polecenia":["x"]},{"dane":"1"}]);
    let kod = r#"import json, sys, natywnie_telefon_3d as m
a,b,c,d,e,f = json.loads(sys.argv[1])
try: blad = m.json_z(b)
except m.Niepowodzenie as exc: blad = type(exc).__name__
def roznice(zmiany): return m.roznice_telefonu(m.TELEFON, {**m.TELEFON, **zmiany})
print(json.dumps([m.json_z(a),blad,m._dopuszczenia(c),m._dopuszczenia(d),sorted(m.PUNKTY),roznice(e),roznice(f)]))"#;
    let w = proba().args(["-c", kod]).arg(dane.to_string()).output().unwrap();
    assert!(w.status.success(), "{w:?}");
    let v: Value = serde_json::from_slice(&w.stdout).unwrap();
    assert_eq!(v[0], json!({"silnik":"x","stan":{"podglad":{"sposob":"python"}}}));
    assert_eq!(v[1], "Niepowodzenie");
    assert_eq!(v[2], json!({"manimgx":"render bez GPU","film":"dopuszczone"}));
    assert_eq!(v[3], json!({}));
    assert_eq!(
        v[4],
        json!([
            "adb",
            "android",
            "cad",
            "doctor",
            "film",
            "manimgx",
            "przywracanie",
            "scrcpy"
        ])
    );
    assert_eq!(v[5], json!([]));
    assert_eq!(v[6], json!(["dane: '0' → '1'"]));
}

#[test]
fn brak_instalacji_i_nieznany_punkt_daja_kod_dwa() {
    let t = tempdir().unwrap();
    for (argumenty, blad) in [
        (&[][..], "brak instalacji natywnej"),
        (&["--punkty", "adb,nie-ma"][..], "nieznane punkty: nie-ma"),
    ] {
        let w = proba()
            .args(["natywnie_telefon_3d.py", "--wyniki"])
            .arg(t.path().join("w"))
            .arg("--korzen")
            .arg(t.path().join("brak"))
            .args(argumenty)
            .output()
            .unwrap();
        assert_eq!(w.status.code(), Some(2), "{w:?}");
        assert!(std::str::from_utf8(&w.stderr).unwrap().contains(blad), "{w:?}");
    }
}
