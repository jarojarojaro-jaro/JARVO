"""Rekwizyty sceny 16-bit: PNG z katalogu rekwizyty/ (1:1, przezroczystość 0 albo 255) → atlas w hq/web/src/37-budynek-rekwizyty.js.

Nowy rekwizyt: plik PNG w siatce postaci (1 piksel = 1 piksel Jarva), nazwa pliku = nazwa w kodzie (`B.rekw("nazwa", x, dół)`).
Uruchomienie: python3 hq/web/postac/rekwizyty.py (Pillow). Zmienia w pliku tylko wiersze `const BUD_REKWIZYTY` i
`const BUD_KROJ` (krój markera z katalogu kroj/).
"""
import base64
import io
import json
import re
from pathlib import Path

from PIL import Image

K = Path(__file__).parent
CEL = K.parent / "src/37-budynek-rekwizyty.js"
SZER = 512

if __name__ == "__main__":
    rys = {p.stem: Image.open(p).convert("RGBA") for p in sorted((K / "rekwizyty").glob("*.png"))}
    for nazwa, im in rys.items():
        if set(im.getchannel("A").tobytes()) - {0, 255}:
            raise SystemExit(f"{nazwa}: przezroczystość musi być 0 albo 255")
    pola, x, y, rzad = {}, 0, 0, 0
    for nazwa, im in sorted(rys.items(), key=lambda e: (-e[1].height, e[0])):
        if x + im.width > SZER:
            x, y, rzad = 0, y + rzad, 0
        pola[nazwa] = [x, y, im.width, im.height]
        x, rzad = x + im.width, max(rzad, im.height)
    atlas = Image.new("RGBA", (SZER, y + rzad))
    for nazwa, (a, b, _, _) in pola.items():
        im = rys[nazwa]
        atlas.paste(im, (a, b), im)
    buf = io.BytesIO()
    atlas.save(buf, "WEBP", lossless=True, quality=100, method=6)
    wiersz = f'const BUD_REKWIZYTY = {{ obraz: "data:image/webp;base64,{base64.b64encode(buf.getvalue()).decode()}", pola: {json.dumps(pola, separators=(",", ":"))} }};'
    tekst, ile = re.subn(r"^const BUD_REKWIZYTY = .*;$", lambda _: wiersz, CEL.read_text(), flags=re.M)
    if ile != 1:
        raise SystemExit("brak wiersza const BUD_REKWIZYTY")
    kroj = base64.b64encode((K / "kroj/pixelify-sans-500.woff2").read_bytes()).decode()
    tekst = re.sub(r"^const BUD_KROJ = .*;$", lambda _: f'const BUD_KROJ = "data:font/woff2;base64,{kroj}";', tekst, flags=re.M)
    CEL.write_text(tekst)
    print(len(rys), "rekwizytów", atlas.size, len(buf.getvalue()), "bajtów")
