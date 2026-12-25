"""Parser wzmianek @uchwyt w przeglądarce (hq/web/src/12-wzmianki.js) wystawia jedną nazwę. Wspólne wektory
z tests/data/wzmianki.json sprawdzają hq_wzmianki.rs i tests/js/hq_front.test.cjs."""
import re
from pathlib import Path


REPO = Path(__file__).resolve().parents[1]
JS = REPO / "hq" / "web" / "src" / "12-wzmianki.js"


def test_js_ma_jedna_nazwe_na_poziomie_pakietu():
    """Pliki hq/web/src/*.js dzielą jedno IIFE: parser wystawia tylko `Wzmianki`."""
    tekst = JS.read_text(encoding="utf-8")
    nazwy = re.findall(r"^(?:const|let|var|function|class)\s+([A-Za-z_$][\w$]*)", tekst, re.M)
    assert nazwy == ["Wzmianki"]
    inne = [p for p in (REPO / "hq" / "web" / "src").glob("*.js") if p != JS]
    assert not any(re.search(r"^(?:const|let|var|function|class)\s+Wzmianki\b", p.read_text(encoding="utf-8"), re.M)
                   for p in inne)
