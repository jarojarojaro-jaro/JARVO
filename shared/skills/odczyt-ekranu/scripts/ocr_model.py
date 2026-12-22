#!/usr/bin/env python3
"""Cienki styk bibliotek OCR i PDF (Indra, OpenCV, NumPy, pypdfium2, onnxruntime) dla `jarvo skrypt ocr` i `konwertuj`.

Trzy proby przeniesienia tych bibliotek do Rusta sa w raporcie modele-1.md i `zespol notka 337`.
Tutaj nie ma logiki CLI, Tesseracta, wyszukiwania ani formatowania wynikow: tylko wywolania bibliotek
i wymiana JSON z programem. Uruchamiany przez JARVO_OCR_PYTHON.
"""

from __future__ import annotations

import json
import os
import re
import socket
import sys
from pathlib import Path

MAKS_STRON = 50
MAKS_PIKSELI = 100e6


class Blad(Exception):
    pass


def _wypisz(wartosc: dict) -> None:
    sys.stdout.write(json.dumps(wartosc, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def _opcje(argv: list[str]) -> dict[str, str]:
    wynik: dict[str, str] = {}
    i = 0
    while i < len(argv):
        if argv[i].startswith("--"):
            klucz = argv[i][2:]
            if i + 1 < len(argv) and not argv[i + 1].startswith("--"):
                wynik[klucz] = argv[i + 1]
                i += 2
            else:
                wynik[klucz] = "1"
                i += 1
        else:
            i += 1
    return wynik


def _zakres_stron(spec: str | None, ile: int) -> list[int]:
    if not spec:
        return list(range(min(ile, MAKS_STRON)))
    wynik: list[int] = []
    for kaw in spec.split(","):
        kaw = kaw.strip()
        m = re.fullmatch(r"(\d+)(?:-(\d*))?", kaw)
        if not m:
            raise Blad(f"--strony: nie rozumiem „{kaw}” (przykład: 1-3,5)")
        a = int(m.group(1))
        b = a if m.group(2) is None else (int(m.group(2)) if m.group(2) else ile)
        wynik += [i - 1 for i in range(a, min(b, ile) + 1) if i >= 1]
    return sorted(set(wynik))


def _odmow(*_a, **_k):
    raise PermissionError("OCR działa bez sieci (odczyt nie łączy się z internetem)")


def _zablokuj_siec() -> None:
    socket.socket.connect = _odmow          # type: ignore[method-assign]
    socket.socket.connect_ex = _odmow       # type: ignore[method-assign]
    socket.create_connection = _odmow       # type: ignore[assignment]
    socket.getaddrinfo = _odmow             # type: ignore[assignment]


def _bez_telemetrii() -> None:
    try:
        import onnxruntime  # type: ignore[import-not-found]
        onnxruntime.disable_telemetry_events()
    except Exception:  # noqa: BLE001
        pass


def _stan() -> dict:
    try:
        import indra_ocr  # type: ignore[import-not-found]
        indra = getattr(indra_ocr, "__version__", None)
        indra_ok = True
    except ImportError:
        indra = None
        indra_ok = False
    try:
        import pypdfium2  # type: ignore[import-not-found]
        pdfium = str(getattr(pypdfium2, "PYPDFIUM_INFO", ""))
        pdfium_ok = True
    except ImportError:
        pdfium = None
        pdfium_ok = False
    return {"indra": indra, "indra_ok": indra_ok, "pdfium": pdfium, "pdfium_ok": pdfium_ok,
            "python": sys.executable}


def _obrazy_pliku(plik: Path) -> list:
    import cv2  # type: ignore[import-not-found]
    import numpy as np  # type: ignore[import-not-found]
    dane = np.fromfile(str(plik), dtype=np.uint8)
    klatki: list = []
    if hasattr(cv2, "imdecodemulti"):
        ok, wiele = cv2.imdecodemulti(dane, cv2.IMREAD_GRAYSCALE)
        klatki = list(wiele) if ok and wiele else []
    if not klatki:
        jedna = cv2.imdecode(dane, cv2.IMREAD_GRAYSCALE)
        klatki = [jedna] if jedna is not None else []
    if not klatki:
        raise Blad(f"{plik.name}: to nie jest PDF ani obraz, który da się odczytać")
    return [np.ascontiguousarray(k) for k in klatki[:MAKS_STRON]]


def _strona_indry(conv, obraz):
    try:
        return conv.ocr(obraz)
    except Exception as e:  # noqa: BLE001
        return type("Strona", (), {"source": "error", "note": f"{type(e).__name__}: {e}", "lines": [],
                                   "markdown": "", "rotation": 0})()


def _czytaj_indra(opcje: dict[str, str]) -> dict:
    try:
        import indra_ocr  # type: ignore[import-not-found]
    except ImportError:
        raise Blad("brak Indry OCR (venv OCR z instalacji Jarva: JARVO_OCR_PYTHON); "
                   "lekka instalacja Jarva: doinstaluj `jarvo dodatki ocr`") from None
    modele = opcje.get("modele")
    if not modele or not (Path(modele) / "det.onnx").is_file() or not (Path(modele) / "rec.onnx").is_file():
        raise Blad("brak modeli Indry (INDRA_OCR_MODEL_DIR); lekka instalacja "
                   "Jarva: doinstaluj `jarvo dodatki ocr`")
    plik = opcje["plik"]
    pdf = opcje.get("pdf") == "1"
    strony = opcje.get("strony") or None
    dpi = float(opcje.get("dpi", "200"))
    watki = int(opcje.get("watki", "1"))
    wzory = opcje.get("wzory") == "1"
    _zablokuj_siec()
    _bez_telemetrii()
    conv = indra_ocr.load(modele, threads=watki, dpi=dpi, mode="auto", math=wzory)
    if pdf:
        if strony:
            import pypdfium2 as pdfium  # type: ignore[import-not-found]
            doc = pdfium.PdfDocument(str(plik))
            try:
                pary = [(i, conv.pdf_page(str(plik), doc, i)) for i in _zakres_stron(strony, len(doc))]
            finally:
                doc.close()
        else:
            pary = conv.convert(Path(plik), max_pages=MAKS_STRON)
    else:
        pary = [(i, _strona_indry(conv, obraz)) for i, obraz in enumerate(_obrazy_pliku(Path(plik)))]
    wynik = []
    for i, p in pary:
        if p.source == "error":
            raise Blad(f"strona {i + 1}: {p.note or 'błąd odczytu'}")
        linie = [
            {
                "box": [float(v) for v in ln.box],
                "tekst": ln.text,
                "pewnosc": None if ln.conf is None else float(ln.conf),
            }
            for ln in p.lines
        ]
        obrot = p.rotation
        if obrot is not None:
            obrot = int(obrot)
        wynik.append({"strona": i + 1, "zrodlo": p.source, "obrot": obrot, "linie": linie,
                      "markdown": p.markdown})
    return {"strony": wynik}


def _otworz_pdf(plik: Path):
    import pypdfium2 as pdfium  # type: ignore[import-not-found]
    try:
        return pdfium.PdfDocument(str(plik))
    except pdfium.PdfiumError as e:
        if "password" in str(e).lower():
            raise Blad("PDF jest zabezpieczony hasłem: zdejmij zabezpieczenie i spróbuj jeszcze raz") from None
        raise Blad(f"nie otworzę PDF {plik.name} (uszkodzony albo to nie PDF): {e}") from None


def _pdf(opcje: dict[str, str]) -> dict:
    """Liczba stron, tekst stron albo strony jako obrazy w katalogu (`--rodzaj info|tekst|obrazy`)."""
    doc = _otworz_pdf(Path(opcje["plik"]))
    try:
        numery = [int(n) for n in opcje.get("strony", "").split(",") if n]
        if opcje["rodzaj"] == "info":
            return {"liczba": len(doc)}
        if opcje["rodzaj"] == "tekst":
            return {"teksty": [doc[n - 1].get_textpage().get_text_bounded() for n in numery]}
        import cv2  # type: ignore[import-not-found]
        na, jakosc = opcje["na"], int(opcje["jakosc"])
        pliki = []
        for n in numery:
            strona = doc[n - 1]
            w, h = strona.get_size()
            skala = min(float(opcje["dpi"]) / 72.0, (MAKS_PIKSELI / max(w * h, 1.0)) ** 0.5)
            ok, dane = cv2.imencode(f".{na}", strona.render(scale=skala).to_numpy(),
                                    [cv2.IMWRITE_JPEG_QUALITY, jakosc] if na == "jpg" else [])
            if not ok:
                raise Blad(f"nie zapiszę strony {n} jako {na.upper()}")
            cel = Path(opcje["katalog"]) / f"s-{n:04}.{na}"
            cel.write_bytes(dane.tobytes())
            pliki.append([n, str(cel)])
            strona.close()
        return {"pliki": pliki}
    finally:
        doc.close()


def _pdf_strony(opcje: dict[str, str]) -> dict:
    try:
        import pypdfium2 as pdfium  # type: ignore[import-not-found]
    except ImportError:
        return {"brak": True}
    import numpy as np  # type: ignore[import-not-found]
    plik = Path(opcje["plik"])
    strony = opcje.get("strony") or None
    dpi = float(opcje.get("dpi", "200"))
    tmp = Path(opcje["tmp"])
    doc = _otworz_pdf(plik)
    out = []
    try:
        for i in _zakres_stron(strony, len(doc)):
            strona = doc[i]
            w, h = strona.get_size()
            skala = min(dpi / 72.0, (MAKS_PIKSELI / max(w * h, 1.0)) ** 0.5)
            tab = strona.render(scale=skala, grayscale=True).to_numpy()
            tab = np.ascontiguousarray(tab[..., 0] if tab.ndim == 3 else tab)
            h2, w2 = tab.shape[:2]
            pgm = b"P5\n%d %d\n255\n" % (w2, h2) + tab.tobytes()
            cel = tmp / f"strona-{i + 1}.pgm"
            cel.write_bytes(pgm)
            out.append([i + 1, str(cel)])
            strona.close()
    finally:
        doc.close()
    return {"strony": out}


def main() -> int:
    if len(sys.argv) < 2:
        _wypisz({"blad": "brak polecenia"})
        return 0
    polecenie = sys.argv[1]
    try:
        if polecenie == "stan":
            _wypisz(_stan())
        elif polecenie == "czytaj-indra":
            _wypisz(_czytaj_indra(_opcje(sys.argv[2:])))
        elif polecenie == "pdf":
            _wypisz(_pdf(_opcje(sys.argv[2:])))
        elif polecenie == "pdf-strony":
            _wypisz(_pdf_strony(_opcje(sys.argv[2:])))
        else:
            raise Blad(f"nieznane polecenie {polecenie}")
    except Exception as e:  # noqa: BLE001
        _wypisz({"blad": str(e)})
    return 0


if __name__ == "__main__":
    sys.exit(main())
