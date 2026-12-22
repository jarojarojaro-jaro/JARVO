"""Skrzynka linków Jarva: `profiles/jarvo/scripts/pobierz_link.py` (rozpoznanie linku, fxtwitter, yt-dlp, trafilatura,
transkrypcja, błędy po polsku) i narzędzie `pobierz_link` wtyczki `jarvo-wiedza` (`wiedza/plugin/linki.py`).
Bez sieci: HTTP, yt-dlp, trafilatura i skrypt transkrypcji to atrapy."""

from __future__ import annotations

import argparse
import io
import json
import shutil
import sys
import types
import urllib.error
from pathlib import Path

import pytest

import atrapy
from conftest import REPO, load_script

L = load_script("wiedza/plugin/linki.py", "jarvo_linki_test")
FIXTURE = REPO / "tests" / "data" / "fxtwitter-wpis.json"


def opcje(**kw) -> argparse.Namespace:
    return argparse.Namespace(**{"wideo": False, "transkrypcja": False, "max_mb": 60, "max_min": 30, **kw})


# ------------------------------------------------------------------------------------------------ rozpoznanie

# ------------------------------------------------------------------------------------------------ fxtwitter

# ------------------------------------------------------------------------------------------------ HTTP

class _Opener:
    def __init__(self, wyjatek=None, tresc=b"", typ="text/html"):
        self.wyjatek, self.tresc, self.typ = wyjatek, tresc, typ

    def open(self, req, timeout):
        if self.wyjatek:
            raise self.wyjatek
        return _Odpowiedz(self.tresc, self.typ, req.full_url)


class _Odpowiedz(io.BytesIO):
    def __init__(self, tresc, typ, url):
        super().__init__(tresc)
        self.headers, self._url = {"Content-Type": typ}, url

    def geturl(self):
        return self._url


# ------------------------------------------------------------------------------------------------ strony

# ------------------------------------------------------------------------------------------------ yt-dlp (atrapa)

YT_JSON = {"title": "Me at the zoo", "channel": "jawed", "duration": 19, "upload_date": "20050424",
           "description": "Opis " * 500, "view_count": 448, "like_count": 20, "tags": ["zoo"],
           "chapters": [{"start_time": 0, "title": "Intro"}], "subtitles": {"en": [], "de": []}}
ATRAPA_YTDLP = """import json, os, sys
a = sys.argv[1:]
open(os.environ["YTDLP_LOG"], "a", encoding="utf-8").write(json.dumps(a) + "\\n")
tryb = os.environ.get("YTDLP_TRYB", "")
if tryb == "bot":
    sys.stderr.write("ERROR: [youtube] x: Sign in to confirm you're not a bot\\n"); sys.exit(1)
if "-J" in a:
    print(open(os.environ["YTDLP_JSON"], encoding="utf-8").read()); sys.exit(0)
if tryb == "duzy":
    sys.exit(0)                                        # --max-filesize: yt-dlp pomija pobranie bez błędu
wzor = a[a.index("-o") + 1]
plik = wzor.replace("%(ext)s", "mp4")
open(plik, "wb").write(b"0" * 2_000_000)
print(plik)
"""


@pytest.fixture
def ytdlp(tmp_path, monkeypatch):
    b = tmp_path / "bin"
    atrapy.program(b, "yt-dlp", ATRAPA_YTDLP)
    log = tmp_path / "ytdlp.log"
    (tmp_path / "yt.json").write_text(json.dumps(YT_JSON), encoding="utf-8")
    monkeypatch.setenv("PATH", atrapy.sciezka(b))
    monkeypatch.setenv("YTDLP_LOG", str(log))
    monkeypatch.setenv("YTDLP_JSON", str(tmp_path / "yt.json"))
    monkeypatch.delenv("YTDLP_TRYB", raising=False)
    return lambda: [json.loads(l) for l in log.read_text(encoding="utf-8").splitlines()]


# ------------------------------------------------------------------------------------------------ narzędzie wtyczki

ATRAPA_SKRYPTU = """import json, sys
print(json.dumps({"linki": [{"url": u, "ok": True, "argv": sys.argv[1:]} for u in sys.argv[1:] if u.startswith("http")],
                  "uwaga": "dane"}, ensure_ascii=False, indent=2))
"""


def test_narzedzie_pobierz_link(tmp_path, monkeypatch):
    home = tmp_path / "dane" / "profiles" / "jarvo"
    (home / "scripts").mkdir(parents=True)
    (home / "scripts" / "pobierz_link.py").write_text(ATRAPA_SKRYPTU, encoding="utf-8")
    monkeypatch.delenv("JARVO_TOOLS_PYTHON", raising=False)
    wynik = L.obsluz({"linki": ["https://x.com/a/status/1"], "transkrypcja": True}, hermes_home=str(home))
    assert "\n" not in wynik                                                # zwięzły JSON do kontekstu modelu
    (link,) = json.loads(wynik)["linki"]
    katalog = str(tmp_path / "dane" / "jarvo" / "workspaces" / "jarvo" / "linki")
    assert link["argv"] == ["https://x.com/a/status/1", "-o", katalog, "--transkrypcja"]


def test_narzedzie_mowi_ze_link_juz_byl(tmp_path, monkeypatch):
    """12.11 ten sam wpis X po raz trzeci: teczka tematu pobocznego i notatka z tym adresem trafiają do wyniku jako
    `znane` (na początku, ze statusem teczki), niezależnie od parametrów linku i twitter.com/x.com."""
    home = tmp_path / "dane" / "profiles" / "jarvo"
    (home / "scripts").mkdir(parents=True)
    (home / "scripts" / "pobierz_link.py").write_text(ATRAPA_SKRYPTU, encoding="utf-8")
    monkeypatch.delenv("JARVO_TOOLS_PYTHON", raising=False)
    for zm in ("JARVO_MISSIONS_DIR", "JARVO_KNOWLEDGE_DIR"):
        monkeypatch.delenv(zm, raising=False)
    teczki = tmp_path / "dane" / "jarvo" / "missions" / "poboczne"
    teczki.mkdir(parents=True)
    (teczki / "2026-11-11-lidar.md").write_text("# Temat poboczny: LiDAR\n\n- **Status:** otwarty\n"
                                                "- **Link:** https://x.com/laanlabs/status/21202\n", encoding="utf-8")
    notatki = tmp_path / "dane" / "jarvo" / "knowledge" / "podmioty"
    notatki.mkdir(parents=True)
    (notatki / "tani lidar.md").write_text("---\nzrodlo: \"https://x.com/laanlabs/status/21202\"\n---\n# Tani LiDAR\n",
                                           encoding="utf-8")
    zrobione = tmp_path / "dane" / "jarvo" / "knowledge" / "skrzynka" / "zrobione"
    zrobione.mkdir(parents=True)
    (zrobione / "stary szkic.md").write_text("https://x.com/laanlabs/status/21202", encoding="utf-8")
    wynik = L.obsluz({"linki": ["https://twitter.com/laanlabs/status/21202?s=52"]}, hermes_home=str(home))
    assert wynik.startswith('{"znane":')
    (z,) = json.loads(wynik)["znane"]
    assert z["teczki"] == [{"plik": str(teczki / "2026-11-11-lidar.md"), "status": "otwarty"}]
    assert z["notatki"] == ["podmioty/tani lidar"] and "przypomnienia" in json.loads(wynik)["znane_uwaga"]
    nowy = json.loads(L.obsluz({"linki": ["https://x.com/inny/status/999"]}, hermes_home=str(home)))
    assert "znane" not in nowy and nowy["linki"][0]["url"] == "https://x.com/inny/status/999"


def test_narzedzie_walidacja_i_awarie(tmp_path, monkeypatch):
    assert "co najmniej jeden" in json.loads(L.obsluz({"linki": []}))["error"]
    assert "Najwyżej 5" in json.loads(L.obsluz({"linki": [f"https://e.pl/{i}" for i in range(6)]}))["error"]
    # Kopia instalacyjna bez zapasowego skryptu z checkoutu.
    plugin = tmp_path / "plugins" / "jarvo-wiedza"
    plugin.mkdir(parents=True)
    shutil.copyfile(REPO / "wiedza/plugin/linki.py", plugin / "linki.py")
    monkeypatch.delenv("JARVO_REPO", raising=False)
    monkeypatch.delenv("JARVO_TOOLS_PYTHON", raising=False)
    lokalny = load_script(str(plugin / "linki.py"), "jarvo_linki_bez_repo")
    assert "Brak skryptu" in json.loads(lokalny.obsluz({"linki": ["https://e.pl"]}, hermes_home=str(tmp_path)))["error"]
    zly = tmp_path / "scripts" / "pobierz_link.py"
    zly.parent.mkdir()
    zly.write_text("import sys; sys.stderr.write('Traceback: boom\\n'); sys.exit(3)", encoding="utf-8")
    assert "kod 3" in json.loads(lokalny.obsluz({"linki": ["https://e.pl"]}, hermes_home=str(tmp_path)))["error"]


