//! Modele 3D: GLB na STL (binarny) i OBJ.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use draco_core::{DecodeLimits, Mesh, MeshDecoder};
use serde_json::Value;

use crate::{Wynik, meshopt};

/// Pole opisu sceny; brak pola to `null`, bo prawie każde w glTF jest nieobowiązkowe.
#[derive(Clone, Copy)]
struct Js<'a>(&'a Value);

impl<'a> Js<'a> {
    fn pole(self, k: &str) -> Js<'a> {
        Js(&self.0[k])
    }
    fn el(self, i: usize) -> Js<'a> {
        Js(&self.0[i])
    }
    fn ile(self) -> usize {
        self.0.as_array().map_or(0, Vec::len)
    }
    fn jest(self) -> bool {
        !self.0.is_null()
    }
    fn num(self) -> Option<f64> {
        self.0.as_f64()
    }
    /// Liczba całkowita nieujemna (indeks, rozmiar); niektóre programy zapisują ją jako „3.0”.
    fn idx(self) -> Option<usize> {
        self.num()
            .filter(|x| *x >= 0.0 && *x < 4e15 && x.fract() == 0.0)
            .map(|x| x as usize)
    }
    fn tekst(self) -> &'a str {
        self.0.as_str().unwrap_or("")
    }
}

fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

type M4 = [f64; 16]; // kolumnami, jak w glTF

const JEDN: M4 = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];
const MAX_PUSTY_AKCESOR: usize = 1_000_000;
const LIMIT_SCENY_BAZA: usize = 5_000_000;
const LIMIT_SCENY_NA_BAJT: usize = 10;
const LIMIT_SCENY_MAKS: usize = 60_000_000;

fn limit_sceny(waga: usize) -> usize {
    LIMIT_SCENY_BAZA
        .saturating_add(waga.saturating_mul(LIMIT_SCENY_NA_BAJT))
        .min(LIMIT_SCENY_MAKS)
}

pub(crate) struct Bryla {
    pub nazwa: String,
    pub poz: Vec<[f32; 3]>,
    pub norm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub tr: Vec<[u32; 3]>,
}

fn mnoz(a: &M4, b: &M4) -> M4 {
    let mut o = [0.0f64; 16];
    for k in 0..4 {
        for w in 0..4 {
            let mut s = 0.0;
            for i in 0..4 {
                s += a[i * 4 + w] * b[k * 4 + i];
            }
            o[k * 4 + w] = s;
        }
    }
    o
}

fn wyznacznik3(m: &M4) -> f64 {
    m[0] * (m[5] * m[10] - m[9] * m[6]) - m[4] * (m[1] * m[10] - m[9] * m[2]) + m[8] * (m[1] * m[6] - m[5] * m[2])
}

fn punkt(m: &M4, p: &[f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

/// Normalna mnożona przez macierz dopełnień: dobra także przy nierównej skali i odbiciu.
fn normalna(m: &M4, n: &[f64; 3]) -> [f32; 3] {
    let k = [
        [
            m[5] * m[10] - m[9] * m[6],
            m[8] * m[6] - m[4] * m[10],
            m[4] * m[9] - m[8] * m[5],
        ],
        [
            m[9] * m[2] - m[1] * m[10],
            m[0] * m[10] - m[8] * m[2],
            m[8] * m[1] - m[0] * m[9],
        ],
        [
            m[1] * m[6] - m[5] * m[2],
            m[4] * m[2] - m[0] * m[6],
            m[0] * m[5] - m[4] * m[1],
        ],
    ];
    let z = if wyznacznik3(m) < 0.0 { -1.0 } else { 1.0 };
    let mut o = [0.0f64; 3];
    for i in 0..3 {
        o[i] = z * (k[i][0] * n[0] + k[i][1] * n[1] + k[i][2] * n[2]);
    }
    let d = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
    if d > 0.0 {
        [(o[0] / d) as f32, (o[1] / d) as f32, (o[2] / d) as f32]
    } else {
        [0.0, 0.0, 0.0]
    }
}

struct Plik<'a> {
    j: Js<'a>,
    bin: &'a [u8],
    limit: usize,
    /// Widoki spakowane meshoptem: kilka siatek czyta często ten sam.
    rozpakowane: RefCell<HashMap<usize, Rc<[u8]>>>,
}

/// Dane widoku: wprost z pliku albo rozpakowane.
enum Dane<'a> {
    Plik(&'a [u8]),
    Rozpakowane(Rc<[u8]>),
}

impl std::ops::Deref for Dane<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Plik(d) => d,
            Self::Rozpakowane(d) => d,
        }
    }
}

fn skladowe(typ: &str) -> usize {
    match typ {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" | "MAT2" => 4,
        "MAT3" => 9,
        "MAT4" => 16,
        _ => 0,
    }
}

fn bajtow(ct: usize) -> usize {
    match ct {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => 0,
    }
}

fn liczba(b: &[u8], i: usize, ct: usize, norm: bool) -> f64 {
    match ct {
        5126 => f32::from_bits(le32(b, i)) as f64,
        5125 => le32(b, i) as f64,
        5123 => f64::from(le16(b, i)) / if norm { 65535.0 } else { 1.0 },
        5122 => {
            let v = f64::from(le16(b, i) as i16);
            if norm { (v / 32767.0).max(-1.0) } else { v }
        }
        5121 => b[i] as f64 / if norm { 255.0 } else { 1.0 },
        _ => {
            let v = f64::from(b[i] as i8);
            if norm { (v / 127.0).max(-1.0) } else { v }
        }
    }
}

impl<'a> Plik<'a> {
    fn widok(&self, nr: usize) -> Wynik<(Dane<'a>, usize)> {
        let v = self.j.pole("bufferViews").el(nr);
        let krok = v.pole("byteStride").idx().unwrap_or(0);
        let ext = v.pole("extensions");
        let m = [ext.pole("EXT_meshopt_compression"), ext.pole("KHR_meshopt_compression")]
            .into_iter()
            .find(|m| m.jest());
        let Some(m) = m else {
            return Ok((Dane::Plik(self.kawalek(v)?), krok));
        };
        if let Some(d) = self.rozpakowane.borrow().get(&nr) {
            return Ok((Dane::Rozpakowane(d.clone()), krok));
        }
        let ile = |n: &str| m.pole(n).idx().unwrap_or(0);
        let tryb = m.pole("mode").tekst();
        let ile_el = ile("count");
        if tryb == "ATTRIBUTES" && ile_el > self.limit {
            return zly!(
                "model jest za duży: ma za dużo punktów",
                "the model is too large: it has too many vertices"
            );
        }
        if matches!(tryb, "TRIANGLES" | "INDICES") && ile_el / 3 > self.limit {
            return zly!(
                "model jest za duży: ma za dużo trójkątów",
                "the model is too large: it has too many triangles"
            );
        }
        let Some(d) = meshopt::rozpakuj(
            self.kawalek(m)?,
            ile_el,
            ile("byteStride"),
            tryb,
            m.pole("filter").tekst(),
        ) else {
            return zly!(
                "siatka spakowana meshopt jest uszkodzona",
                "the meshopt-compressed mesh is damaged"
            );
        };
        let d: Rc<[u8]> = d.into();
        self.rozpakowane.borrow_mut().insert(nr, d.clone());
        Ok((Dane::Rozpakowane(d), krok))
    }

    /// Bajty spod `buffer`, `byteOffset` i `byteLength` opisu `v`.
    fn kawalek(&self, v: Js) -> Wynik<&'a [u8]> {
        let (buf, od, ile) = (
            v.pole("buffer").idx().unwrap_or(0),
            v.pole("byteOffset").idx().unwrap_or(0),
            v.pole("byteLength").idx(),
        );
        let ile = match ile {
            Some(x) => x,
            None => return zly!("model wskazuje na brakujące dane", "the model points to missing data"),
        };
        if buf != 0 || self.j.pole("buffers").el(0).pole("uri").jest() {
            return zly!(
                "model trzyma siatkę w osobnym pliku, a nie w środku GLB",
                "the model keeps its mesh in a separate file, not inside the GLB"
            );
        }
        if od > self.bin.len() || ile > self.bin.len() - od {
            return zly!(
                "model jest ucięty: siatka wychodzi poza koniec pliku",
                "the model is truncated: the mesh runs past the end of the file"
            );
        }
        Ok(&self.bin[od..od + ile])
    }

    /// `ile` elementów po `n` liczb typu `ct` spod `bufferView` i `byteOffset` opisu `v`.
    fn surowe(&self, v: Js, ile: usize, n: usize, ct: usize, norm: bool) -> Wynik<Vec<f64>> {
        let (b, krok) = self.widok(v.pole("bufferView").idx().unwrap_or(usize::MAX))?;
        let od = v.pole("byteOffset").idx().unwrap_or(0);
        let s = bajtow(ct);
        let krok = if krok == 0 { s * n } else { krok };
        if ile > 0 && (krok > 4096 || od > b.len() || ile > b.len() || (ile - 1) * krok + s * n > b.len() - od) {
            return zly!(
                "model jest uszkodzony: opis siatki nie zgadza się z danymi",
                "the model is damaged: the mesh description does not match the data"
            );
        }
        Ok((0..ile * n)
            .map(|i| liczba(&b, od + i / n * krok + i % n * s, ct, norm))
            .collect())
    }

    /// Dane akcesora jako liczby; `n` składowych na element.
    fn akcesor(&self, nr: usize, n: usize) -> Wynik<Vec<f64>> {
        let a = self.j.pole("accessors").el(nr);
        let ct = a.pole("componentType").idx().unwrap_or(0);
        let ile = a.pole("count").idx().unwrap_or(0);
        if skladowe(a.pole("type").tekst()) != n || bajtow(ct) == 0 || ile > 200_000_000 {
            return zly!(
                "model jest uszkodzony: zły typ danych siatki",
                "the model is damaged: wrong mesh data type"
            );
        }
        let norm = a.pole("normalized").0 == &Value::Bool(true);
        let mut o = if a.pole("bufferView").jest() {
            self.surowe(a, ile, n, ct, norm)?
        } else if ile <= MAX_PUSTY_AKCESOR / n {
            vec![0.0; ile * n]
        } else {
            return zly!(
                "model jest uszkodzony: siatka bez danych",
                "the model is damaged: a mesh without data"
            );
        };
        let s = a.pole("sparse");
        if s.jest() {
            let m = s.pole("count").idx().unwrap_or(0);
            let (si, sv) = (s.pole("indices"), s.pole("values"));
            let ict = si.pole("componentType").idx().unwrap_or(0);
            if !matches!(ict, 5121 | 5123 | 5125) {
                return zly!(
                    "model jest uszkodzony: zły typ poprawek siatki",
                    "the model is damaged: wrong type of mesh corrections"
                );
            }
            let gdzie = self.surowe(si, m, 1, ict, false)?;
            let co = self.surowe(sv, m, n, ct, norm)?;
            for (g, c) in gdzie.iter().zip(co.chunks_exact(n)) {
                let cel = (*g as usize)
                    .checked_mul(n)
                    .and_then(|od| Some(od..od.checked_add(n)?))
                    .and_then(|r| o.get_mut(r));
                let Some(cel) = cel else {
                    return zly!(
                        "model jest uszkodzony: poprawka poza siatką",
                        "the model is damaged: a correction outside the mesh"
                    );
                };
                cel.copy_from_slice(c);
            }
        }
        Ok(o)
    }

    /// Siatka rozpakowana z Draco; bez tego rozszerzenia `None`.
    fn draco(&self, r: Js<'a>, max_punktow: usize, max_trojkatow: usize) -> Wynik<Option<(Mesh, Js<'a>)>> {
        if !r.jest() {
            return Ok(None);
        }
        let (b, _) = self.widok(r.pole("bufferView").idx().unwrap_or(usize::MAX))?;
        let limity = DecodeLimits::default()
            .with_max_points(max_punktow as u64)
            .with_max_faces(max_trojkatow as u64);
        match MeshDecoder::new().decode_bytes(&b, limity) {
            Ok(m) => Ok(Some((m, r.pole("attributes")))),
            Err(_) => zly!(
                "siatka spakowana Draco jest uszkodzona",
                "the Draco-compressed mesh is damaged"
            ),
        }
    }

    /// Dane siatki: ze strumienia Draco, gdy tam są, a jak nie, ze zwykłego akcesora `nr`.
    fn dane(&self, sp: Option<&(Mesh, Js<'a>)>, nazwa: &str, nr: usize, n: usize) -> Wynik<Vec<f64>> {
        let Some((m, at)) = sp else {
            return self.akcesor(nr, n);
        };
        let Some(id) = at.pole(nazwa).idx() else {
            return self.akcesor(nr, n);
        };
        let a = self.j.pole("accessors").el(nr);
        let (ct, norm) = (
            a.pole("componentType").idx().unwrap_or(0),
            a.pole("normalized").0 == &Value::Bool(true),
        );
        let b = m
            .attribute_by_unique_id(id as u32)
            .and_then(|x| x.read_packed_bytes(m.num_points()).ok());
        let s = bajtow(ct);
        match b {
            Some(b) if s > 0 && b.len() == m.num_points() * n * s => {
                Ok((0..b.len() / s).map(|i| liczba(&b, i * s, ct, norm)).collect())
            }
            _ => zly!(
                "siatka spakowana Draco nie zgadza się z opisem modelu",
                "the Draco-compressed mesh does not match the model description"
            ),
        }
    }

    fn macierz(&self, w: Js) -> M4 {
        let m = w.pole("matrix");
        if m.ile() == 16 {
            return std::array::from_fn(|i| m.el(i).num().unwrap_or(0.0));
        }
        let l = |n: &str, i: usize, d: f64| -> f64 { w.pole(n).el(i).num().unwrap_or(d) };
        let (x, y, z, s) = (
            l("rotation", 0, 0.0),
            l("rotation", 1, 0.0),
            l("rotation", 2, 0.0),
            l("rotation", 3, 1.0),
        );
        let (sx, sy, sz) = (l("scale", 0, 1.0), l("scale", 1, 1.0), l("scale", 2, 1.0));
        [
            (1.0 - 2.0 * (y * y + z * z)) * sx,
            2.0 * (x * y + z * s) * sx,
            2.0 * (x * z - y * s) * sx,
            0.0,
            2.0 * (x * y - z * s) * sy,
            (1.0 - 2.0 * (x * x + z * z)) * sy,
            2.0 * (y * z + x * s) * sy,
            0.0,
            2.0 * (x * z + y * s) * sz,
            2.0 * (y * z - x * s) * sz,
            (1.0 - 2.0 * (x * x + y * y)) * sz,
            0.0,
            l("translation", 0, 0.0),
            l("translation", 1, 0.0),
            l("translation", 2, 0.0),
            1.0,
        ]
    }
}

/// Rozszerzenia, które nie zmieniają kształtu (materiały, tekstury, światła) albo które umiemy.
fn znane(r: &str) -> bool {
    r.starts_with("KHR_materials_")
        || matches!(
            r,
            "KHR_draco_mesh_compression"
                | "EXT_meshopt_compression"
                | "KHR_meshopt_compression"
                | "KHR_mesh_quantization"
                | "KHR_texture_transform"
                | "KHR_texture_basisu"
                | "KHR_lights_punctual"
                | "EXT_texture_webp"
                | "EXT_texture_avif"
                | "KHR_animation_pointer"
                | "KHR_node_visibility"
        )
}

pub(crate) fn czytaj_glb(d: &[u8]) -> Wynik<Vec<Bryla>> {
    if d.len() < 20 || !d.starts_with(b"glTF") {
        return zly!("to nie jest plik GLB", "this is not a GLB file");
    }
    if le32(d, 4) != 2 {
        return zly!(
            "GLB w wersji {} nie jest obsługiwany (tylko 2)",
            "GLB version {} is not supported (only 2)",
            le32(d, 4)
        );
    }
    let calosc = le32(d, 8) as usize;
    if calosc > d.len() {
        return zly!(
            "plik GLB jest ucięty: ma {} B zamiast {} B",
            "the GLB file is truncated: it has {} B instead of {} B",
            d.len(),
            calosc
        );
    }
    let mut p = 12;
    let mut js: Option<&[u8]> = None;
    let mut bin: &[u8] = &[];
    while p + 8 <= calosc {
        let ile = le32(d, p) as usize;
        let typ = le32(d, p + 4);
        p += 8;
        if ile > calosc - p {
            return zly!(
                "plik GLB jest uszkodzony: część wychodzi poza koniec",
                "the GLB file is damaged: a chunk runs past the end"
            );
        }
        if typ == 0x4E4F534A && js.is_none() {
            js = Some(&d[p..p + ile]);
        } else if typ == 0x004E4942 && bin.is_empty() {
            bin = &d[p..p + ile];
        }
        p += ile;
    }
    let j = match js {
        Some(x) => match serde_json::from_slice::<Value>(x.trim_ascii_end().strip_suffix(b"\0").unwrap_or(x)) {
            Ok(j) => j,
            Err(e) => {
                return zly!(
                    "opis sceny w GLB jest uszkodzony (znak {})",
                    "the scene description in the GLB is damaged (character {})",
                    e.column()
                );
            }
        },
        None => {
            return zly!(
                "GLB nie ma opisu sceny (JSON)",
                "the GLB has no scene description (JSON)"
            );
        }
    };
    let j = Js(&j);
    let wym = j.pole("extensionsRequired");
    for i in 0..wym.ile() {
        let r = wym.el(i).tekst();
        if !znane(r) {
            return nie!(
                "model wymaga rozszerzenia {}, którego nie obsługuję",
                "the model requires the extension {}, which is not supported",
                r
            );
        }
    }
    let f = Plik {
        j,
        bin,
        limit: limit_sceny(d.len()),
        rozpakowane: RefCell::default(),
    };
    let wez = f.j.pole("nodes");
    // macierze świata wszystkich węzłów
    let mut swiat: Vec<Option<M4>> = vec![None; wez.ile()];
    let mut stos: Vec<(usize, M4)> = Vec::new();
    let sc =
        f.j.pole("scenes")
            .el(f.j.pole("scene").idx().unwrap_or(0))
            .pole("nodes");
    if f.j.pole("scenes").ile() > 0 {
        for i in (0..sc.ile()).rev() {
            stos.push((sc.el(i).idx().unwrap_or(usize::MAX), JEDN));
        }
    } else {
        let mut dziecko = vec![false; wez.ile()];
        for i in 0..wez.ile() {
            let c = wez.el(i).pole("children");
            for k in 0..c.ile() {
                let n = c.el(k).idx().unwrap_or(usize::MAX);
                if n < dziecko.len() {
                    dziecko[n] = true;
                }
            }
        }
        for i in (0..wez.ile()).rev() {
            if !dziecko[i] {
                stos.push((i, JEDN));
            }
        }
    }
    let mut kolej: Vec<usize> = Vec::new();
    while let Some((i, m)) = stos.pop() {
        if i >= wez.ile() || swiat[i].is_some() {
            return zly!(
                "model jest uszkodzony: złe drzewo obiektów",
                "the model is damaged: broken object tree"
            );
        }
        let w = wez.el(i);
        let s = mnoz(&m, &f.macierz(w));
        swiat[i] = Some(s);
        kolej.push(i);
        let c = w.pole("children");
        for k in (0..c.ile()).rev() {
            stos.push((c.el(k).idx().unwrap_or(usize::MAX), s));
        }
    }
    let mut o = Vec::new();
    let mut razem = (0usize, 0usize);
    for i in kolej {
        let w = wez.el(i);
        if let Some(sm) = w.pole("mesh").idx() {
            let m = swiat[i].unwrap_or(JEDN);
            siatka(&f, sm, w, &m, &swiat, &mut o, &mut razem)?;
        }
    }
    if razem.1 == 0 {
        return zly!("w modelu nie ma żadnego trójkąta", "the model has no triangles");
    }
    Ok(o)
}

fn siatka(
    f: &Plik,
    sm: usize,
    w: Js,
    m: &M4,
    swiat: &[Option<M4>],
    o: &mut Vec<Bryla>,
    (razem_w, razem_tr): &mut (usize, usize),
) -> Wynik<()> {
    let si = f.j.pole("meshes").el(sm);
    let pr = si.pole("primitives");
    if pr.ile() == 0 {
        return zly!(
            "model jest uszkodzony: siatka bez części",
            "the model is damaged: a mesh without parts"
        );
    }
    // szkielet: macierze kości w pozie spoczynkowej sceny
    let mut kosci: Vec<M4> = Vec::new();
    if let Some(sk) = w.pole("skin").idx() {
        let s = f.j.pole("skins").el(sk);
        let jo = s.pole("joints");
        let odw = match s.pole("inverseBindMatrices").idx() {
            Some(a) => f.akcesor(a, 16)?,
            None => Vec::new(),
        };
        for k in 0..jo.ile() {
            let g = match jo.el(k).idx() {
                Some(n) if n < swiat.len() => swiat[n].unwrap_or(JEDN),
                _ => return zly!("model jest uszkodzony: zła kość", "the model is damaged: a bad bone"),
            };
            let mut b = JEDN;
            if odw.len() >= (k + 1) * 16 {
                for z in 0..16 {
                    b[z] = odw[k * 16 + z];
                }
            }
            kosci.push(mnoz(&g, &b));
        }
    }
    for k in 0..pr.ile() {
        let c = pr.el(k);
        let tryb = c.pole("mode").idx().unwrap_or(4);
        if tryb < 4 {
            continue; // punkty i linie nie są bryłą
        }
        let at = c.pole("attributes");
        let ap = match at.pole("POSITION").idx() {
            Some(a) => a,
            None => {
                return zly!(
                    "model jest uszkodzony: siatka bez położeń punktów",
                    "the model is damaged: a mesh without point positions"
                );
            }
        };
        if f.j.pole("accessors").el(ap).pole("count").idx().unwrap_or(0) > f.limit.saturating_sub(*razem_w) {
            return zly!(
                "model jest za duży: ma za dużo punktów",
                "the model is too large: it has too many vertices"
            );
        }
        if tryb == 4
            && let Some(ai) = c.pole("indices").idx()
            && f.j.pole("accessors").el(ai).pole("count").idx().unwrap_or(0) / 3 > f.limit.saturating_sub(*razem_tr)
        {
            return zly!(
                "model jest za duży: ma za dużo trójkątów",
                "the model is too large: it has too many triangles"
            );
        }
        let sp = f.draco(
            c.pole("extensions").pole("KHR_draco_mesh_compression"),
            f.limit.saturating_sub(*razem_w),
            f.limit.saturating_sub(*razem_tr),
        )?;
        let dane = |nazwa: &str, nr: usize, n: usize| f.dane(sp.as_ref(), nazwa, nr, n);
        let pp = dane("POSITION", ap, 3)?;
        let n = pp.len() / 3;
        if n > f.limit.saturating_sub(*razem_w) {
            return zly!(
                "model jest za duży: ma za dużo punktów",
                "the model is too large: it has too many vertices"
            );
        }
        *razem_w += n;
        let pn = match at.pole("NORMAL").idx() {
            Some(a) => dane("NORMAL", a, 3)?,
            None => Vec::new(),
        };
        let pu = match at.pole("TEXCOORD_0").idx() {
            Some(a) => dane("TEXCOORD_0", a, 2)?,
            None => Vec::new(),
        };
        let (mut js, mut wg) = (Vec::new(), Vec::new());
        if !kosci.is_empty()
            && let (Some(a), Some(b)) = (at.pole("JOINTS_0").idx(), at.pole("WEIGHTS_0").idx())
        {
            js = dane("JOINTS_0", a, 4)?;
            wg = dane("WEIGHTS_0", b, 4)?;
        }
        let skora = js.len() == n * 4 && wg.len() == n * 4 && n > 0;
        let mut b = Bryla {
            nazwa: String::new(),
            poz: Vec::with_capacity(n),
            norm: Vec::new(),
            uv: Vec::new(),
            tr: Vec::new(),
        };
        let nz = w.pole("name").tekst();
        b.nazwa = if nz.is_empty() {
            si.pole("name").tekst().to_string()
        } else {
            nz.to_string()
        };
        let ma_n = pn.len() == n * 3;
        for i in 0..n {
            let mut mm = *m;
            if skora {
                mm = [0.0; 16];
                for q in 0..4 {
                    let (j, wa) = (js[i * 4 + q] as usize, wg[i * 4 + q]);
                    if wa != 0.0 {
                        if j >= kosci.len() {
                            return zly!("model jest uszkodzony: zła kość", "the model is damaged: a bad bone");
                        }
                        for z in 0..16 {
                            mm[z] += kosci[j][z] * wa;
                        }
                    }
                }
            }
            let q = punkt(&mm, &[pp[i * 3], pp[i * 3 + 1], pp[i * 3 + 2]]);
            let q = [q[0] as f32, q[1] as f32, q[2] as f32];
            if !q[0].is_finite() || !q[1].is_finite() || !q[2].is_finite() {
                return zly!(
                    "model jest uszkodzony: punkt o nieskończonym położeniu",
                    "the model is damaged: a point at an infinite position"
                );
            }
            b.poz.push(q);
            if ma_n {
                b.norm.push(normalna(&mm, &[pn[i * 3], pn[i * 3 + 1], pn[i * 3 + 2]]));
            }
        }
        if pu.len() == n * 2 {
            for i in 0..n {
                b.uv.push([pu[i * 2] as f32, 1.0 - pu[i * 2 + 1] as f32]);
            }
        }
        let ind: Vec<u32> = match c.pole("indices").idx() {
            _ if sp.is_some() => sp
                .iter()
                .flat_map(|s| s.0.faces().iter().flatten().map(|p| p.0))
                .collect(),
            Some(a) => f.akcesor(a, 1)?.iter().map(|x| *x as u32).collect(),
            None => (0..n as u32).collect(),
        };
        for x in ind.iter() {
            if *x as usize >= n {
                return zly!(
                    "model jest uszkodzony: trójkąt wskazuje na nieistniejący punkt",
                    "the model is damaged: a triangle points to a missing vertex"
                );
            }
        }
        if tryb == 4 && !ind.len().is_multiple_of(3) {
            return zly!(
                "model jest uszkodzony: niepełny trójkąt",
                "the model is damaged: an incomplete triangle"
            );
        }
        if tryb == 4 && ind.len() / 3 > f.limit.saturating_sub(*razem_tr) {
            return zly!(
                "model jest za duży: ma za dużo trójkątów",
                "the model is too large: it has too many triangles"
            );
        }
        let odwroc = !skora && wyznacznik3(m) < 0.0;
        let mut i = 0;
        while i + 2 < ind.len() {
            let mut t = match tryb {
                4 => [ind[i], ind[i + 1], ind[i + 2]],
                5 if i % 2 == 1 => [ind[i + 1], ind[i], ind[i + 2]],
                5 => [ind[i], ind[i + 1], ind[i + 2]],
                _ => [ind[0], ind[i + 1], ind[i + 2]],
            };
            if odwroc {
                t = [t[0], t[2], t[1]];
            }
            // w pasach i wachlarzach zdarzają się trójkąty bez pola: łączniki
            if tryb == 4 || (t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) {
                if *razem_tr >= f.limit {
                    return zly!(
                        "model jest za duży: ma za dużo trójkątów",
                        "the model is too large: it has too many triangles"
                    );
                }
                *razem_tr += 1;
                b.tr.push(t);
            }
            i += if tryb == 4 { 3 } else { 1 };
        }
        o.push(b);
    }
    Ok(())
}

pub(crate) fn stl(v: &[Bryla]) -> Wynik<Vec<u8>> {
    let ile: usize = v.iter().map(|b| b.tr.len()).sum();
    if ile as u64 > 0xFFFF_FFFF {
        return zly!("za dużo trójkątów na STL", "too many triangles for STL");
    }
    let mut o = Vec::with_capacity(84 + ile * 50);
    o.extend_from_slice(b"Jarvo STL");
    o.resize(80, b' ');
    o.extend_from_slice(&(ile as u32).to_le_bytes());
    for b in v.iter() {
        for t in b.tr.iter() {
            let (p, q, r) = (b.poz[t[0] as usize], b.poz[t[1] as usize], b.poz[t[2] as usize]);
            let bok = |k: [f32; 3]| -> [f64; 3] { std::array::from_fn(|i| f64::from(k[i]) - f64::from(p[i])) };
            let (a, c) = (bok(q), bok(r));
            let n = [
                a[1] * c[2] - a[2] * c[1],
                a[2] * c[0] - a[0] * c[2],
                a[0] * c[1] - a[1] * c[0],
            ];
            let d = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = n.map(|x| if d > 0.0 { (x / d) as f32 } else { 0.0 });
            for x in [n, p, q, r].iter().flatten() {
                o.extend_from_slice(&x.to_le_bytes());
            }
            o.extend_from_slice(&[0, 0]);
        }
    }
    Ok(o)
}

/// STL czytany od nowa: ta sama liczba trójkątów i te same punkty.
pub(crate) fn sprawdz_stl(v: &[Bryla], o: &[u8]) -> Wynik<()> {
    let ile: usize = v.iter().map(|b| b.tr.len()).sum();
    if ile == 0 || o.len() != 84 + ile * 50 || le32(o, 80) as usize != ile {
        return zly!(
            "kontrola: STL ma złą liczbę trójkątów",
            "check: the STL has the wrong number of triangles"
        );
    }
    let mut p = 84;
    for b in v.iter() {
        for t in b.tr.iter() {
            let punkty = t.iter().flat_map(|k| b.poz[*k as usize]);
            if !punkty.enumerate().all(|(i, x)| le32(o, p + 12 + i * 4) == x.to_bits()) {
                return zly!(
                    "kontrola: STL ma inne punkty niż model",
                    "check: the STL has different points than the model"
                );
            }
            p += 50;
        }
    }
    Ok(())
}

pub(crate) fn obj(v: &[Bryla]) -> String {
    let mut o = String::from("# Jarvo OBJ\n");
    let (mut bp, mut bu, mut bn) = (1u64, 1u64, 1u64);
    let mut nr = 0;
    for b in v.iter() {
        nr += 1;
        if b.tr.is_empty() {
            continue;
        }
        let n: String = b
            .nazwa
            .chars()
            .map(|c| if c.is_whitespace() || c.is_control() { '_' } else { c })
            .collect();
        o.push_str("o ");
        if n.is_empty() {
            o.push_str("czesc_");
            o.push_str(&nr.to_string());
        } else {
            o.push_str(&n);
        }
        o.push('\n');
        for p in b.poz.iter() {
            let _ = writeln!(o, "v {} {} {}", p[0], p[1], p[2]);
        }
        for p in b.uv.iter() {
            let _ = writeln!(o, "vt {} {}", p[0], p[1]);
        }
        for p in b.norm.iter() {
            let _ = writeln!(o, "vn {} {} {}", p[0], p[1], p[2]);
        }
        for t in b.tr.iter() {
            o.push('f');
            for k in t.iter() {
                let i = *k as u64;
                o.push(' ');
                o.push_str(&(bp + i).to_string());
                if !b.uv.is_empty() || !b.norm.is_empty() {
                    o.push('/');
                    if !b.uv.is_empty() {
                        o.push_str(&(bu + i).to_string());
                    }
                    if !b.norm.is_empty() {
                        o.push('/');
                        o.push_str(&(bn + i).to_string());
                    }
                }
            }
            o.push('\n');
        }
        bp += b.poz.len() as u64;
        bu += b.uv.len() as u64;
        bn += b.norm.len() as u64;
    }
    o
}

/// OBJ czytany od nowa: te same punkty i trójkąty, numery w zakresie.
pub(crate) fn sprawdz_obj(v: &[Bryla], o: &str) -> Wynik<()> {
    let mut pkt: Vec<[f32; 3]> = Vec::new();
    let mut scian = 0usize;
    let mut poz = Vec::new();
    let mut tr = 0usize;
    for b in v.iter() {
        if !b.tr.is_empty() {
            poz.extend_from_slice(&b.poz);
            tr += b.tr.len();
        }
    }
    for l in o.split('\n') {
        if let Some(r) = l.strip_prefix("v ") {
            let mut p = [0.0f32; 3];
            for (k, x) in r.split(' ').enumerate() {
                match x.parse::<f32>() {
                    Ok(f) if k < 3 => p[k] = f,
                    _ => {
                        return zly!(
                            "kontrola: OBJ ma nieczytelny punkt",
                            "check: the OBJ has an unreadable point"
                        );
                    }
                }
            }
            pkt.push(p);
        } else if let Some(r) = l.strip_prefix("f ") {
            scian += 1;
            for x in r.split(' ') {
                let n = x.split('/').next().unwrap_or("").parse::<usize>().unwrap_or(0);
                if n == 0 || n > pkt.len() {
                    return zly!(
                        "kontrola: OBJ wskazuje na nieistniejący punkt",
                        "check: the OBJ points to a missing vertex"
                    );
                }
            }
        }
    }
    if tr == 0 || scian != tr || pkt.len() != poz.len() {
        return zly!(
            "kontrola: OBJ ma inną liczbę trójkątów albo punktów",
            "check: the OBJ has a different number of triangles or points"
        );
    }
    for (a, b) in pkt.iter().zip(poz.iter()) {
        if a[0] != b[0] || a[1] != b[1] || a[2] != b[2] {
            return zly!(
                "kontrola: OBJ ma inne punkty niż model",
                "check: the OBJ has different points than the model"
            );
        }
    }
    Ok(())
}

pub(crate) fn zamien(d: &[u8], na: &str) -> Wynik<Vec<u8>> {
    let v = czytaj_glb(d)?;
    match na {
        "stl" => {
            let o = stl(&v)?;
            sprawdz_stl(&v, &o)?;
            Ok(o)
        }
        "obj" => {
            let o = obj(&v);
            sprawdz_obj(&v, &o)?;
            Ok(o.into_bytes())
        }
        _ => nie!("modelu GLB nie zamienię na {na}", "cannot convert a GLB model to {na}"),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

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
    fn powielone_wezly_ponad_limit_sceny_to_odmowa() {
        let wezly = vec![r#"{"mesh":0}"#; 1_001].join(",");
        let indeksy = (0..1_001).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let mut bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let idx_off = bin.len();
        for _ in 0..10_000 {
            for x in [0u16, 1, 2] {
                bin.extend(x.to_le_bytes());
            }
        }
        let js = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{indeksy}]}}],"nodes":[{wezly}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5123,"count":30000,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":{idx_off},"byteLength":60000}}],
            "buffers":[{{"byteLength":{}}}]}}"#,
            bin.len()
        );
        assert!(matches!(czytaj_glb(&glb_surowy(&js, bin)), Err(crate::Powod::Zly(_))));
    }

    #[test]
    fn limit_sceny_zalezy_od_wagi_pliku() {
        assert_eq!(limit_sceny(0), 5_000_000);
        assert_eq!(limit_sceny(1_000_000), 15_000_000);
        assert_eq!(limit_sceny(10_000_000), 60_000_000);
        let wezly = vec![r#"{"mesh":0}"#; 101].join(",");
        let indeksy = (0..101).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let mut bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let idx_off = bin.len();
        for _ in 0..100_000 {
            for x in [0u16, 1, 2] {
                bin.extend(x.to_le_bytes());
            }
        }
        let js = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{indeksy}]}}],"nodes":[{wezly}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5123,"count":300000,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":{idx_off},"byteLength":600000}}],
            "buffers":[{{"byteLength":{}}}]}}"#,
            bin.len()
        );
        let glb = glb_surowy(&js, bin);
        assert!(limit_sceny(glb.len()) > 10_100_000);
        assert!(czytaj_glb(&glb).is_ok());
    }

    #[test]
    fn punkty_i_meshopt_ponad_limit_odrzucane_przed_rozpakowaniem() {
        let draco_js = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},
                "extensions":{"KHR_draco_mesh_compression":{"bufferView":0,"attributes":{"POSITION":0}}}}]}],
            "accessors":[{"componentType":5126,"count":6000000,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":4}],"buffers":[{"byteLength":4}]}"#;
        let meshopt_pos_duzy = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":6000000,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":4,"extensions":{"EXT_meshopt_compression":{
                "buffer":0,"byteLength":4,"byteStride":12,"count":6000000,"mode":"ATTRIBUTES"}}}],
            "buffers":[{"byteLength":4}]}"#;
        let meshopt_ukryty_duzy = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":4,"extensions":{"EXT_meshopt_compression":{
                "buffer":0,"byteLength":4,"byteStride":12,"count":6000000,"mode":"ATTRIBUTES"}}}],
            "buffers":[{"byteLength":4}]}"#;
        for js in [draco_js, meshopt_pos_duzy, meshopt_ukryty_duzy] {
            let Err(crate::Powod::Zly(t)) = czytaj_glb(&glb_surowy(js, vec![0; 4])) else {
                panic!("miała być odmowa limitu punktów");
            };
            assert!(t.pl.contains("za dużo punktów"), "{t:?}");
        }
        let meshopt_ind = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
                {"bufferView":1,"componentType":5125,"count":18000000,"type":"SCALAR"}],
            "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteLength":4,
                "extensions":{"EXT_meshopt_compression":{
                    "buffer":0,"byteLength":4,"byteStride":4,"count":18000000,"mode":"TRIANGLES"}}}],
            "buffers":[{"byteLength":36}]}"#;
        let Err(crate::Powod::Zly(t)) = czytaj_glb(&glb_surowy(meshopt_ind, vec![0; 36])) else {
            panic!("miała być odmowa limitu trójkątów");
        };
        assert!(t.pl.contains("za dużo trójkątów"), "{t:?}");
    }
}
