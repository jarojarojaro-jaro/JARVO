//! Zapis PNG bajtowo jak Pillow 13 (`Image.save` bez opcji): filtry 0/1/2/4 wybierane najmniejszą sumą
//! wartości bezwzględnych bajtów (znakowo), zlib poziom 6, chunk IHDR/IDAT/IEND.

use std::io::Write as _;
use std::path::Path;

use crate::bledy::BladSkryptu;
use crate::edytor;

fn chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + dane.len());
    out.extend_from_slice(&(dane.len() as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(dane);
    let mut do_crc = Vec::with_capacity(4 + dane.len());
    do_crc.extend_from_slice(typ);
    do_crc.extend_from_slice(dane);
    out.extend_from_slice(&edytor::crc32(&do_crc).to_be_bytes());
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    let pa = (p - a as i32).abs();
    let pb = (p - b as i32).abs();
    let pc = (p - c as i32).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Zapis PNG 8-bit RGB (`channels == 3`) albo RGBA (`channels == 4`) tak jak `PIL.Image.save(path)`.
pub fn zapisz_pil(path: &Path, w: usize, h: usize, channels: usize, dane: &[u8]) -> Result<(), BladSkryptu> {
    let bpp = channels;
    let stride = w * bpp;
    let mut surowe = Vec::with_capacity(h * (stride + 1));
    let mut poprzedni = vec![0u8; stride];
    let mut biezacy = vec![0u8; stride];
    for y in 0..h {
        let start = y * stride;
        if start + stride > dane.len() {
            break;
        }
        biezacy.copy_from_slice(&dane[start..start + stride]);
        let mut najlepszy: Option<(u64, u8, Vec<u8>)> = None;
        for ft in [0u8, 1, 2, 4] {
            let mut out = vec![0u8; stride];
            let mut suma = 0u64;
            for i in 0..stride {
                let x = biezacy[i];
                let a = if i >= bpp { biezacy[i - bpp] } else { 0 };
                let b = poprzedni[i];
                let c = if i >= bpp { poprzedni[i - bpp] } else { 0 };
                let v = match ft {
                    0 => x,
                    1 => x.wrapping_sub(a),
                    2 => x.wrapping_sub(b),
                    _ => x.wrapping_sub(paeth(a, b, c)),
                };
                out[i] = v;
                let vb = u64::from(v);
                suma += if vb < 128 { vb } else { 256 - vb };
            }
            if najlepszy.as_ref().is_none_or(|(s, _, _)| suma < *s) {
                najlepszy = Some((suma, ft, out));
            }
        }
        let (_, ft, out) = najlepszy.unwrap();
        surowe.push(ft);
        surowe.extend_from_slice(&out);
        std::mem::swap(&mut poprzedni, &mut biezacy);
    }
    let idat = match kompresuj_zlib(&surowe) {
        Some(v) => v,
        None => {
            let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
            enc.write_all(&surowe)
                .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
            enc.finish()
                .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?
        }
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.push(8);
    ihdr.push(match channels {
        1 => 0,
        3 => 2,
        _ => 6,
    });
    ihdr.extend_from_slice(&[0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&chunk(b"IDAT", &idat));
    png.extend_from_slice(&chunk(b"IEND", b""));
    std::fs::write(path, png).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, path)))
}

/// Układ `z_stream` z zlib (LP64): deflateInit2_ sprawdza rozmiar struktury.
#[cfg(target_os = "linux")]
#[repr(C)]
struct ZStream {
    next_in: *mut u8,
    avail_in: u32,
    total_in: std::ffi::c_ulong,
    next_out: *mut u8,
    avail_out: u32,
    total_out: std::ffi::c_ulong,
    msg: *const std::ffi::c_char,
    state: *mut std::ffi::c_void,
    zalloc: *mut std::ffi::c_void,
    zfree: *mut std::ffi::c_void,
    opaque: *mut std::ffi::c_void,
    data_type: std::ffi::c_int,
    adler: std::ffi::c_ulong,
    reserved: std::ffi::c_ulong,
}

/// Kompresja zlib poziom 6, strategia `Z_FILTERED` — dokładnie tak jak Pillow (`PngEncode.c`).
#[cfg(target_os = "linux")]
fn kompresuj_zlib(dane: &[u8]) -> Option<Vec<u8>> {
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    use std::sync::LazyLock;

    struct Libz {
        version: unsafe extern "C" fn() -> *const c_char,
        bound: unsafe extern "C" fn(c_ulong) -> c_ulong,
        init: unsafe extern "C" fn(*mut ZStream, c_int, c_int, c_int, c_int, c_int, *const c_char, c_int) -> c_int,
        deflate: unsafe extern "C" fn(*mut ZStream, c_int) -> c_int,
        end: unsafe extern "C" fn(*mut ZStream) -> c_int,
    }
    static LIB: LazyLock<Option<Libz>> = LazyLock::new(|| {
        // SAFETY: `dlopen` z poprawnym literałem C i flagami; uchwyt zostaje otwarty do końca procesu.
        let h = unsafe { libc::dlopen(c"libz.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if h.is_null() {
            return None;
        }
        // SAFETY: `h` to otwarty uchwyt libz, a nazwy symboli są poprawne.
        let wersja = unsafe { libc::dlsym(h, c"zlibVersion".as_ptr()) };
        // SAFETY: jak wyżej.
        let b = unsafe { libc::dlsym(h, c"compressBound".as_ptr()) };
        // SAFETY: jak wyżej.
        let i = unsafe { libc::dlsym(h, c"deflateInit2_".as_ptr()) };
        // SAFETY: jak wyżej.
        let d = unsafe { libc::dlsym(h, c"deflate".as_ptr()) };
        // SAFETY: jak wyżej.
        let e = unsafe { libc::dlsym(h, c"deflateEnd".as_ptr()) };
        if wersja.is_null() || b.is_null() || i.is_null() || d.is_null() || e.is_null() {
            return None;
        }
        Some(Libz {
            // SAFETY: `dlsym` zwrócił wskaźnik do `zlibVersion` z libz o tej sygnaturze.
            version: unsafe {
                std::mem::transmute_copy::<*mut c_void, unsafe extern "C" fn() -> *const c_char>(&wersja)
            },
            // SAFETY: `dlsym` zwrócił wskaźnik do `compressBound` z libz o tej sygnaturze.
            bound: unsafe { std::mem::transmute_copy::<*mut c_void, unsafe extern "C" fn(c_ulong) -> c_ulong>(&b) },
            // SAFETY: `dlsym` zwrócił wskaźnik do `deflateInit2_` z libz o tej sygnaturze.
            init: unsafe {
                std::mem::transmute_copy::<
                    *mut c_void,
                    unsafe extern "C" fn(
                        *mut ZStream,
                        c_int,
                        c_int,
                        c_int,
                        c_int,
                        c_int,
                        *const c_char,
                        c_int,
                    ) -> c_int,
                >(&i)
            },
            // SAFETY: `dlsym` zwrócił wskaźnik do `deflate` z libz o tej sygnaturze.
            deflate: unsafe {
                std::mem::transmute_copy::<*mut c_void, unsafe extern "C" fn(*mut ZStream, c_int) -> c_int>(&d)
            },
            // SAFETY: `dlsym` zwrócił wskaźnik do `deflateEnd` z libz o tej sygnaturze.
            end: unsafe { std::mem::transmute_copy::<*mut c_void, unsafe extern "C" fn(*mut ZStream) -> c_int>(&e) },
        })
    });
    let lib = LIB.as_ref()?;
    if dane.len() > u32::MAX as usize {
        return None;
    }
    // SAFETY: `lib` to załadowane symbole libz; `compressBound` tylko liczy rozmiar bufora.
    let cap = unsafe { (lib.bound)(dane.len() as c_ulong) } as usize + 64;
    let mut out = vec![0u8; cap];
    // SAFETY: zera to poprawne `z_stream`; zlib wypełnia pola w `deflateInit2_`.
    let mut zs: ZStream = unsafe { std::mem::zeroed() };
    // SAFETY: `lib` to załadowane symbole libz; argumenty zgodne z deflateInit2_ (poziom 6, Z_DEFLATED, okno 15,
    // memLevel 8, strategia Z_FILTERED = 1, wersja i rozmiar struktury).
    let rc = unsafe {
        (lib.init)(
            &mut zs,
            6,
            8,
            15,
            8,
            1,
            (lib.version)(),
            std::mem::size_of::<ZStream>() as c_int,
        )
    };
    if rc != 0 {
        return None;
    }
    zs.next_in = dane.as_ptr() as *mut u8;
    zs.avail_in = dane.len() as u32;
    zs.next_out = out.as_mut_ptr();
    zs.avail_out = cap as u32;
    // SAFETY: bufor wejściowy i wyjściowy są poprawne i wystarczająco duże (compressBound + 64).
    let rc = unsafe { (lib.deflate)(&mut zs, 4) }; // Z_FINISH
    let total = zs.total_out as usize;
    // SAFETY: `zs` zainicjalizowany przez `deflateInit2_`.
    unsafe {
        (lib.end)(&mut zs);
    }
    if rc != 1 {
        return None;
    }
    out.truncate(total.min(cap));
    Some(out)
}

#[cfg(not(target_os = "linux"))]
fn kompresuj_zlib(_dane: &[u8]) -> Option<Vec<u8>> {
    None
}

/// Odczyt PNG 8-bit (L, LA, RGB, RGBA, paleta) bez przeplotu; zwraca (szerokość, wysokość, kanały, dane).
pub fn czytaj_png(path: &Path) -> Result<(usize, usize, usize, Vec<u8>), BladSkryptu> {
    let blad = |s: &str| BladSkryptu::SystemExit(format!("nie mogę odczytać PNG {}: {s}", path.display()));
    let dane = std::fs::read(path).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, path)))?;
    if dane.len() < 8 || &dane[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(blad("to nie PNG"));
    }
    let mut poz = 8usize;
    let mut w = 0usize;
    let mut h = 0usize;
    let mut bit = 0u8;
    let mut typ_kolor = 0u8;
    let mut idat: Vec<u8> = Vec::new();
    let mut paleta: Vec<[u8; 3]> = Vec::new();
    let mut alfa_pal: Vec<u8> = Vec::new();
    let mut alfa = Vec::new();
    while poz + 8 <= dane.len() {
        let len = u32::from_be_bytes(dane[poz..poz + 4].try_into().unwrap()) as usize;
        let typ = &dane[poz + 4..poz + 8];
        let start = poz + 8;
        let koniec = start + len;
        if koniec + 4 > dane.len() {
            return Err(blad("ucięty chunk"));
        }
        let cialo = &dane[start..koniec];
        match typ {
            b"IHDR" if cialo.len() >= 13 => {
                w = u32::from_be_bytes(cialo[0..4].try_into().unwrap()) as usize;
                h = u32::from_be_bytes(cialo[4..8].try_into().unwrap()) as usize;
                bit = cialo[8];
                typ_kolor = cialo[9];
                if cialo[12] != 0 {
                    return Err(blad("przeplot PNG nie jest obsługiwany"));
                }
            }
            b"PLTE" => {
                paleta = cialo.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect();
            }
            b"tRNS" => {
                alfa = cialo.to_vec();
            }
            b"IDAT" => idat.extend_from_slice(cialo),
            b"IEND" => break,
            _ => {}
        }
        poz = koniec + 4;
    }
    if w == 0 || h == 0 || bit != 8 {
        return Err(blad("obsługuję tylko 8-bitowe PNG"));
    }
    let (kan_png, wyj_kanaly): (usize, usize) = match typ_kolor {
        0 => (1, 1),
        2 => (3, 3),
        4 => (2, 4),
        6 => (4, 4),
        3 => (1, 4),
        _ => return Err(blad("nieznany typ koloru PNG")),
    };
    if typ_kolor == 3 {
        alfa_pal = alfa.clone();
    }
    let mut dec = flate2::read::ZlibDecoder::new(idat.as_slice());
    let mut surowe = Vec::new();
    std::io::Read::read_to_end(&mut dec, &mut surowe)
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))?;
    let stride = w * kan_png;
    if surowe.len() < h * (stride + 1) {
        return Err(blad("za mało danych"));
    }
    let bpp = kan_png;
    let mut out = vec![0u8; w * h * wyj_kanaly];
    let mut poprzedni = vec![0u8; stride];
    let mut biezacy = vec![0u8; stride];
    for y in 0..h {
        let ft = surowe[y * (stride + 1)];
        let wiersz = &surowe[y * (stride + 1) + 1..y * (stride + 1) + 1 + stride];
        for i in 0..stride {
            let x = wiersz[i];
            let a = if i >= bpp { biezacy[i - bpp] } else { 0 };
            let b = poprzedni[i];
            let c = if i >= bpp { poprzedni[i - bpp] } else { 0 };
            biezacy[i] = match ft {
                0 => x,
                1 => x.wrapping_add(a),
                2 => x.wrapping_add(b),
                3 => x.wrapping_add(((u16::from(a) + u16::from(b)) / 2) as u8),
                4 => x.wrapping_add(paeth(a, b, c)),
                _ => return Err(blad("nieznany filtr PNG")),
            };
        }
        for x in 0..w {
            let px = &biezacy[x * kan_png..x * kan_png + kan_png];
            let cel = &mut out[(y * w + x) * wyj_kanaly..(y * w + x + 1) * wyj_kanaly];
            match typ_kolor {
                0 => cel[0] = px[0],
                2 => cel.copy_from_slice(&px[..3]),
                4 => {
                    cel[0] = px[0];
                    cel[1] = px[0];
                    cel[2] = px[0];
                    cel[3] = px[1];
                }
                6 => cel.copy_from_slice(&px[..4]),
                3 => {
                    let idx = px[0] as usize;
                    let rgb = paleta.get(idx).copied().unwrap_or([0, 0, 0]);
                    cel[0] = rgb[0];
                    cel[1] = rgb[1];
                    cel[2] = rgb[2];
                    cel[3] = alfa_pal.get(idx).copied().unwrap_or(255);
                }
                _ => {}
            }
        }
        std::mem::swap(&mut poprzedni, &mut biezacy);
    }
    Ok((w, h, wyj_kanaly, out))
}
