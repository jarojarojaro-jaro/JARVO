#!/usr/bin/env python3
"""Cienki styk bibliotek Pillow, pillow-heif i pikepdf dla `jarvo skrypt konwertuj`.

Zadanie JSON na wejściu, jeden wiersz JSON na wyjściu. Trasy, nazwy wyników i komunikaty CLI są w programie.
Uruchamiany Pythonem venvu narzędzi (JARVO_TOOLS_PYTHON), a zdjęcia bez niego Pythonem Hermesa.
"""

from __future__ import annotations

import io
import json
import sys

PIL_NAZWY = {"jpg": "JPEG", "png": "PNG", "webp": "WEBP", "avif": "AVIF", "gif": "GIF", "tiff": "TIFF", "bmp": "BMP",
             "ico": "ICO", "tga": "TGA", "ppm": "PPM", "qoi": "QOI", "heic": "HEIF"}
ANIMOWANE = {"gif", "webp", "png"}
ICC = {"jpg", "png", "webp", "avif", "tiff", "heic"}
# obrazy w PDF, które pikepdf przelicza: 8 bitów, RGB albo szarość, bez maski i własnej tablicy Decode
PIKEPDF_FILTRY = {"/DCTDecode", "/FlateDecode", "/LZWDecode", "/RunLengthDecode"}


JEZYK = {"en": False}


def _dw(pl: str, en: str) -> str:
    """Komunikat w języku właściciela (zadanie niesie `en`)."""
    return en if JEZYK["en"] else pl


def _nowy_rozmiar(w: int, h: int, spec: list | None) -> tuple[int, int]:
    """Docelowe wymiary (bez powiększania, proporcje zachowane)."""
    if not spec or w <= 0 or h <= 0:
        return w, h
    if spec[0] == "dluzszy":
        k = spec[1] / max(w, h)
    elif spec[0] == "krotszy":
        k = spec[1] / min(w, h)
    elif spec[0] == "proc":
        k = spec[1] / 100
    else:
        k = min(spec[1] / w, spec[2] / h)
    k = min(1.0, k)
    return max(1, round(w * k)), max(1, round(h * k))


def _klatki(src: str, na: str, spec: list | None):
    import pillow_heif  # type: ignore[import-not-found]
    from PIL import Image, ImageOps, ImageSequence, UnidentifiedImageError
    pillow_heif.register_heif_opener()
    try:
        im = Image.open(src)
    except UnidentifiedImageError:
        raise ValueError(_dw("to nie jest obraz albo plik jest uszkodzony",
                             "this is not an image or the file is damaged")) from None
    anim = getattr(im, "is_animated", False) and na in ANIMOWANE
    czasy, klatki = [], []
    for f in [f.copy() for f in ImageSequence.Iterator(im)] if anim else [im]:
        czasy.append(f.info.get("duration", im.info.get("duration", 100)))
        f = ImageOps.exif_transpose(f) or f
        w, h = _nowy_rozmiar(f.width, f.height, spec)
        if (w, h) != f.size:
            if f.mode == "P":
                f = f.convert("RGBA")
            f = f.resize((w, h), Image.LANCZOS)
        klatki.append(f)
    return im, klatki, czasy, anim


def _tryb(f, na: str):
    from PIL import Image
    alfa = f.mode in ("RGBA", "LA", "PA") or (f.mode == "P" and "transparency" in f.info)
    if na in ("jpg", "bmp", "ppm", "pdf") or (na == "heic" and not alfa):
        if alfa:
            f = f.convert("RGBA")
            tlo = Image.new("RGB", f.size, (255, 255, 255))
            tlo.paste(f, mask=f.split()[-1])
            return tlo
        return f if f.mode in ("RGB", "L") and na != "heic" else f.convert("RGB")
    if na == "gif":
        return f
    if f.mode not in ("RGB", "RGBA", "L", "LA") or (na in ("qoi", "heic", "avif") and f.mode not in ("RGB", "RGBA")):
        return f.convert("RGBA" if alfa else "RGB")
    return f


def obraz(z: dict) -> dict:
    """{"zrodlo", "cel", "na", "rozmiar", "jakosc"}: zdjęcie w innym formacie (obrót z EXIF wykonany, bez metadanych)."""
    from PIL import Image
    na = z["na"]
    im, klatki, czasy, anim = _klatki(z["zrodlo"], na, z["rozmiar"])
    klatki = [_tryb(f, na) for f in klatki]
    kw: dict = {}
    icc = im.info.get("icc_profile")
    if icc and na in ICC:
        kw["icc_profile"] = icc
    if na == "jpg":
        kw.update(quality=z["jakosc"], optimize=True, progressive=True)
    elif na in ("webp", "avif", "heic"):
        kw.update(quality=z["jakosc"])
        if na == "heic":   # pillow_heif sam przepisałby EXIF i XMP źródła (z GPS)
            kw.update(exif=None, xmp=None, metadata=[])
    elif na == "png":
        kw.update(optimize=True)
    elif na == "tiff":
        kw.update(compression="tiff_lzw")
    elif na == "ico":
        f = klatki[0].convert("RGBA")
        bok = max(f.size)
        kwadrat = Image.new("RGBA", (bok, bok), (0, 0, 0, 0))   # ikona jest kwadratowa: dopełnienie przezroczystym
        kwadrat.paste(f, ((bok - f.width) // 2, (bok - f.height) // 2))
        klatki = [kwadrat]
        kw.update(sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256) if s <= bok] or [(bok, bok)])
    if anim and len(klatki) > 1:
        kw.update(save_all=True, append_images=klatki[1:], duration=czasy, loop=im.info.get("loop", 0))
        if na == "gif":
            kw.update(disposal=2)
    klatki[0].save(z["cel"], PIL_NAZWY[na], **kw)
    return {}


def pdf_z_obrazow(z: dict) -> dict:
    """{"zrodla": [...], "cel", "rozmiar", "dpi"}: zdjęcia jako strony jednego PDF."""
    strony = [_tryb(_klatki(s, "pdf", z["rozmiar"])[1][0], "pdf") for s in z["zrodla"]]
    strony[0].save(z["cel"], "PDF", save_all=True, append_images=strony[1:], resolution=float(z["dpi"]))
    return {}


def mniejszy_pdf(z: dict) -> dict:
    """{"zrodlo", "cel", "jakosc"}: obrazy większe niż strona w dpi jakości zmniejszone i zapisane jako JPEG, gdy wychodzi
    mniej bajtów. Tekst, wektory i układ bez zmian."""
    import pikepdf  # type: ignore[import-not-found]
    from PIL import Image
    q = z["jakosc"]
    dpi = 72 if q <= 40 else 150 if q <= 80 else 300   # jak /screen, /ebook i /printer Ghostscriptu
    zmienione, widziane = 0, set()
    try:
        pdf = pikepdf.open(z["zrodlo"])
    except pikepdf.PasswordError:
        return {"blad": _dw("PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie i spróbuj jeszcze raz.",
                            "The PDF is password-protected: remove the protection and try again.")}
    with pdf:
        for strona in pdf.pages:
            x0, y0, x1, y1 = (float(v) for v in strona.mediabox)
            maks_w, maks_h = abs(x1 - x0) / 72 * dpi, abs(y1 - y0) / 72 * dpi
            for _, ob in strona.get_images().items():
                if ob.objgen in widziane or ob.objgen == (0, 0):
                    continue
                widziane.add(ob.objgen)
                filtry = ob.get("/Filter")
                filtry = [str(f) for f in (filtry if isinstance(filtry, pikepdf.Array) else [filtry])] if filtry else []
                if (ob.get("/BitsPerComponent") != 8 or ob.get("/ImageMask") or "/SMask" in ob
                        or "/Mask" in ob or "/Decode" in ob or not set(filtry) <= PIKEPDF_FILTRY):
                    continue
                try:
                    pil = pikepdf.PdfImage(ob).as_pil_image()
                except Exception:  # noqa: BLE001  (nietypowa przestrzeń barw albo dane: obraz zostaje jak był)
                    continue
                if pil.mode not in ("RGB", "L"):
                    continue
                k = min(1.0, maks_w / pil.width, maks_h / pil.height)
                if k < 1.0:
                    pil = pil.resize((max(1, round(pil.width * k)), max(1, round(pil.height * k))), Image.LANCZOS)
                bufor = io.BytesIO()
                pil.save(bufor, "JPEG", quality=q, optimize=True)
                if bufor.tell() >= len(ob.read_raw_bytes()):
                    continue
                ob.write(bufor.getvalue(), filter=pikepdf.Name.DCTDecode)
                ob.Width, ob.Height = pil.width, pil.height
                ob.ColorSpace = pikepdf.Name.DeviceRGB if pil.mode == "RGB" else pikepdf.Name.DeviceGray
                ob.BitsPerComponent = 8
                for klucz in ("/DecodeParms", "/Interpolate"):
                    if klucz in ob:
                        del ob[klucz]
                zmienione += 1
        pdf.save(z["cel"], compress_streams=True, recompress_flate=True,
                 object_stream_mode=pikepdf.ObjectStreamMode.generate)
    return {"obrazy": zmienione}


ZADANIA = {"obraz": obraz, "pdf-z-obrazow": pdf_z_obrazow, "mniejszy-pdf": mniejszy_pdf}


def main() -> int:
    z = json.loads(sys.stdin.buffer.read())
    JEZYK["en"] = bool(z.get("en"))
    try:
        wynik = ZADANIA[z["zadanie"]](z)
    except Exception as e:  # noqa: BLE001  (program pokazuje opis zamiast śladu stosu)
        wynik = {"blad": str(e) or type(e).__name__}
    print(json.dumps(wynik))
    return 0


if __name__ == "__main__":
    sys.exit(main())
