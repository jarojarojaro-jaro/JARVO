//! `skills/wideo/zywy-schemat/references/flota-jarva.py`: przykład żywego schematu „Jak działa flota Jarva”.

use std::fs;
use std::path::PathBuf;

use serde_json::{Map, Value};

use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json as fjson;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor::tekst_sciezki;
use crate::narzedzia;

fn seq(ks: &[i64]) -> Value {
    let mut m = Map::new();
    m.insert("var".to_owned(), Value::String("seq.i".to_owned()));
    m.insert(
        "in".to_owned(),
        Value::Array(ks.iter().map(|k| Value::from(*k)).collect()),
    );
    Value::Object(m)
}

fn punkty(p: &[(i64, i64)]) -> Value {
    Value::Array(
        p.iter()
            .map(|&(x, y)| Value::Array(vec![Value::from(x), Value::from(y)]))
            .collect(),
    )
}

fn tekst(t: &str, size: f64, b: bool, c: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("t".to_owned(), Value::String(t.to_owned()));
    if size.fract() == 0.0 {
        m.insert("size".to_owned(), Value::from(size as i64));
    } else {
        m.insert("size".to_owned(), Value::from(size));
    }
    if b {
        m.insert("b".to_owned(), Value::from(1));
    }
    if let Some(c) = c {
        m.insert("c".to_owned(), Value::String(c.to_owned()));
    }
    Value::Object(m)
}

fn wiersz_boxa(t: &str, size: f64, b: bool, c: &str) -> Value {
    tekst(t, size, b, Some(c))
}

fn wiersz_emoji(emo: &str) -> Value {
    let mut m = Map::new();
    m.insert("t".to_owned(), Value::String(emo.to_owned()));
    m.insert("size".to_owned(), Value::from(28));
    m.insert("h".to_owned(), Value::from(1.55));
    Value::Object(m)
}

#[allow(clippy::too_many_arguments)]
fn box_el(
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    color: &str,
    fill: &str,
    lines: Vec<Value>,
    when: Option<Value>,
    glow: Option<&str>,
    pad: (i64, i64, i64),
    align: &str,
) -> Value {
    let mut b = Map::new();
    b.insert("type".to_owned(), Value::String("box".to_owned()));
    b.insert("x".to_owned(), Value::from(x));
    b.insert("y".to_owned(), Value::from(y));
    b.insert("w".to_owned(), Value::from(w));
    b.insert("h".to_owned(), Value::from(h));
    b.insert("color".to_owned(), Value::String(color.to_owned()));
    b.insert("fill".to_owned(), Value::String(fill.to_owned()));
    b.insert(
        "pad".to_owned(),
        Value::Array(vec![Value::from(pad.0), Value::from(pad.1), Value::from(pad.2)]),
    );
    b.insert("align".to_owned(), Value::String(align.to_owned()));
    b.insert("lines".to_owned(), Value::Array(lines));
    b.insert("radius".to_owned(), Value::from(10));
    b.insert("border".to_owned(), Value::from(1.5));
    if let Some(w) = when {
        b.insert("when".to_owned(), w);
        let mut t = Map::new();
        let g = glow.unwrap_or(color);
        t.insert("glow".to_owned(), Value::String(g.to_owned()));
        t.insert("border".to_owned(), Value::from(2.6));
        t.insert("color".to_owned(), Value::String(g.to_owned()));
        b.insert("then".to_owned(), Value::Object(t));
    }
    Value::Object(b)
}

fn path_el(points: &[(i64, i64)], when: Option<Value>, color: &str, width: f64, arrow: bool, head: i64) -> Value {
    let mut p = Map::new();
    p.insert("type".to_owned(), Value::String("path".to_owned()));
    p.insert("points".to_owned(), punkty(points));
    p.insert("color".to_owned(), Value::String(color.to_owned()));
    p.insert("width".to_owned(), Value::from(width));
    p.insert("r".to_owned(), Value::from(8));
    p.insert("head".to_owned(), Value::from(head));
    if !arrow {
        p.insert("arrow".to_owned(), Value::Bool(false));
    }
    if let Some(w) = when {
        p.insert("when".to_owned(), w);
        let mut t = Map::new();
        t.insert("color".to_owned(), Value::String("ak".to_owned()));
        t.insert("width".to_owned(), Value::from(3.2));
        p.insert("then".to_owned(), Value::Object(t));
    }
    Value::Object(p)
}

fn flow_el(points: &[(i64, i64)], when: Option<Value>, color: &str, period: f64, offsets: Vec<Value>) -> Value {
    let mut f = Map::new();
    f.insert("type".to_owned(), Value::String("flow".to_owned()));
    f.insert("path".to_owned(), punkty(points));
    f.insert("period".to_owned(), Value::from(period));
    f.insert("offsets".to_owned(), Value::Array(offsets));
    f.insert("color".to_owned(), Value::String(color.to_owned()));
    if let Some(w) = when {
        f.insert("when".to_owned(), w);
    }
    Value::Object(f)
}

fn buduj() -> (Vec<Value>, Vec<Value>) {
    let cx = 540i64;
    let mut e: Vec<Value> = Vec::new();
    let mut flows: Vec<Value> = Vec::new();
    // tytuł
    e.push({
        let mut m = Map::new();
        m.insert("type".to_owned(), Value::String("text".to_owned()));
        m.insert("x".to_owned(), Value::from(65));
        m.insert("y".to_owned(), Value::from(148));
        m.insert("w".to_owned(), Value::from(950));
        m.insert("align".to_owned(), Value::String("center".to_owned()));
        m.insert("size".to_owned(), Value::from(44));
        m.insert("b".to_owned(), Value::from(1));
        m.insert("c".to_owned(), Value::String("ink".to_owned()));
        m.insert("t".to_owned(), Value::String("Jak działa flota Jarva".to_owned()));
        Value::Object(m)
    });
    e.push({
        let mut m = Map::new();
        m.insert("type".to_owned(), Value::String("text".to_owned()));
        m.insert("x".to_owned(), Value::from(65));
        m.insert("y".to_owned(), Value::from(192));
        m.insert("w".to_owned(), Value::from(950));
        m.insert("align".to_owned(), Value::String("center".to_owned()));
        m.insert("size".to_owned(), Value::from(18));
        m.insert("c".to_owned(), Value::String("dim".to_owned()));
        m.insert(
            "t".to_owned(),
            Value::String("8 agentów: Jarvo prowadzi, 7 specjalistów robi".to_owned()),
        );
        Value::Object(m)
    });
    // Ty
    e.push(box_el(
        300,
        218,
        480,
        68,
        "gy",
        "gyf",
        vec![
            wiersz_boxa("👤 Ty: zlecenie", 20.0, true, "ink"),
            wiersz_boxa("w panelu Jarvo, zwykłym językiem", 14.0, false, "dim"),
        ],
        Some(seq(&[0, 7])),
        Some("ak"),
        (9, 8, 8),
        "center",
    ));
    e.push(path_el(&[(cx, 286), (cx, 326)], Some(seq(&[0])), "line", 2.0, true, 10));
    flows.push(flow_el(
        &[(cx, 286), (cx, 326)],
        Some(seq(&[0])),
        "pk",
        1.0,
        vec![Value::from(0), Value::from(0.5)],
    ));
    // Jarvo
    e.push(box_el(
        300,
        326,
        480,
        100,
        "ak",
        "akf",
        vec![
            wiersz_boxa("🛰️ Jarvo", 23.0, true, "rdt"),
            wiersz_boxa("przyjmuje zlecenie, zakłada misję", 15.0, false, "fg"),
            wiersz_boxa("i rozbija ją na karty kanbana", 15.0, false, "fg"),
        ],
        Some(seq(&[0, 6])),
        Some("ak"),
        (9, 8, 8),
        "center",
    ));
    // Skarbiec (lewo)
    e.push(box_el(
        65,
        326,
        190,
        100,
        "bl",
        "blf",
        vec![
            wiersz_boxa("📚 Skarbiec wiedzy", 16.0, true, "blt"),
            wiersz_boxa("skille, decyzje, lekcje", 13.0, false, "fg"),
            wiersz_boxa("czytany przed pracą", 13.0, false, "dim"),
        ],
        Some(seq(&[0, 7])),
        Some("bl"),
        (12, 6, 6),
        "center",
    ));
    e.push(path_el(
        &[(255, 360), (300, 360)],
        Some(seq(&[0])),
        "line",
        2.0,
        true,
        9,
    ));
    e.push(path_el(
        &[(300, 392), (255, 392)],
        Some(seq(&[7])),
        "line",
        2.0,
        true,
        9,
    ));
    flows.push(flow_el(
        &[(255, 360), (300, 360)],
        Some(seq(&[0])),
        "pk",
        0.9,
        vec![Value::from(0)],
    ));
    flows.push(flow_el(
        &[(300, 392), (255, 392)],
        Some(seq(&[7])),
        "pk",
        0.9,
        vec![Value::from(0)],
    ));
    // Kanban (prawo)
    e.push(box_el(
        825,
        326,
        190,
        100,
        "yl",
        "ylf",
        vec![
            wiersz_boxa("📋 Kanban", 16.0, true, "ink"),
            wiersz_boxa("karta: cel, DoD, agent", 13.0, false, "fg"),
            wiersz_boxa("1 karta = 1 zadanie", 13.0, false, "dim"),
        ],
        Some(seq(&[0])),
        Some("yl"),
        (12, 6, 6),
        "center",
    ));
    e.push(path_el(
        &[(780, 376), (825, 376)],
        Some(seq(&[0])),
        "line",
        2.0,
        true,
        9,
    ));
    flows.push(flow_el(
        &[(780, 376), (825, 376)],
        Some(seq(&[0])),
        "pk",
        0.9,
        vec![Value::from(0.3)],
    ));

    let ag = [
        ("🔎", "Sherlock", "research", "bl", "blf"),
        ("🌐", "Web", "strony", "tl", "tlf"),
        ("🎬", "Studio", "posty, copy", "or", "orf"),
        ("🎥", "Wideograf", "filmy", "pu", "puf"),
        ("📈", "Ads", "reklamy", "yl", "ylf"),
        ("🎯", "Łowca", "leady", "gn", "gnf"),
        ("📱", "Aplikacje", "mobilne", "mc", "mcf"),
    ];
    let agent_krok: [Option<i64>; 7] = [Some(1), Some(4), Some(2), Some(3), Some(5), None, None];
    let bw = 96i64;
    let gap = 8i64;
    let y_top = 498i64;
    let y_bot = 598i64;
    let x0 = (1080 - 7 * bw - 6 * gap) / 2;
    let bus1 = 462i64;
    let bus2 = 628i64;
    let rec_y = 664i64;
    let cxs: Vec<i64> = (0..7).map(|i| x0 + i * (bw + gap) + bw / 2).collect();
    e.push(path_el(&[(cx, 426), (cx, bus1)], None, "line", 2.0, false, 10));
    e.push(path_el(&[(cxs[0], bus1), (cxs[6], bus1)], None, "line", 2.0, false, 10));
    e.push(path_el(&[(cxs[0], bus2), (cxs[6], bus2)], None, "line", 2.0, false, 10));
    e.push(path_el(
        &[(cx, bus2), (cx, rec_y)],
        Some(seq(&[1, 2, 3, 4, 5, 6])),
        "line",
        2.0,
        true,
        10,
    ));
    for (i, (emo, name, role, col, fill)) in ag.iter().enumerate() {
        let k = agent_krok[i];
        let w = k.map(|k| seq(&[k]));
        e.push(box_el(
            x0 + i as i64 * (bw + gap),
            y_top,
            bw,
            y_bot - y_top,
            col,
            fill,
            vec![
                wiersz_emoji(emo),
                wiersz_boxa(name, 15.0, true, "ink"),
                wiersz_boxa(role, 12.5, false, "dim"),
            ],
            w.clone(),
            Some("ak"),
            (8, 3, 3),
            "center",
        ));
        e.push(path_el(
            &[(cxs[i], bus1), (cxs[i], y_top)],
            w.clone(),
            "line",
            2.0,
            true,
            8,
        ));
        e.push(path_el(
            &[(cxs[i], y_bot), (cxs[i], bus2)],
            w.clone(),
            "line",
            2.0,
            false,
            10,
        ));
        if let Some(k) = k {
            flows.push(flow_el(
                &[(cx, 426), (cx, bus1), (cxs[i], bus1), (cxs[i], y_top)],
                Some(seq(&[k])),
                "pk",
                1.6,
                vec![Value::from(0), Value::from(0.8)],
            ));
            flows.push(flow_el(
                &[(cxs[i], y_bot), (cxs[i], bus2), (cx, bus2), (cx, rec_y)],
                Some(seq(&[k])),
                "pk",
                1.6,
                vec![Value::from(0.4), Value::from(1.2)],
            ));
        }
    }
    flows.push(flow_el(
        &[(cx, 426), (cx, bus1), (cxs[6], bus1)],
        Some(seq(&[0, 6, 7])),
        "gy",
        3.0,
        vec![Value::from(0)],
    ));
    flows.push(flow_el(
        &[(cx, 426), (cx, bus1), (cxs[0], bus1)],
        Some(seq(&[0, 6, 7])),
        "gy",
        3.0,
        vec![Value::from(1.5)],
    ));
    flows.push(flow_el(
        &[(cx, bus2), (cx, rec_y)],
        Some(seq(&[6])),
        "pk",
        1.0,
        vec![Value::from(0), Value::from(0.5)],
    ));
    // Recenzja i wynik
    e.push(box_el(
        300,
        rec_y,
        480,
        84,
        "gn",
        "gnf",
        vec![
            wiersz_boxa("✅ Recenzja Jarva", 18.0, true, "ink"),
            wiersz_boxa("Definition of Done, jakość, źródła;", 14.0, false, "fg"),
            wiersz_boxa("poprawki wracają do agenta", 14.0, false, "dim"),
        ],
        Some(seq(&[6])),
        Some("gn"),
        (7, 8, 8),
        "center",
    ));
    e.push(path_el(
        &[(cx, rec_y + 84), (cx, 784)],
        Some(seq(&[7])),
        "line",
        2.0,
        true,
        10,
    ));
    flows.push(flow_el(
        &[(cx, rec_y + 84), (cx, 784)],
        Some(seq(&[7])),
        "pk",
        1.0,
        vec![Value::from(0), Value::from(0.5)],
    ));
    e.push(box_el(
        300,
        784,
        480,
        66,
        "gy",
        "gyf",
        vec![
            wiersz_boxa("📦 Wynik u Ciebie", 18.0, true, "ink"),
            wiersz_boxa("pliki i raport; wydatki tylko za Twoją zgodą", 14.0, false, "dim"),
        ],
        Some(seq(&[7])),
        Some("ak"),
        (9, 8, 8),
        "center",
    ));
    // Misja: lista kroków
    let kroki = [
        ("🛰️ Jarvo", "misja i 5 kart; najpierw skarbiec: co już wiemy"),
        ("🔎 Sherlock", "research rynku i konkurencji, ze źródłami"),
        ("🎬 Studio", "posty i copy na premierę"),
        ("🎥 Wideograf", "film 30 s na Reels"),
        ("🌐 Web", "landing produktu"),
        ("📈 Ads", "kampania Meta; budżet czeka na Twoją zgodę"),
        ("✅ Jarvo", "recenzja; poprawki wracają do kart"),
        ("📦 Ty", "wynik u Ciebie, lekcje trafiają do skarbca"),
    ];
    let mut rows: Vec<Value> = Vec::new();
    rows.push({
        let mut m = Map::new();
        m.insert(
            "t".to_owned(),
            Value::String("Misja (przykład): premiera nowego produktu".to_owned()),
        );
        m.insert("size".to_owned(), Value::from(17));
        m.insert("b".to_owned(), Value::from(1));
        m.insert("c".to_owned(), Value::String("ink".to_owned()));
        m.insert("align".to_owned(), Value::String("left".to_owned()));
        m.insert("indent".to_owned(), Value::from(10));
        m.insert("h".to_owned(), Value::from(1.4));
        Value::Object(m)
    });
    for (k, (kto, co)) in kroki.iter().enumerate() {
        let hl = {
            let mut m = Map::new();
            m.insert("var".to_owned(), Value::String("seq.i".to_owned()));
            m.insert("eq".to_owned(), Value::from(k as i64));
            Value::Object(m)
        };
        let mut then = Map::new();
        then.insert("bg".to_owned(), Value::String("akf".to_owned()));
        let runs_nr = {
            let mut r = Map::new();
            r.insert("t".to_owned(), Value::String(format!("{}.", k + 1)));
            r.insert("size".to_owned(), Value::from(15));
            r.insert("c".to_owned(), Value::String("dim".to_owned()));
            r.insert("when".to_owned(), hl.clone());
            let mut th = Map::new();
            th.insert("c".to_owned(), Value::String("rdt".to_owned()));
            th.insert("b".to_owned(), Value::from(1));
            r.insert("then".to_owned(), Value::Object(th));
            Value::Object(r)
        };
        let runs_kto = {
            let mut r = Map::new();
            r.insert("t".to_owned(), Value::String((*kto).to_owned()));
            r.insert("size".to_owned(), Value::from(15));
            r.insert("c".to_owned(), Value::String("fg".to_owned()));
            r.insert("when".to_owned(), hl.clone());
            let mut th = Map::new();
            th.insert("b".to_owned(), Value::from(1));
            th.insert("c".to_owned(), Value::String("ink".to_owned()));
            r.insert("then".to_owned(), Value::Object(th));
            Value::Object(r)
        };
        let runs_co = {
            let mut r = Map::new();
            r.insert("t".to_owned(), Value::String((*co).to_owned()));
            r.insert("size".to_owned(), Value::from(15));
            r.insert("c".to_owned(), Value::String("fg".to_owned()));
            r.insert("when".to_owned(), hl.clone());
            let mut th = Map::new();
            th.insert("b".to_owned(), Value::from(1));
            th.insert("c".to_owned(), Value::String("ink".to_owned()));
            r.insert("then".to_owned(), Value::Object(th));
            Value::Object(r)
        };
        let item = |w: Option<i64>, grow: bool, run: Value| {
            let mut m = Map::new();
            if let Some(w) = w {
                m.insert("w".to_owned(), Value::from(w));
            }
            if grow {
                m.insert("grow".to_owned(), Value::from(1));
            }
            m.insert("runs".to_owned(), Value::Array(vec![run]));
            Value::Object(m)
        };
        let mut m = Map::new();
        m.insert("align".to_owned(), Value::String("left".to_owned()));
        m.insert("indent".to_owned(), Value::from(10));
        m.insert("when".to_owned(), hl);
        m.insert("then".to_owned(), Value::Object(then));
        m.insert("h".to_owned(), Value::from(1.12));
        m.insert(
            "items".to_owned(),
            Value::Array(vec![
                item(Some(56), false, runs_nr),
                item(Some(170), false, runs_kto),
                item(None, true, runs_co),
            ]),
        );
        rows.push(Value::Object(m));
    }
    e.push(box_el(
        65,
        874,
        950,
        262,
        "gy",
        "wh",
        rows,
        None,
        None,
        (8, 6, 6),
        "left",
    ));
    e.push({
        let mut m = Map::new();
        m.insert("type".to_owned(), Value::String("text".to_owned()));
        m.insert("x".to_owned(), Value::from(65));
        m.insert("y".to_owned(), Value::from(1166));
        m.insert("w".to_owned(), Value::from(950));
        m.insert("align".to_owned(), Value::String("center".to_owned()));
        m.insert("size".to_owned(), Value::from(14));
        m.insert("c".to_owned(), Value::String("dim".to_owned()));
        m.insert(
            "t".to_owned(),
            Value::String(
                "● kropka = karta albo wynik w drodze · obwódka = kto teraz pracuje · jeden krok co 3,5 s".to_owned(),
            ),
        );
        Value::Object(m)
    });
    (e, flows)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let (e, flows) = buduj();
    let mut cfg = Map::new();
    {
        let mut meta = Map::new();
        meta.insert("title".to_owned(), Value::String("Jak działa flota Jarva".to_owned()));
        meta.insert("lang".to_owned(), Value::String("pl".to_owned()));
        cfg.insert("meta".to_owned(), Value::Object(meta));
    }
    {
        let mut canvas = Map::new();
        canvas.insert("preset".to_owned(), Value::String("ig".to_owned()));
        canvas.insert("duration".to_owned(), Value::from(28));
        canvas.insert("fps".to_owned(), Value::from(30));
        cfg.insert("canvas".to_owned(), Value::Object(canvas));
    }
    {
        let mut theme = Map::new();
        theme.insert("preset".to_owned(), Value::String("jarvo-jasny".to_owned()));
        cfg.insert("theme".to_owned(), Value::Object(theme));
    }
    {
        let mut credit = Map::new();
        credit.insert(
            "text".to_owned(),
            Value::String(
                "Misja i kolejność poglądowe · flota JARVO: 8 agentów (fleet.yaml) · ruch: live-panel (MIT)".to_owned(),
            ),
        );
        credit.insert("y".to_owned(), Value::from(1204));
        credit.insert("size".to_owned(), Value::from(13));
        cfg.insert("credit".to_owned(), Value::Object(credit));
    }
    {
        let mut seq_m = Map::new();
        seq_m.insert("type".to_owned(), Value::String("cycle".to_owned()));
        seq_m.insert("period".to_owned(), Value::from(3.5));
        seq_m.insert("t0".to_owned(), Value::from(0));
        seq_m.insert(
            "values".to_owned(),
            Value::Array(
                [
                    "plan",
                    "sherlock",
                    "studio",
                    "wideograf",
                    "web",
                    "ads",
                    "recenzja",
                    "wynik",
                ]
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
            ),
        );
        let mut machines = Map::new();
        machines.insert("seq".to_owned(), Value::Object(seq_m));
        cfg.insert("machines".to_owned(), Value::Object(machines));
    }
    let liczba_e = e.len();
    let liczba_flows = flows.len();
    let mut elements = e;
    elements.extend(flows);
    cfg.insert("elements".to_owned(), Value::Array(elements));

    let out = if let Some(arg) = argv.first() {
        PathBuf::from(arg)
    } else {
        narzedzia_references().join("flota-jarva.json")
    };
    let tekst = format!("{}\n", fjson::dumps(&Value::Object(cfg), false, false, Some(1)));
    let dane: std::borrow::Cow<'_, str> = if cfg!(windows) {
        std::borrow::Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(&tekst)
    };
    fs::write(&out, dane.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &out)))?;
    println!(
        "✓ {}: {} elementów, {} przepływów",
        tekst_sciezki(&out),
        liczba_e,
        liczba_flows
    );
    Ok(0)
}

fn narzedzia_references() -> PathBuf {
    // `Path(__file__).with_suffix(".json")` dla `profiles/jarvo-wideo/skills/wideo/zywy-schemat/references/flota-jarva.py`
    narzedzia::katalog_skryptow_wideo()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default()
        .join("skills")
        .join("wideo")
        .join("zywy-schemat")
        .join("references")
        .join("flota-jarva.json")
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
