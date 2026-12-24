//! Zamiany widziane z zewnątrz: co człowiek dostaje i kiedy program odmawia.

use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use jarvo_konwerter::{Opcje, Powod, Skala, obrazy_do_pdf, strony_pdf, zamien};

fn zrob(d: &[u8], z: &str, na: &str) -> Vec<u8> {
    zamien(d, z, na, &Opcje::default()).unwrap_or_else(|e| panic!("{z}→{na}: {}", e.tekst().pl))
}

fn odmowa(d: &[u8], z: &str, na: &str) -> Powod {
    zamien(d, z, na, &Opcje::default()).expect_err("miała być odmowa")
}

fn tekst(d: Vec<u8>) -> String {
    String::from_utf8(d).unwrap()
}

fn png(o: impl Into<DynamicImage>) -> Vec<u8> {
    let mut b = std::io::Cursor::new(Vec::new());
    o.into().write_to(&mut b, ImageFormat::Png).unwrap();
    b.into_inner()
}

/// Lewa połowa czerwona, prawa niebieska.
fn dwa_kolory(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, _| {
        if x < w / 2 {
            Rgb([220, 20, 20])
        } else {
            Rgb([20, 20, 220])
        }
    })
}

/// JPEG z blokiem EXIF: obrót (6 to telefon trzymany pionowo) i opis, który nie może wyjść dalej.
fn jpg_z_telefonu(w: u32, h: u32, obrot: u8) -> Vec<u8> {
    let j = zrob(&png(dwa_kolory(w, h)), "png", "jpg");
    let mut tiff = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    tiff[18] = obrot;
    tiff.extend_from_slice(b"GPS 50.0614 TAJNE");
    let mut o = vec![0xFF, 0xD8, 0xFF, 0xE1];
    o.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    o.extend_from_slice(b"Exif\0\0");
    o.extend_from_slice(&tiff);
    o.extend_from_slice(&j[2..]);
    o
}

fn zawiera(d: &[u8], w: &[u8]) -> bool {
    d.windows(w.len()).any(|x| x == w)
}

#[test]
fn polskie_napisy_z_windowsa_na_strone() {
    let (srt, _, _) = encoding_rs::WINDOWS_1250.encode("1\r\n00:00:01,500 --> 00:00:03,000\r\n<font color=\"#fff\">Zażółć gęślą jaźń</font>\r\n<i>źle & dobrze</i>\r\n");
    let vtt = tekst(zrob(&srt, "srt", "vtt"));
    assert_eq!(
        vtt,
        "WEBVTT\n\n00:00:01.500 --> 00:00:03.000\nZażółć gęślą jaźń\n<i>źle &amp; dobrze</i>\n\n"
    );
    assert_eq!(
        tekst(zrob(vtt.as_bytes(), "vtt", "srt")),
        "1\n00:00:01,500 --> 00:00:03,000\nZażółć gęślą jaźń\n<i>źle & dobrze</i>\n\n"
    );
}

#[test]
fn angielskie_napisy_ze_strony_do_filmu() {
    let vtt = "WEBVTT - English\n\nNOTE not a caption\n\nintro\n01:02.500 --> 01:04.000 line:0\n<v Ann>Rock &amp; roll, <c.big>isn't</c> it?\n5 &lt; 6\n";
    assert_eq!(
        tekst(zrob(vtt.as_bytes(), "vtt", "srt")),
        "1\n00:01:02,500 --> 00:01:04,000\n{\\an8}Rock & roll, isn't it?\n5 < 6\n\n"
    );
    let ass = tekst(zrob(vtt.as_bytes(), "vtt", "ass"));
    assert!(
        ass.ends_with("Dialogue: 0,0:01:02.50,0:01:04.00,Default,,0,0,0,,{\\an8}Rock & roll, isn't it?\\N5 < 6\n"),
        "{ass}"
    );
    assert_eq!(
        tekst(zrob(ass.as_bytes(), "ass", "srt")),
        "1\n00:01:02,500 --> 00:01:04,000\n{\\an8}Rock & roll, isn't it?\n5 < 6\n\n"
    );
}

#[test]
fn zepsute_napisy_maja_numer_wiersza() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nTak\n\n2\n00:00:0x,000 --> 00:00:04,000\nNie\n";
    let t = odmowa(srt.as_bytes(), "srt", "vtt").tekst();
    assert_eq!(t.pl, "wiersz 6: nieczytelny czas „00:00:0x,000 --> 00:00:04,000”");
    assert_eq!(t.en, "line 6: unreadable time “00:00:0x,000 --> 00:00:04,000”");
    for d in ["", "To jest zwykły list.", "WEBVTT\n\n"] {
        odmowa(d.as_bytes(), "srt", "vtt");
    }
}

/// GLB z jednym trójkątem (0,0,0) (1,0,0) (0,1,0).
fn glb(wezel: &str, tryb: u32, numery: [u16; 3]) -> Vec<u8> {
    let js = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0{wezel}}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"mode":{tryb}}}]}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},{{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
        "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],"buffers":[{{"byteLength":42}}]}}"#
    );
    let mut js = js.into_bytes();
    js.resize(js.len().next_multiple_of(4), b' ');
    let mut bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    bin.extend(numery.iter().flat_map(|x| x.to_le_bytes()));
    bin.extend([0, 0]);
    let mut o = b"glTF\x02\0\0\0".to_vec();
    o.extend(((12 + 8 + js.len() + 8 + bin.len()) as u32).to_le_bytes());
    for (typ, d) in [(b"JSON", &js), (b"BIN\0", &bin)] {
        o.extend((d.len() as u32).to_le_bytes());
        o.extend(typ);
        o.extend(d);
    }
    o
}

/// Punkty trójkątów z binarnego STL.
fn trojkaty(stl: &[u8]) -> Vec<[f32; 9]> {
    stl[84..]
        .chunks(50)
        .map(|t| std::array::from_fn(|i| f32::from_le_bytes(t[12 + i * 4..16 + i * 4].try_into().unwrap())))
        .collect()
}

#[test]
fn model_glb_na_druk_3d_z_przesunieciem_i_odbiciem() {
    let stl = zrob(
        &glb(r#","translation":[10,0,0],"scale":[2,2,2]"#, 4, [0, 1, 2]),
        "glb",
        "stl",
    );
    assert_eq!(trojkaty(&stl), [[10., 0., 0., 12., 0., 0., 10., 2., 0.]]);
    // lustrzane odbicie odwraca kolejność punktów, żeby ściana dalej patrzyła na zewnątrz
    let stl = zrob(&glb(r#","scale":[-1,1,1]"#, 4, [0, 1, 2]), "glb", "stl");
    assert_eq!(trojkaty(&stl), [[0., 0., 0., 0., 1., 0., -1., 0., 0.]]);
    let obj = tekst(zrob(&glb("", 4, [0, 1, 2]), "glb", "obj"));
    assert!(obj.contains("v 1 0 0\n") && obj.ends_with("f 1 2 3\n"), "{obj}");
}

#[test]
fn model_bez_trojkatow_albo_uszkodzony_to_odmowa() {
    let caly = glb("", 4, [0, 1, 2]);
    for (d, opis) in [
        (glb("", 1, [0, 1, 2]), "same linie"),
        (glb("", 4, [0, 1, 9]), "numer punktu spoza siatki"),
        (glb(r#","children":[0]"#, 4, [0, 1, 2]), "pętla obiektów"),
        (caly[..caly.len() - 20].to_vec(), "ucięty"),
        (b"<html>404</html>".to_vec(), "strona zamiast modelu"),
    ] {
        assert!(
            matches!(zamien(&d, "glb", "stl", &Opcje::default()), Err(Powod::Zly(_))),
            "{opis}"
        );
    }
}

/// PSD 2×1 RGB bez kompresji; `kanaly` to R, G, B i ewentualnie przezroczystość.
fn psd(kanaly: &[[u8; 2]], jest_splaszczony: u8) -> Vec<u8> {
    let mut o = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
    o.extend((kanaly.len() as u16).to_be_bytes());
    o.extend([0, 0, 0, 1, 0, 0, 0, 2, 0, 8, 0, 3, 0, 0, 0, 0]);
    let zasob = [
        b"8BIM\x04\x21\0\0\0\0\0\x05\0\0\0\x01".as_slice(),
        &[jest_splaszczony, 0],
    ]
    .concat();
    o.extend((zasob.len() as u32).to_be_bytes());
    o.extend(zasob);
    // warstwy: ujemna liczba znaczy, że czwarty kanał to przezroczystość całości
    let warstwy: &[u8] = if kanaly.len() > 3 {
        &[0, 0, 0, 2, 0xFF, 0xFF]
    } else {
        &[]
    };
    o.extend((warstwy.len() as u32).to_be_bytes());
    o.extend(warstwy);
    o.extend([0, 0]);
    o.extend(kanaly.iter().flatten());
    o
}

#[test]
fn psd_na_png() {
    let p = image::load_from_memory(&zrob(&psd(&[[200, 0], [100, 0], [50, 255]], 1), "psd", "png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(
        (p.get_pixel(0, 0).0, p.get_pixel(1, 0).0),
        ([200, 100, 50, 255], [0, 0, 255, 255])
    );
    // półprzezroczysta czerwień leży w PSD na białym tle: w PNG wraca czysty kolor
    let p = image::load_from_memory(&zrob(
        &psd(&[[255, 0], [127, 0], [127, 0], [128, 255]], 1),
        "psd",
        "png",
    ))
    .unwrap()
    .to_rgba8();
    assert_eq!(p.get_pixel(0, 0).0, [255, 0, 0, 128]);
    let Powod::Zly(e) = odmowa(&psd(&[[0, 0], [0, 0], [0, 0]], 0), "psd", "png") else {
        panic!("zły rodzaj odmowy")
    };
    assert!(
        e.pl.contains("Maksymalizuj zgodność") && e.en.contains("Maximize Compatibility"),
        "{e:?}"
    );
}

#[test]
fn zdjecie_z_telefonu_stoi_prosto_i_nie_zdradza_miejsca() {
    let j = jpg_z_telefonu(64, 32, 6);
    for na in ["png", "webp", "pdf", "jpg"] {
        let o = zrob(&j, "jpg", na);
        assert!(!zawiera(&o, b"TAJNE") && !zawiera(&o, b"Exif"), "{na}");
    }
    let p = image::load_from_memory(&zrob(&j, "jpg", "png")).unwrap().to_rgb8();
    assert_eq!(p.dimensions(), (32, 64));
    let (gora, dol) = (p.get_pixel(16, 8).0, p.get_pixel(16, 56).0);
    assert!(gora[0] > 180 && dol[2] > 180, "{gora:?} {dol:?}");
}

#[test]
fn zdjecie_w_pdf_jest_oryginalne_i_stoi_tak_jak_w_png() {
    // zdjęcie idzie do PDF bajt w bajt (bez opisów), a obrót robi strona: ma wyglądać jak PNG z tego samego pliku
    let srednie = |d: &[u8]| {
        let o = image::load_from_memory(d).unwrap().to_rgb8();
        let (w, h) = o.dimensions();
        [
            (w / 4, h / 4),
            (w * 3 / 4, h / 4),
            (w / 4, h * 3 / 4),
            (w * 3 / 4, h * 3 / 4),
        ]
        .map(|(x, y)| o.get_pixel(x, y).0)
    };
    // cztery różne ćwiartki pokażą każdy obrót i odbicie
    let cwiartki = RgbImage::from_fn(96, 64, |x, y| match (x < 48, y < 32) {
        (true, true) => Rgb([200, 40, 40]),
        (false, true) => Rgb([40, 200, 40]),
        (true, false) => Rgb([40, 40, 200]),
        (false, false) => Rgb([200, 200, 40]),
    });
    let zwykly = zrob(&png(cwiartki), "png", "jpg");
    for obrot in 1..=8 {
        let mut j = jpg_z_telefonu(96, 64, obrot);
        let k = j.windows(5).position(|x| x == b"TAJNE").unwrap() + 5;
        j.truncate(k);
        j.extend_from_slice(&zwykly[2..]);
        let pdf = zrob(&j, "jpg", "pdf");
        assert!(zawiera(&pdf, b"DCTDecode") && !zawiera(&pdf, b"TAJNE"));
        let strona = &strony_pdf(&pdf, "png", &Opcje::default()).unwrap()[0].1;
        for (a, b) in srednie(strona).iter().zip(srednie(&zrob(&j, "jpg", "png"))) {
            assert!(
                a.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 12),
                "obrót {obrot}: {a:?} {b:?}"
            );
        }
    }
}

#[test]
fn uciete_i_obce_pliki_to_odmowa_a_nie_szary_obraz() {
    let szum = RgbImage::from_fn(200, 200, |x, y| {
        Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, (x * y % 256) as u8])
    });
    let p = png(szum);
    let j = zrob(&p, "png", "jpg");
    let w = zrob(&p, "png", "webp");
    for (d, z) in [(&p, "png"), (&j, "jpg"), (&w, "webp")] {
        assert!(
            matches!(odmowa(&d[..d.len() / 2], z, "bmp"), Powod::Zly(_)),
            "{z} ucięty"
        );
    }
    odmowa(b"<!DOCTYPE html><html>404</html>", "jpg", "png");
    odmowa(b"", "png", "jpg");
}

#[test]
fn przezroczystosc_na_jpg_daje_biale_tlo() {
    let o = RgbaImage::from_fn(32, 32, |x, _| {
        if x < 16 {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([0, 0, 200, 255])
        }
    });
    let j = image::load_from_memory(&zrob(&png(o), "png", "bmp")).unwrap().to_rgb8();
    assert_eq!(
        (j.get_pixel(2, 2).0, j.get_pixel(30, 2).0),
        ([255, 255, 255], [0, 0, 200])
    );
}

#[test]
fn zmniejszanie_liczy_sie_raz_i_nigdy_nie_powieksza() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60"><rect width="100" height="60" fill="#0a0"/></svg>"##;
    let wymiary = |d: &[u8], z: &str, s: Skala| {
        let o = zamien(
            d,
            z,
            "png",
            &Opcje {
                skala: Some(s),
                ..Default::default()
            },
        )
        .unwrap();
        let o = image::load_from_memory(&o).unwrap();
        (o.width(), o.height())
    };
    assert_eq!(wymiary(svg, "svg", Skala::Procent(50.0)), (50, 30));
    let p = png(dwa_kolory(100, 60));
    assert_eq!(wymiary(&p, "png", Skala::Procent(50.0)), (50, 30));
    assert_eq!(wymiary(&p, "png", Skala::Krotszy(30)), (50, 30));
    assert_eq!(wymiary(&p, "png", Skala::Pole(1920, 1080)), (100, 60));
}

#[test]
fn svg_ktorego_nie_da_sie_narysowac_w_calosci() {
    let pusty = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    let obcy = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/><image href="http://example.com/a.png" width="9" height="9"/></svg>"#;
    // Mermaid i draw.io trzymają podpisy jako HTML: to umie narysować tylko przeglądarka
    let html = br#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><rect width="5" height="5"/><foreignObject width="50" height="50"><p>Start</p></foreignObject></svg>"#;
    assert!(matches!(odmowa(pusty, "svg", "png"), Powod::Zly(_)));
    assert!(matches!(odmowa(obcy, "svg", "png"), Powod::Zly(_)));
    assert!(matches!(odmowa(html, "svg", "png"), Powod::Nie(_)));
    assert!(matches!(
        odmowa(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect", "svg", "png"),
        Powod::Zly(_)
    ));
}

#[test]
fn animacja_nie_traci_ruchu_po_cichu() {
    let mut b = Vec::new();
    {
        let mut e = image::codecs::gif::GifEncoder::new(&mut b);
        for k in [Rgba([255, 0, 0, 255]), Rgba([0, 255, 0, 255])] {
            e.encode_frame(image::Frame::new(RgbaImage::from_pixel(8, 8, k)))
                .unwrap();
        }
    }
    assert!(matches!(odmowa(&b, "gif", "png"), Powod::Nie(_)));
}

#[test]
fn zdjecia_na_strony_pdf_i_z_powrotem() {
    let (a, b) = (
        png(RgbImage::from_pixel(150, 75, Rgb([250, 0, 0]))),
        png(RgbImage::from_pixel(60, 120, Rgb([0, 0, 250]))),
    );
    let pdf = obrazy_do_pdf(&[(a, "png".to_owned()), (b, "png".to_owned())], &Opcje::default()).unwrap();
    let strony = strony_pdf(&pdf, "png", &Opcje::default()).unwrap();
    let kolory: Vec<_> = strony
        .iter()
        .map(|(nr, d)| {
            let o = image::load_from_memory(d).unwrap().to_rgb8();
            (*nr, o.dimensions(), o.get_pixel(o.width() / 2, o.height() / 2).0)
        })
        .collect();
    assert_eq!(kolory, [(1, (150, 75), [250, 0, 0]), (2, (60, 120), [0, 0, 250])]);
    let druga = strony_pdf(
        &pdf,
        "jpg",
        &Opcje {
            strony: Some(vec![2]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(druga.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [2]);
    assert!(strony_pdf(&pdf[..pdf.len() / 3], "png", &Opcje::default()).is_err());
}

#[test]
fn czcionka_na_strone_i_z_powrotem() {
    let woff2 = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../hq/web/fonts/kroje/russo-one-latin-400-normal.woff2"
    ))
    .unwrap();
    let ttf = zrob(&woff2, "woff2", "ttf");
    assert!(ttf.starts_with(&[0, 1, 0, 0]) && ttf.len() > woff2.len());
    let nowy = zrob(&ttf, "ttf", "woff2");
    assert!(nowy.starts_with(b"wOF2") && nowy.len() < woff2.len() * 11 / 10);
    assert_eq!(zrob(&nowy, "woff2", "ttf").len(), ttf.len());
    // TTF nazwany OTF nie otworzy się w programie, który ufa końcówce
    assert_eq!(
        odmowa(&woff2, "woff2", "otf").tekst().en,
        "the file holds a TTF font: save it as ttf"
    );
    for d in [
        &ttf[..ttf.len() - 200],
        &woff2[..woff2.len() - 200],
        b"wOF2",
        b"<html>404</html>",
    ] {
        assert!(matches!(odmowa(d, "ttf", "woff2"), Powod::Zly(_)));
    }
}

fn glb_surowy(js: &str, mut bin: Vec<u8>) -> Vec<u8> {
    let mut js = js.as_bytes().to_vec();
    js.resize(js.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut o = b"glTF\x02\0\0\0".to_vec();
    o.extend(((12 + 8 + js.len() + 8 + bin.len()) as u32).to_le_bytes());
    for (typ, d) in [(b"JSON", &js), (b"BIN\0", &bin)] {
        o.extend((d.len() as u32).to_le_bytes());
        o.extend(typ);
        o.extend(d);
    }
    o
}

#[test]
fn glb_akcesor_bez_danych_ponad_limit_to_odmowa() {
    let js = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
        "accessors":[{"componentType":5126,"count":500000,"type":"VEC3"},{"bufferView":0,"componentType":5123,"count":3,"type":"SCALAR"}],
        "bufferViews":[{"buffer":0,"byteLength":6}],"buffers":[{"byteLength":6}]}"#;
    let bin = [0u16, 1, 2].iter().flat_map(|x| x.to_le_bytes()).collect();
    assert!(matches!(odmowa(&glb_surowy(js, bin), "glb", "stl"), Powod::Zly(_)));
}

#[test]
fn glb_sparse_tylko_unsigned_i_bez_blednego_indeksu() {
    let mut base: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    base.extend([0u16, 1, 2].iter().flat_map(|x| x.to_le_bytes()));
    base.extend([0, 0]);
    let zbuduj = |ict: u32, idx_bajty: &[u8]| {
        let mut bin = base.clone();
        let idx_off = bin.len();
        bin.extend_from_slice(idx_bajty);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let val_off = bin.len();
        bin.extend([9f32, 9., 9.].iter().flat_map(|x| x.to_le_bytes()));
        let js = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3",
                "sparse":{{"count":1,"indices":{{"bufferView":2,"componentType":{ict}}},"values":{{"bufferView":3}}}}}},
                {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}},
                {{"buffer":0,"byteOffset":{idx_off},"byteLength":{}}},{{"buffer":0,"byteOffset":{val_off},"byteLength":12}}],
            "buffers":[{{"byteLength":{}}}]}}"#,
            idx_bajty.len(),
            bin.len()
        );
        glb_surowy(&js, bin)
    };
    for (ict, idx) in [
        (5126, (-1.0f32).to_le_bytes().to_vec()),
        (5120, vec![0xFF]),
        (5122, (-1i16).to_le_bytes().to_vec()),
    ] {
        assert!(matches!(odmowa(&zbuduj(ict, &idx), "glb", "stl"), Powod::Zly(_)));
    }
    let stl = zrob(&zbuduj(5121, &[1]), "glb", "stl");
    assert_eq!(trojkaty(&stl), [[0., 0., 0., 9., 9., 9., 0., 1., 0.]]);
}

#[test]
fn panorama_png_na_pdf_pomija_nieudany_pomocniczy_jpg() {
    // ponad 65500 px szerokości i szum > 200 KB po zlib: JPG zawiedzie, ale bezstratny PDF musi przejść
    let mut stan: u32 = 123_456_789;
    let ob = RgbImage::from_fn(65_501, 4, |_, _| {
        stan = stan.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Rgb([(stan >> 16) as u8, (stan >> 8) as u8, stan as u8])
    });
    let pdf = obrazy_do_pdf(&[(png(ob), "png".into())], &Opcje::default()).expect("panorama PDF");
    assert_eq!(jarvo_konwerter::stron_pdf(&pdf).unwrap(), 1);
}

fn pdf_z_rozmiarem(media_box: &str) -> Vec<u8> {
    let o1 = "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
    let o2 = "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
    let o3 = format!("3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [{media_box}] >>\nendobj\n");
    let mut s = String::from("%PDF-1.4\n");
    let mut off = Vec::new();
    for o in [o1, o2, o3.as_str()] {
        off.push(s.len());
        s.push_str(o);
    }
    let xref = s.len();
    s.push_str("xref\n0 4\n0000000000 65535 f \n");
    for x in off {
        s.push_str(&format!("{x:010} 00000 n \n"));
    }
    s.push_str(&format!(
        "trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    s.into_bytes()
}

#[test]
fn pdf_z_zerowym_lub_nieskonczonym_rozmiarem_daje_jasny_blad() {
    for box_str in ["0 0 0 0", "0 0 10000000000000000000000000000000000000000 100"] {
        let Powod::Zly(t) =
            strony_pdf(&pdf_z_rozmiarem(box_str), "png", &Opcje::default()).expect_err("miała być odmowa")
        else {
            panic!("{box_str}: zły rodzaj odmowy")
        };
        assert!(
            t.pl.contains("błędny rozmiar") && t.en.contains("invalid size"),
            "{t:?}"
        );
    }
}

#[test]
fn napisy_srt_ze_znakami_specjalnymi_ass_przechodza() {
    let srt = "1\n00:00:01,000 --> 00:00:03,000\n{śmiech} C:\\nowy\\Nowy\\helper <b>ok</b>\n\n2\n00:00:04,000 --> 00:00:06,000\necho foo \\\nbar\n\n";
    let ass = tekst(zrob(srt.as_bytes(), "srt", "ass"));
    assert!(!ass.contains("\\n") && !ass.contains("\\h"), "{ass}");
    assert!(
        ass.contains("\\\u{2060}n") && ass.contains("\\\u{2060}N") && ass.contains("\\\u{2060}h"),
        "{ass}"
    );
    assert!(ass.contains("echo foo \\\\Nbar"), "{ass}");
    assert_eq!(tekst(zrob(ass.as_bytes(), "ass", "srt")), srt);
    let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nC:\\Nowy\\plik\n\n";
    let ass_vtt = tekst(zrob(vtt.as_bytes(), "vtt", "ass"));
    assert!(ass_vtt.contains("\\\u{2060}N"), "{ass_vtt}");
}

#[test]
fn napisy_srt_zmiana_kolejnosci_po_zaokragleniu_do_setnych_ass() {
    let srt = "1\n00:00:01,002 --> 00:00:02,015\nPierwszy\n\n2\n00:00:01,008 --> 00:00:02,005\nDrugi\n\n";
    let ass = tekst(zrob(srt.as_bytes(), "srt", "ass"));
    assert!(ass.contains("Pierwszy") && ass.contains("Drugi"), "{ass}");
}
