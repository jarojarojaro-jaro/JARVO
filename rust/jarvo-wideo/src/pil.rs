//! Rysowanie zgodne z Pillow: tekst (FreeType + HarfBuzz) i zapis JPEG (libjpeg) przez `dlopen`.
//!
//! Pillow łączy w sobie FreeType z HarfBuzz (Raqm) i libjpeg-turbo; tu wołamy te same biblioteki
//! systemowe na Linuksie, więc bajty JPEG i piksele napisów są takie same jak w oryginale.
//! Gdy bibliotek nie ma (inne systemy albo brak pakietu), funkcje zwracają `None` i wołający
//! używa dotychczasowej drogi przez `ffmpeg`; maskę napisu na innych systemach robi `ffmpeg` od razu tutaj.

use std::path::Path;

use crate::krytyka::{RgbImage, TekstRys};

#[cfg(not(target_os = "linux"))]
pub(crate) fn dostepny() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn wymiary_tekstu(_tekst: &str, _rozmiar: i64, _gruby: bool) -> Option<(i64, i64, i64, i64)> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn dlugosc_tekstu(_tekst: &str, _rozmiar: i64, _gruby: bool) -> Option<f64> {
    None
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn rysuj_tekst(_obraz: &mut RgbImage, _t: &TekstRys) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn maska_tekstu(
    tekst: &str,
    rozmiar: i64,
    gruby: bool,
    x: f64,
    y: f64,
) -> Option<(Vec<u8>, i64, i64, i64, i64)> {
    let (maska, w, h) = maska_ffmpeg(tekst, rozmiar, gruby)?;
    Some((maska, w, h, x.round() as i64, y.round() as i64))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn bbox_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
    maska_ffmpeg(tekst, rozmiar, gruby).map(|(_, w, h)| (0, 0, w, h))
}

/// Maska napisu przez `ffmpeg drawtext`, przycięta do liter: (piksele 0–255, szerokość, wysokość).
#[cfg(any(test, not(target_os = "linux")))]
fn maska_ffmpeg(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(Vec<u8>, i64, i64)> {
    use crate::wideo_lib;

    let (w, h) = (rozmiar as usize * (tekst.chars().count() + 2), rozmiar as usize * 3);
    let tmp = wideo_lib::katalog_roboczy("jarvo-napis-").ok()?;
    let plik = tmp.join("t.txt");
    let wynik = (|| {
        std::fs::write(&plik, tekst).ok()?;
        let filtr = format!(
            "format=rgb24,drawtext=fontfile={}:textfile={}:expansion=none:fontsize={rozmiar}:fontcolor=white:x={rozmiar}:y={rozmiar}",
            wideo_lib::sciezka_filtra(&crate::util::czcionka_plik(gruby)?).ok()?,
            wideo_lib::sciezka_filtra(&plik).ok()?,
        );
        std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=black:s={w}x{h}"))
            .args([
                "-vf",
                &filtr,
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-",
            ])
            .output()
            .ok()
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    let rgb = wynik.filter(|o| o.status.success())?.stdout;
    let jasnosc = |x: usize, y: usize| rgb.get((y * w + x) * 3).copied().unwrap_or(0);
    let kolumny: Vec<usize> = (0..w).filter(|&x| (0..h).any(|y| jasnosc(x, y) > 0)).collect();
    let wiersze: Vec<usize> = (0..h).filter(|&y| (0..w).any(|x| jasnosc(x, y) > 0)).collect();
    let (x0, x1) = (*kolumny.first()?, *kolumny.last()? + 1);
    let (y0, y1) = (*wiersze.first()?, *wiersze.last()? + 1);
    let maska = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| jasnosc(x, y))
        .collect();
    Some((maska, (x1 - x0) as i64, (y1 - y0) as i64))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn zapisz_jpeg(_obraz: &RgbImage, _dest: &Path, _jakosc: i64) -> Option<std::io::Result<()>> {
    None
}

#[cfg(target_os = "linux")]
mod natywne {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_ushort, c_void};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use crate::krytyka::{RgbImage, TekstRys};

    // ---------------------------------------------------------------- dlopen

    fn cstr(nazwa: &str) -> Vec<u8> {
        let mut v = nazwa.as_bytes().to_vec();
        v.push(0);
        v
    }

    fn otworz(nazwy: &[&str]) -> Option<*mut c_void> {
        for nazwa in nazwy {
            let c = cstr(nazwa);
            // SAFETY: `c` jest zakończone zerem; uchwyt biblioteki zostaje otwarty do końca procesu.
            let h = unsafe { libc::dlopen(c.as_ptr().cast::<c_char>(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if !h.is_null() {
                return Some(h);
            }
        }
        None
    }

    /// # Safety
    /// `uchwyt` musi pochodzić z `otworz`, a `T` musi być typem wskaźnika funkcji o tym samym rozmiarze.
    unsafe fn symbol<T: Copy>(uchwyt: *mut c_void, nazwa: &str) -> Option<T> {
        let c = cstr(nazwa);
        // SAFETY: `c` jest zakończone zerem, `uchwyt` jest otwartą biblioteką.
        let p = unsafe { libc::dlsym(uchwyt, c.as_ptr().cast::<c_char>()) };
        if p.is_null() {
            return None;
        }
        // SAFETY: wskaźnik z dlsym ma ten sam rozmiar co wskaźnik funkcji `T`.
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
    }

    // ---------------------------------------------------------------- FreeType

    #[repr(C)]
    #[allow(dead_code)]
    struct FtVector {
        x: c_long,
        y: c_long,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtGeneric {
        data: *mut c_void,
        finalizer: *mut c_void,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtBbox {
        x_min: c_long,
        y_min: c_long,
        x_max: c_long,
        y_max: c_long,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtGlyphMetrics {
        width: c_long,
        height: c_long,
        hori_bearing_x: c_long,
        hori_bearing_y: c_long,
        hori_advance: c_long,
        vert_bearing_x: c_long,
        vert_bearing_y: c_long,
        vert_advance: c_long,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtBitmap {
        rows: c_uint,
        width: c_uint,
        pitch: c_int,
        buffer: *mut c_void,
        num_grays: c_ushort,
        pixel_mode: u8,
        palette_mode: u8,
        palette: *mut c_void,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtGlyphSlot {
        library: *mut c_void,
        face: *mut c_void,
        next: *mut c_void,
        glyph_index: c_uint,
        generic: FtGeneric,
        metrics: FtGlyphMetrics,
        linear_hori_advance: c_long,
        linear_vert_advance: c_long,
        advance: FtVector,
        format: c_uint,
        bitmap: FtBitmap,
        bitmap_left: c_int,
        bitmap_top: c_int,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct FtFace {
        num_faces: c_long,
        face_index: c_long,
        face_flags: c_long,
        style_flags: c_long,
        num_glyphs: c_long,
        family_name: *const c_char,
        style_name: *const c_char,
        num_fixed_sizes: c_int,
        available_sizes: *mut c_void,
        num_charmaps: c_int,
        charmaps: *mut c_void,
        generic: FtGeneric,
        bbox: FtBbox,
        units_per_em: c_ushort,
        ascender: i16,
        descender: i16,
        height: i16,
        max_advance_width: i16,
        max_advance_height: i16,
        underline_position: i16,
        underline_thickness: i16,
        glyph: *mut FtGlyphSlot,
    }

    #[derive(Clone, Copy)]
    struct FtLib {
        init: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
        new_memory_face: unsafe extern "C" fn(*mut c_void, *const u8, c_long, c_long, *mut *mut c_void) -> c_int,
        set_char_size: unsafe extern "C" fn(*mut c_void, c_long, c_long, c_uint, c_uint) -> c_int,
        load_glyph: unsafe extern "C" fn(*mut c_void, c_uint, i32) -> c_int,
        render_glyph: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    }

    impl FtLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libfreetype.so.6", "libfreetype.so"])?;
            Some(FtLib {
                // SAFETY: symbole z biblioteki FreeType o znanych sygnaturach C.
                init: unsafe { symbol(h, "FT_Init_FreeType")? },
                // SAFETY: j.w.
                new_memory_face: unsafe { symbol(h, "FT_New_Memory_Face")? },
                // SAFETY: j.w.
                set_char_size: unsafe { symbol(h, "FT_Set_Char_Size")? },
                // SAFETY: j.w.
                load_glyph: unsafe { symbol(h, "FT_Load_Glyph")? },
                // SAFETY: j.w.
                render_glyph: unsafe { symbol(h, "FT_Render_Glyph")? },
            })
        }
    }

    // ---------------------------------------------------------------- HarfBuzz

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HbGlyphInfo {
        codepoint: u32,
        mask: u32,
        cluster: u32,
        var1: u32,
        var2: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HbGlyphPosition {
        x_advance: i32,
        y_advance: i32,
        x_offset: i32,
        y_offset: i32,
        var: u32,
    }

    #[derive(Clone, Copy)]
    struct HbLib {
        ft_font_create: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        buffer_create: unsafe extern "C" fn() -> *mut c_void,
        buffer_add_utf8: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_uint, c_int),
        buffer_guess: unsafe extern "C" fn(*mut c_void),
        shape: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, c_uint),
        get_infos: unsafe extern "C" fn(*mut c_void, *mut c_uint) -> *mut HbGlyphInfo,
        get_positions: unsafe extern "C" fn(*mut c_void, *mut c_uint) -> *mut HbGlyphPosition,
        buffer_destroy: unsafe extern "C" fn(*mut c_void),
    }

    impl HbLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libharfbuzz.so.0", "libharfbuzz.so"])?;
            Some(HbLib {
                // SAFETY: symbole z biblioteki HarfBuzz o znanych sygnaturach C.
                ft_font_create: unsafe { symbol(h, "hb_ft_font_create_referenced")? },
                // SAFETY: j.w.
                buffer_create: unsafe { symbol(h, "hb_buffer_create")? },
                // SAFETY: j.w.
                buffer_add_utf8: unsafe { symbol(h, "hb_buffer_add_utf8")? },
                // SAFETY: j.w.
                buffer_guess: unsafe { symbol(h, "hb_buffer_guess_segment_properties")? },
                // SAFETY: j.w.
                shape: unsafe { symbol(h, "hb_shape")? },
                // SAFETY: j.w.
                get_infos: unsafe { symbol(h, "hb_buffer_get_glyph_infos")? },
                // SAFETY: j.w.
                get_positions: unsafe { symbol(h, "hb_buffer_get_glyph_positions")? },
                // SAFETY: j.w.
                buffer_destroy: unsafe { symbol(h, "hb_buffer_destroy")? },
            })
        }
    }

    // ---------------------------------------------------------------- libjpeg

    static JPEG_BLAD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

    unsafe extern "C" fn blad_jpeg(cinfo: *mut c_void) {
        if cinfo.is_null() {
            return;
        }
        // SAFETY: pierwsze pole `jpeg_common_struct` to wskaźnik na `jpeg_error_mgr`; `msg_code`
        // leży za pięcioma wskaźnikami funkcji (offset 40).
        let err = unsafe { *cinfo.cast::<*const u8>() };
        if !err.is_null() {
            // SAFETY: `err` wskazuje na strukturę błędu libjpeg.
            let kod = unsafe { *err.add(40).cast::<c_int>() };
            JPEG_BLAD.store(kod, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[derive(Clone, Copy)]
    struct JpegLib {
        std_error: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        create_compress: unsafe extern "C" fn(*mut c_void, c_int, usize),
        destroy_compress: unsafe extern "C" fn(*mut c_void),
        mem_dest: unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_ulong),
        set_defaults: unsafe extern "C" fn(*mut c_void),
        set_quality: unsafe extern "C" fn(*mut c_void, c_int, c_int),
        start_compress: unsafe extern "C" fn(*mut c_void, c_int),
        write_scanlines: unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint) -> c_uint,
        finish_compress: unsafe extern "C" fn(*mut c_void),
        wersja: c_int,
        rozmiar: usize,
    }

    impl JpegLib {
        fn wczytaj() -> Option<Self> {
            let (h, wersja, rozmiar) = match otworz(&["libjpeg.so.62"]) {
                Some(h) => (h, 62, 520usize),
                None => (otworz(&["libjpeg.so.8"])?, 80, 584usize),
            };
            Some(JpegLib {
                // SAFETY: symbole z biblioteki libjpeg o znanych sygnaturach C.
                std_error: unsafe { symbol(h, "jpeg_std_error")? },
                // SAFETY: j.w.
                create_compress: unsafe { symbol(h, "jpeg_CreateCompress")? },
                // SAFETY: j.w.
                destroy_compress: unsafe { symbol(h, "jpeg_destroy_compress")? },
                // SAFETY: j.w.
                mem_dest: unsafe { symbol(h, "jpeg_mem_dest")? },
                // SAFETY: j.w.
                set_defaults: unsafe { symbol(h, "jpeg_set_defaults")? },
                // SAFETY: j.w.
                set_quality: unsafe { symbol(h, "jpeg_set_quality")? },
                // SAFETY: j.w.
                start_compress: unsafe { symbol(h, "jpeg_start_compress")? },
                // SAFETY: j.w.
                write_scanlines: unsafe { symbol(h, "jpeg_write_scanlines")? },
                // SAFETY: j.w.
                finish_compress: unsafe { symbol(h, "jpeg_finish_compress")? },
                wersja,
                rozmiar,
            })
        }

        fn koduj(&self, w: i32, h: i32, rgb: &[u8], jakosc: c_int) -> Option<Vec<u8>> {
            if w <= 0 || h <= 0 {
                return None;
            }
            let mut buf = [0u64; 96];
            let mut err = [0u64; 256];
            let p = buf.as_mut_ptr().cast::<u8>();
            let errp = err.as_mut_ptr().cast::<c_void>();
            // SAFETY: bufor `err` ma zapas na strukturę `jpeg_error_mgr`.
            unsafe { (self.std_error)(errp) };
            // SAFETY: pierwsze pole `jpeg_error_mgr` to wskaźnik `error_exit`; podmieniamy na zbierający kod.
            unsafe { *(errp.cast::<*mut c_void>()) = blad_jpeg as *const () as *mut c_void };
            // SAFETY: pierwsze pole `jpeg_compress_struct` to wskaźnik na błąd.
            unsafe { *(p.cast::<*mut c_void>()) = errp };
            JPEG_BLAD.store(0, std::sync::atomic::Ordering::SeqCst);
            // SAFETY: `buf` jest zerowane i ma zapas na strukturę `jpeg_compress_struct`.
            unsafe { (self.create_compress)(p.cast::<c_void>(), self.wersja, self.rozmiar) };
            if JPEG_BLAD.load(std::sync::atomic::Ordering::SeqCst) != 0 {
                return None;
            }
            // SAFETY: przesunięcia pól `image_width`, `image_height`, `input_components`, `in_color_space`
            // są wspólne dla ABI 62 i 80 (sprawdzone na libjpeg.so.62 i libjpeg.so.8).
            unsafe {
                *(p.add(0x30).cast::<u32>()) = w as u32;
                *(p.add(0x34).cast::<u32>()) = h as u32;
                *(p.add(0x38).cast::<i32>()) = 3;
                *(p.add(0x3c).cast::<i32>()) = 2;
            }
            // SAFETY: poprawnie zainicjowana struktura libjpeg.
            unsafe { (self.set_defaults)(p.cast::<c_void>()) };
            // SAFETY: j.w.
            unsafe { (self.set_quality)(p.cast::<c_void>(), jakosc, 1) };
            let mut outptr: *mut c_void = ptr::null_mut();
            let mut outsize: c_ulong = 0;
            // SAFETY: j.w.
            unsafe { (self.mem_dest)(p.cast::<c_void>(), &mut outptr, &mut outsize) };
            // SAFETY: j.w.
            unsafe { (self.start_compress)(p.cast::<c_void>(), 1) };
            let mut ptrs: Vec<*const u8> = Vec::with_capacity(h as usize);
            for y in 0..h as usize {
                ptrs.push(rgb.as_ptr().wrapping_add(y * w as usize * 3));
            }
            // SAFETY: `rgb` ma co najmniej `h * w * 3` bajtów; wskaźniki wierszy są poprawne.
            unsafe {
                (self.write_scanlines)(p.cast::<c_void>(), ptrs.as_mut_ptr().cast::<c_void>(), h as c_uint);
            }
            // SAFETY: j.w.
            unsafe { (self.finish_compress)(p.cast::<c_void>()) };
            let dane = if outptr.is_null() || outsize == 0 {
                None
            } else {
                // SAFETY: libjpeg zwrócił bufor o długości `outsize`.
                Some(unsafe { std::slice::from_raw_parts(outptr.cast::<u8>(), outsize as usize) }.to_vec())
            };
            if !outptr.is_null() {
                // SAFETY: bufor przydzielony przez `malloc` wewnątrz libjpeg.
                unsafe { libc::free(outptr) };
            }
            // SAFETY: struktura została zainicjowana przez `create_compress`.
            unsafe { (self.destroy_compress)(p.cast::<c_void>()) };
            dane
        }
    }

    // ---------------------------------------------------------------- biblioteki

    struct Biblioteki {
        ft: FtLib,
        hb: HbLib,
        jpeg: JpegLib,
    }

    thread_local! {
        static BIBLIOTEKI: RefCell<Option<Option<Biblioteki>>> = const { RefCell::new(None) };
        static FONTY: RefCell<HashMap<(PathBuf, i64), Font>> = RefCell::new(HashMap::new());
    }

    fn z_bibliotekami<R>(f: impl FnOnce(&mut Biblioteki) -> R) -> Option<R> {
        BIBLIOTEKI.with(|komorka| {
            if komorka.borrow().is_none() {
                let b = FtLib::wczytaj().and_then(|ft| {
                    let hb = HbLib::wczytaj()?;
                    let jpeg = JpegLib::wczytaj()?;
                    Some(Biblioteki { ft, hb, jpeg })
                });
                *komorka.borrow_mut() = Some(b);
            }
            let mut w = komorka.borrow_mut();
            w.as_mut().and_then(|opt| opt.as_mut().map(f))
        })
    }

    // ---------------------------------------------------------------- czcionka i tekst

    #[derive(Clone)]
    struct Glyph {
        left: i64,
        top: i64,
        w: i64,
        rows: i64,
        data: Vec<u8>,
    }

    struct Font {
        _dane: Vec<u8>,
        ft: FtLib,
        hb: HbLib,
        _lib: *mut c_void,
        face: *mut c_void,
        hbfont: *mut c_void,
        ascent: i64,
        glify: HashMap<u32, Glyph>,
    }

    impl Font {
        fn nowy(ft: FtLib, hb: HbLib, path: &Path, rozmiar: i64) -> Option<Self> {
            let dane = fs::read(path).ok()?;
            let mut lib: *mut c_void = ptr::null_mut();
            // SAFETY: wskaźnik na wskaźnik biblioteki FreeType.
            if unsafe { (ft.init)(&mut lib) } != 0 || lib.is_null() {
                return None;
            }
            let mut face: *mut c_void = ptr::null_mut();
            // SAFETY: dane czcionki i wskaźnik na wskaźnik twarzy są poprawne.
            let kod = unsafe { (ft.new_memory_face)(lib, dane.as_ptr(), dane.len() as c_long, 0, &mut face) };
            if kod != 0 || face.is_null() {
                return None;
            }
            // SAFETY: `face` jest poprawną twarzą FreeType; rozmiar w 26.6 punktach.
            if unsafe { (ft.set_char_size)(face, 0, (rozmiar * 64) as c_long, 72, 72) } != 0 {
                return None;
            }
            // SAFETY: `face` wskazuje na `FT_Face`; układ pól zgodny z nagłówkiem FreeType.
            let face_ref = unsafe { &*(face as *const FtFace) };
            let upem = f64::from(face_ref.units_per_em).max(1.0);
            let ascent = (f64::from(face_ref.ascender) * rozmiar as f64 / upem).ceil() as i64;
            // SAFETY: `face` jest poprawną twarzą FreeType.
            let hbfont = unsafe { (hb.ft_font_create)(face) };
            if hbfont.is_null() {
                return None;
            }
            Some(Font {
                _dane: dane,
                ft,
                hb,
                _lib: lib,
                face,
                hbfont,
                ascent,
                glify: HashMap::new(),
            })
        }

        fn uksztaltuj(&self, tekst: &str) -> Vec<(u32, i32, i32, i32, i32)> {
            // SAFETY: wywołania HarfBuzz na poprawnym buforze i kroju.
            unsafe {
                let buf = (self.hb.buffer_create)();
                if buf.is_null() {
                    return Vec::new();
                }
                (self.hb.buffer_add_utf8)(
                    buf,
                    tekst.as_ptr().cast::<c_char>(),
                    tekst.len() as c_int,
                    0,
                    tekst.len() as c_int,
                );
                (self.hb.buffer_guess)(buf);
                (self.hb.shape)(self.hbfont, buf, ptr::null_mut(), 0);
                let mut n: c_uint = 0;
                let infos = (self.hb.get_infos)(buf, &mut n);
                let pos = (self.hb.get_positions)(buf, &mut n);
                let mut out = Vec::with_capacity(n as usize);
                if !infos.is_null() && !pos.is_null() {
                    for i in 0..n as usize {
                        let info = *infos.add(i);
                        let p = *pos.add(i);
                        out.push((info.codepoint, p.x_advance, p.y_advance, p.x_offset, p.y_offset));
                    }
                }
                (self.hb.buffer_destroy)(buf);
                out
            }
        }

        fn glif(&mut self, idx: u32) -> Option<&Glyph> {
            if !self.glify.contains_key(&idx) {
                // SAFETY: `face` jest poprawną twarzą FreeType.
                let ok = unsafe { (self.ft.load_glyph)(self.face, idx, 0) };
                if ok != 0 {
                    return None;
                }
                // SAFETY: `face` wskazuje na `FT_Face` z wypełnionym `glyph`.
                let slot_ptr = unsafe { (*(self.face as *const FtFace)).glyph };
                if slot_ptr.is_null() {
                    return None;
                }
                // SAFETY: `FT_Render_Glyph` przyjmuje `FT_GlyphSlot`, nie `FT_Face`.
                if unsafe { (self.ft.render_glyph)(slot_ptr.cast::<c_void>(), 0) } != 0 {
                    return None;
                }
                // SAFETY: `slot_ptr` wskazuje na `FT_GlyphSlot` twarzy.
                let slot = unsafe { &*slot_ptr };
                let bm = &slot.bitmap;
                let rows = bm.rows as i64;
                let width = bm.width as i64;
                let mut data = Vec::new();
                if rows > 0 && width > 0 && !bm.buffer.is_null() {
                    let pitch = bm.pitch.unsigned_abs() as usize;
                    data.resize((rows * width) as usize, 0);
                    for y in 0..rows as usize {
                        // SAFETY: bufor bitmapt ma `rows` wierszy po `pitch` bajtów.
                        let src = unsafe {
                            std::slice::from_raw_parts(bm.buffer.cast::<u8>().add(y * pitch), width as usize)
                        };
                        data[y * width as usize..(y + 1) * width as usize].copy_from_slice(src);
                    }
                }
                self.glify.insert(
                    idx,
                    Glyph {
                        left: i64::from(slot.bitmap_left),
                        top: i64::from(slot.bitmap_top),
                        w: width,
                        rows,
                        data,
                    },
                );
            }
            self.glify.get(&idx)
        }

        /// (off_x, off_y, szerokość, wysokość) maski bez ułamkowego startu.
        fn wymiary(&mut self, tekst: &str) -> Option<(i64, i64, i64, i64)> {
            let u = self.uklad(tekst)?;
            Some((u.off_x, u.off_y, u.w0, u.h0))
        }

        fn uklad(&mut self, tekst: &str) -> Option<Uklad> {
            let gls = self.uksztaltuj(tekst);
            let mut items: Vec<Element> = Vec::with_capacity(gls.len());
            let mut x: i64 = 0;
            let mut y: i64 = 0;
            let mut min_x: i64 = 0;
            let mut max_x: i64 = 0;
            let mut max_top: i64 = 0;
            let mut min_bot: i64 = 0;
            for (idx, xa, ya, xo, yo) in gls {
                let (left, top, w, rows) = {
                    let g = self.glif(idx)?;
                    (g.left, g.top, g.w, g.rows)
                };
                let rp = round_26_6(x + i64::from(xo));
                let rpy = round_26_6(y + i64::from(yo));
                min_x = min_x.min(rp + left);
                max_x = max_x.max(rp + left + w);
                max_top = max_top.max(rpy + top);
                min_bot = min_bot.min(rpy + top - rows);
                items.push(Element { idx, x, y, xo, yo });
                x += i64::from(xa);
                y += i64::from(ya);
            }
            let total = round_26_6(x);
            max_x = max_x.max(total);
            let off_x = min_x;
            let off_y = self.ascent - max_top;
            let w0 = max_x - min_x;
            let h0 = max_top - min_bot;
            Some(Uklad {
                items,
                x_end: x,
                off_x,
                off_y,
                w0,
                h0,
                max_top,
            })
        }
    }

    fn round_26_6(v: i64) -> i64 {
        (v + 32).div_euclid(64)
    }

    struct Element {
        idx: u32,
        x: i64,
        y: i64,
        xo: i32,
        yo: i32,
    }

    struct Uklad {
        items: Vec<Element>,
        x_end: i64,
        off_x: i64,
        off_y: i64,
        w0: i64,
        h0: i64,
        max_top: i64,
    }

    fn z_fontem<R>(rozmiar: i64, gruby: bool, f: impl FnOnce(&mut Font, &mut Biblioteki) -> Option<R>) -> Option<R> {
        let path = crate::util::czcionka_plik(gruby)?;
        z_bibliotekami(|b| {
            let mut mapa = FONTY.with(|m| m.borrow_mut().remove(&(path.clone(), rozmiar)));
            let mut font = match mapa.take() {
                Some(f) => f,
                None => Font::nowy(b.ft, b.hb, &path, rozmiar)?,
            };
            let wynik = f(&mut font, b);
            FONTY.with(|m| {
                m.borrow_mut().insert((path.clone(), rozmiar), font);
            });
            wynik
        })
        .flatten()
    }

    pub(super) fn wymiary_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
        z_fontem(rozmiar, gruby, |font, _| font.wymiary(tekst))
    }

    pub(super) fn dlugosc_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<f64> {
        z_fontem(rozmiar, gruby, |font, _| {
            font.uklad(tekst).map(|u| u.x_end as f64 / 64.0)
        })
    }

    pub(super) fn maska_tekstu(
        tekst: &str,
        rozmiar: i64,
        gruby: bool,
        x: f64,
        y: f64,
    ) -> Option<(Vec<u8>, i64, i64, i64, i64)> {
        if tekst.is_empty() {
            return Some((Vec::new(), 0, 0, 0, 0));
        }
        // Pillow przekazuje ułamki startu do C jako float (`(ff)`) i liczy origin w 26.6 z `round`.
        let fx = f64::from(x.fract() as f32);
        let fy = f64::from(y.fract() as f32);
        let xi = x.trunc() as i64;
        let yi = y.trunc() as i64;
        z_fontem(rozmiar, gruby, |font, _| {
            let u = font.uklad(tekst)?;
            let w = u.w0 + fx.ceil() as i64;
            let h = u.h0 + fy.ceil() as i64;
            let x0 = xi + u.off_x;
            let y0 = yi + u.off_y;
            if w <= 0 || h <= 0 {
                return Some((Vec::new(), w, h, x0, y0));
            }
            let x_org = ((-(u.off_x as f64) + fx) * 64.0).round() as i64;
            let y_org = ((-(u.max_top as f64) - fy) * 64.0).round() as i64;
            let mut mask = vec![0u8; (w * h) as usize];
            for el in &u.items {
                let Some(g) = font.glif(el.idx) else {
                    continue;
                };
                let px = round_26_6(x_org + el.x + i64::from(el.xo));
                let py = round_26_6(y_org + el.y + i64::from(el.yo));
                let xx = px + g.left;
                let yy = -(py + g.top);
                if g.w <= 0 || g.rows <= 0 || g.data.is_empty() {
                    continue;
                }
                let gw = g.w as usize;
                for (row, wiersz) in g.data.chunks_exact(gw).take(g.rows as usize).enumerate() {
                    let ty = yy + row as i64;
                    if ty < 0 || ty >= h {
                        continue;
                    }
                    for (col, &v) in wiersz.iter().enumerate() {
                        if v == 0 {
                            continue;
                        }
                        let tx = xx + col as i64;
                        if tx < 0 || tx >= w {
                            continue;
                        }
                        let idx = (ty * w + tx) as usize;
                        let old = u32::from(mask[idx]);
                        mask[idx] = (old + (u32::from(v) * (255 - old) + 127) / 255) as u8;
                    }
                }
            }
            Some((mask, w, h, x0, y0))
        })
    }

    pub(super) fn bbox_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
        let (ox, oy, w0, h0) = z_fontem(rozmiar, gruby, |font, _| font.wymiary(tekst))?;
        Some((ox, oy, ox + w0, oy + h0))
    }

    pub(super) fn rysuj_tekst(obraz: &mut RgbImage, t: &TekstRys) -> bool {
        if t.tekst.is_empty() {
            return true;
        }
        let Some((mask, w, h, x0, y0)) = maska_tekstu(&t.tekst, t.rozmiar, t.gruby, t.x, t.y) else {
            return false;
        };
        if w <= 0 || h <= 0 || mask.is_empty() {
            return true;
        }
        let kolor = t.kolor;
        for row in 0..h {
            let dy = y0 + row;
            if dy < 0 || dy >= obraz.h as i64 {
                continue;
            }
            for col in 0..w {
                let dx = x0 + col;
                if dx < 0 || dx >= obraz.w as i64 {
                    continue;
                }
                let v = u32::from(mask[(row * w + col) as usize]);
                if v == 0 {
                    continue;
                }
                let di = ((dy as usize) * obraz.w + dx as usize) * 3;
                for (k, &ink) in kolor.iter().enumerate() {
                    let old = u32::from(obraz.data[di + k]);
                    obraz.data[di + k] = ((v * u32::from(ink) + (255 - v) * old + 127) / 255) as u8;
                }
            }
        }
        true
    }

    // ---------------------------------------------------------------- JPEG

    pub(super) fn zapisz_jpeg(obraz: &RgbImage, dest: &Path, jakosc: i64) -> Option<std::io::Result<()>> {
        let dane = z_bibliotekami(|b| {
            b.jpeg
                .koduj(obraz.w as i32, obraz.h as i32, &obraz.data, jakosc as c_int)
        })
        .flatten()?;
        Some(fs::write(dest, dane))
    }

    pub(super) fn dostepny() -> bool {
        z_bibliotekami(|_| ()).is_some()
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn dostepny() -> bool {
    natywne::dostepny()
}

#[cfg(target_os = "linux")]
pub(crate) fn wymiary_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
    natywne::wymiary_tekstu(tekst, rozmiar, gruby)
}

#[cfg(target_os = "linux")]
pub(crate) fn dlugosc_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<f64> {
    natywne::dlugosc_tekstu(tekst, rozmiar, gruby)
}

#[cfg(target_os = "linux")]
pub(crate) fn rysuj_tekst(obraz: &mut RgbImage, t: &TekstRys) -> bool {
    natywne::rysuj_tekst(obraz, t)
}

#[cfg(target_os = "linux")]
pub(crate) fn zapisz_jpeg(obraz: &RgbImage, dest: &Path, jakosc: i64) -> Option<std::io::Result<()>> {
    natywne::zapisz_jpeg(obraz, dest, jakosc)
}

#[cfg(target_os = "linux")]
pub(crate) fn maska_tekstu(
    tekst: &str,
    rozmiar: i64,
    gruby: bool,
    x: f64,
    y: f64,
) -> Option<(Vec<u8>, i64, i64, i64, i64)> {
    natywne::maska_tekstu(tekst, rozmiar, gruby, x, y)
}

#[cfg(target_os = "linux")]
pub(crate) fn bbox_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
    natywne::bbox_tekstu(tekst, rozmiar, gruby)
}

#[cfg(all(test, target_os = "linux"))]
mod testy {
    #[test]
    fn maska_ffmpeg_ma_wymiary_jak_natywna() {
        if crate::testowe::bez_ffmpeg() || !super::dostepny() {
            return;
        }
        let (_, w, h) = super::maska_ffmpeg("Żółć: a, b", 46, true).unwrap();
        let (l, t, r, b) = super::bbox_tekstu("Żółć: a, b", 46, true).unwrap();
        assert!(
            (w - (r - l)).abs() <= 6 && (h - (b - t)).abs() <= 6,
            "{w}x{h} zamiast {}x{}",
            r - l,
            b - t
        );
    }
}
