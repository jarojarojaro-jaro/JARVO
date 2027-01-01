"""Próba 10 z natywnie_media.py, w interpreterze z instalacji, bez dostępu do notatek użytkownika."""
from __future__ import annotations

import hashlib
import io
import json
import sys
import sysconfig
import tempfile
import urllib.request
from pathlib import Path


def znaczenie(model: Path, katalog: Path) -> list[str]:
    import wektory
    import wiedza
    e5 = wektory.ModelE5(model)
    osadzacz = wektory.OsadzanieLokalne(e5, e5.id, e5.wymiar)
    teksty = ["Nocny pociąg do Warszawy odjeżdża z peronu trzeciego.",
              "A veterinarian treats sick dogs and cats at the animal hospital.",
              "Rogaliki z ciasta drożdżowego pieczemy w temperaturze 180 stopni."]
    sk = wiedza.Skarbiec(katalog / "knowledge", katalog / "state")
    sk.root.mkdir()
    for i, tekst in enumerate(teksty):
        sk.zapisz_plik(f"pojecia/n{i}", wiedza.sklej({"typ": "fakt", "status": "aktualna"}, f"# N{i}\n\n{tekst}\n"))
    ix = wiedza.Indeks(sk)
    try:
        ix.odswiez()
        stan = ix.odswiez_wektory(osadzacz)
        if stan["przerwane"] or stan["wektorow"] != len(teksty):
            raise RuntimeError(f"Niepełny indeks: {stan}")
        trafienia = []
        for i, pytanie in enumerate(("Where does the train depart from?", "Gdzie leczą chore zwierzęta?")):
            wyniki = ix.szukaj(pytanie, wektory=osadzacz, silnik="wektory", limit=1)
            if ix.silnik != "wektory" or not wyniki or wyniki[0]["sciezka"] != f"pojecia/n{i}":
                raise RuntimeError(f"Pytanie {i}: brak właściwej odpowiedzi z wektorów ({ix.silnik})")
            trafienia.append(wyniki[0]["sciezka"])
        return trafienia
    finally:
        ix.zamknij()


def kolor_skory() -> dict:
    import numpy as np
    from PIL import Image
    import kolor
    # Zdjęcie NASA w domenie publicznej, plik testowy scikit-image.
    url = "https://raw.githubusercontent.com/scikit-image/scikit-image/v0.24.0/skimage/data/astronaut.png"
    with urllib.request.urlopen(url, timeout=30) as r:
        dane = r.read(1 << 20)
    if hashlib.sha256(dane).hexdigest() != "88431cd9653ccd539741b555fb0a46b61558b301d4110412b5bc28b5e3ea6cb5":
        raise RuntimeError("Niepoprawna suma zdjęcia próbnego NASA")
    with Image.open(io.BytesIO(dane)) as img:
        obraz = np.asarray(img, dtype=np.float32) / 255
    klatki = [obraz, np.zeros_like(obraz)]
    ramki, uwaga = kolor.twarze_z_uwaga(klatki)
    if uwaga or not ramki or not ramki[0] or ramki[1]:
        raise RuntimeError(uwaga or "Detektor nie odróżnił portretu od pustej klatki")
    if not any(x1 < 0.44 < x2 and y1 < 0.24 < y2 for x1, y1, x2, y2 in ramki[0]):
        raise RuntimeError("Wykryty obszar nie obejmuje twarzy na zdjęciu NASA")
    pomiar = kolor.pomiar(klatki, ramki)["skora"]
    if not pomiar or not 0 < pomiar["jasnosc"] < 1:
        raise RuntimeError("Brak pomiaru skóry w wyniku koloru")
    return pomiar


if __name__ == "__main__":
    app, skrypty, model, kat = map(Path, sys.argv[1:])
    sys.path[:0] = [str(app / "wiedza"), str(skrypty)]
    with tempfile.TemporaryDirectory(dir=kat) as tmp:
        print(json.dumps({"python": sysconfig.get_platform(),
                          "wektory": znaczenie(model, Path(tmp)), "skora": kolor_skory()}))
