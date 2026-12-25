//! Testy wewnętrznego rozbioru powłoki i ścieżek łaty przeniesione z tests/test_zgody.py.

use jarvo_zgody::decyzje::sciezki_latki;
use jarvo_zgody::powloka::{git_odczyt, klamry, rozbierz, sed_bezpieczny};
use serde_json::json;

#[test]
fn rozbior_polecen_powloki() {
    let (polecenia, zlozone) =
        rozbierz("A=1 cmd 'x y' \"z $B\" 2>err.log >> out.txt | tee -a log && echo ok # komentarz").unwrap();
    assert!(!zlozone);
    let laczniki: Vec<&str> = polecenia.iter().map(|p| p.lacznik.as_str()).collect();
    assert_eq!(laczniki, vec!["|", "&&", ""]);
    let pierwsze = &polecenia[0];
    let slowa: Vec<String> = pierwsze.slowa.iter().map(|s| s.surowe()).collect();
    assert_eq!(
        slowa,
        vec![
            "A=1".to_string(),
            "cmd".to_string(),
            "x y".to_string(),
            "z $B".to_string()
        ]
    );
    let przekierowania: Vec<(&str, String)> = pierwsze
        .przekierowania
        .iter()
        .map(|(op, s)| (op.as_str(), s.surowe()))
        .collect();
    assert_eq!(
        przekierowania,
        vec![(">", "err.log".to_string()), (">>", "out.txt".to_string())]
    );
    assert!(rozbierz("echo $(rm -rf ~)").unwrap().1);
    assert!(rozbierz("cat <(ls)").unwrap().1);
    assert!(rozbierz("(cd x; rm y)").unwrap().1);
    assert!(rozbierz("echo 'bez końca").is_err());
    assert_eq!(
        klamry("a{b,c{d,e}}f", 0),
        Some(vec!["abf".to_string(), "acdf".to_string(), "acef".to_string()])
    );
    assert_eq!(
        klamry("x{1..3}", 0),
        Some(vec!["x1".to_string(), "x2".to_string(), "x3".to_string()])
    );
    assert_eq!(
        klamry("${HOME}/{a,b}", 0),
        Some(vec!["${HOME}/a".to_string(), "${HOME}/b".to_string()])
    );
    assert_eq!(klamry("{a,", 0), None);
    // zera wiodące jak w bashu: szerokość dłuższego końca, minus wlicza się do niej
    for (wzor, wynik) in [
        ("{01..3}", "01 02 03"),
        ("d{08..11}", "d08 d09 d10 d11"),
        ("{3..01}", "03 02 01"),
        ("{-01..1}", "-01 000 001"),
        ("{5..-05..5}", "005 000 -05"),
        ("{-1..01}", "-1 00 01"),
        ("{01..10..04}", "01 05 09"),
        ("{-0..1}", "0 1"),
        ("{8..11}", "8 9 10 11"),
        // plus przed liczbą bash przyjmuje, nie wypisuje, ale wlicza do szerokości
        ("{+1..3}", "1 2 3"),
        ("{1..5..+2}", "1 3 5"),
        ("{+01..3}", "001 002 003"),
        ("{1..+03}", "001 002 003"),
        ("{+001..-1}", "0001 0000 -001"),
        ("{+-1..3}", "{+-1..3}"),
        ("{+a..c}", "{+a..c}"),
    ] {
        let oczekiwane: Vec<String> = wynik.split(' ').map(str::to_owned).collect();
        assert_eq!(klamry(wzor, 0), Some(oczekiwane), "{wzor}");
    }
    assert!(sed_bezpieczny("1,20p"));
    assert!(sed_bezpieczny("/start/,/koniec/p;s|a|b|g"));
    assert!(!sed_bezpieczny("s/a/b/w plik"));
    assert!(!sed_bezpieczny("1e rm -rf /"));
    assert_eq!(
        sciezki_latki(&json!({
            "mode": "patch",
            "patch": "*** Move File: a.py -> b/c.py\n*** Update File: d.py\n"
        })),
        vec!["d.py".to_string(), "a.py".to_string(), "b/c.py".to_string()]
    );
}

#[test]
fn rozbior_zachowuje_tresc_heredocow() {
    let (polecenia, _) = rozbierz("python3 - <<'EOF'\nimport shutil\nEOF\ncat <<-X\n\tlinia\n\tX\n").unwrap();
    assert_eq!(polecenia[0].heredoki, vec!["import shutil".to_string()]);
    assert_eq!(polecenia[1].heredoki, vec!["linia".to_string()]);
}

#[test]
fn git_z_opcja_uruchamiajaca_program_nie_jest_odczytem() {
    let odczyt = |polecenie: &str| {
        let teksty: Vec<Option<String>> = polecenie.split(' ').map(|s| Some(s.to_owned())).collect();
        git_odczyt(&teksty)
    };
    for polecenie in [
        "grep --open=sh TODO",
        "grep --open-files=sh TODO",
        "grep --op=sh TODO",
        "grep -Osh TODO",
        "grep -nOsh TODO",
        "diff --ext",
        "diff --out=plik",
        "log --output=plik",
    ] {
        assert!(!odczyt(polecenie), "{polecenie}");
    }
    for polecenie in [
        "grep -n TODO",
        "grep -eOK plik",
        "grep --only-matching TODO",
        "grep --exclude-standard TODO",
        "log --oneline -5",
        "log -SOPCJA",
        "diff --stat -- plik",
        "status",
    ] {
        assert!(odczyt(polecenie), "{polecenie}");
    }
}
