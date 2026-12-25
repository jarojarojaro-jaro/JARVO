"""Jarvo z gazetą (powitanie porannego briefu): wpisuje gazeta.png do hq/web/src/64-brief.js (`const JARVO_GAZETA`).
Uruchomienie po zmianie obrazu: python3 hq/web/postac/gazeta.py (Pillow)."""
import base64
import io
import re
from pathlib import Path

from PIL import Image

K = Path(__file__).parent
CEL = K.parent / "src/64-brief.js"

if __name__ == "__main__":
    im = Image.open(K / "gazeta.png").convert("RGBA")
    buf = io.BytesIO()
    im.save(buf, "WEBP", lossless=True, quality=100, method=6)
    wiersz = f'const JARVO_GAZETA = {{ w: {im.width}, h: {im.height}, obraz: "data:image/webp;base64,{base64.b64encode(buf.getvalue()).decode()}" }};'
    tekst, ile = re.subn(r"^const JARVO_GAZETA = .*;$", lambda _: wiersz, CEL.read_text(), flags=re.M)
    if ile != 1:
        raise SystemExit("brak wiersza const JARVO_GAZETA")
    CEL.write_text(tekst)
    print(im.size, len(buf.getvalue()), "bajtów")
