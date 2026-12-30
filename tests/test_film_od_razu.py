"""Film i dźwięk od razu (docs/HQ.md „Film, dźwięk i „Pobierz””): bilet na jeden plik zamiast klucza sesji, kawałki (Range),
lżejsza wersja oddanego filmu robiona w tle prawdziwym ffmpeg, zakresy w linku podglądu."""
from __future__ import annotations

import http.client
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path

import pytest

from conftest import load_script
from test_panel_siec import ADRES, NAZWA, PORT

L = load_script("hq/plugin/lekka.py", "jarvo_test_lekka")
B = load_script("hq/plugin/bilety.py", "jarvo_test_bilety")
ed = load_script("hq/plugin/edytor.py", "jarvo_test_lekka_edytor")
FF = pytest.mark.skipif(not (shutil.which("ffmpeg") and shutil.which("ffprobe")), reason="brak ffmpeg")


@pytest.fixture
def api(tmp_path, monkeypatch):
    pytest.importorskip("fastapi")
    for k, v in (("HERMES_HOME", str(tmp_path / "dane")), ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0")):
        monkeypatch.setenv(k, v)
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_film_api_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", api.HOME / "jarvo")
    (api.HOME / "jarvo" / "workspaces").mkdir(parents=True)
    zlecone = []
    monkeypatch.setattr(api.LEKKIE, "zlec", zlecone.append)
    monkeypatch.setattr(api.LEKKIE, "katalog", tmp_path / "filmy")
    api.zlecone = zlecone
    return api


@pytest.fixture
def panel(api):
    """Aplikacja jak dashboard: każda trasa /api chce klucza sesji, a bilety stoją przed tą kontrolą."""
    from fastapi import FastAPI
    from fastapi.testclient import TestClient
    from starlette.responses import JSONResponse
    app = FastAPI()

    @app.middleware("http")
    async def klucz(request, dalej):
        if request.headers.get("x-hermes-session-token") != "klucz":
            return JSONResponse({"detail": "Unauthorized"}, status_code=401)
        return await dalej(request)
    app.include_router(api.router, prefix="/api/plugins/jarvo-hq")
    assert B.podepnij(app, api.BILETY, print) is api.BILETY
    assert B.podepnij(app, B.Bilety(), print) is api.BILETY          # drugi import wtyczki w tym samym procesie
    obcy = TestClient(app)
    wlasciciel = TestClient(app, headers={"X-Hermes-Session-Token": "klucz", "X-Jarvo-Request": "1"})
    return type("Panel", (), dict(app=app, api=api, obcy=obcy, wlasciciel=wlasciciel, trasa="/api/plugins/jarvo-hq/file",
                                  praca=api.HOME / "jarvo" / "workspaces"))


def bilet(panel, p: Path, **kw) -> str:
    r = panel.wlasciciel.post(panel.trasa + "/bilet", json={"path": str(p), **kw})
    assert r.status_code == 200, r.text
    return f"{panel.trasa}?bilet={r.json()['bilet']}"


def test_bilet_wpuszcza_do_jednego_pliku_kawalkami(panel):
    film = panel.praca / "mój film.mp4"
    film.write_bytes(bytes(range(256)) * 40)
    url = bilet(panel, film)
    assert panel.obcy.post(panel.trasa + "/bilet", json={"path": str(film)}).status_code == 401
    r = panel.obcy.get(url, headers={"Range": "bytes=100-199"})
    assert (r.status_code, r.headers["content-range"], r.content) == (206, "bytes 100-199/10240", (bytes(range(256)) * 40)[100:200])
    assert r.headers["content-type"] == "video/mp4" and "sandbox" in r.headers["content-security-policy"]
    assert panel.obcy.get(url, headers={"Range": "bytes=99999-"}).status_code == 416
    h = panel.obcy.head(url)
    assert h.status_code == 200 and h.headers["content-length"] == "10240" and h.headers["accept-ranges"] == "bytes"
    d = panel.obcy.get(url + "&download=1")
    assert d.headers["content-disposition"].startswith("attachment") and len(d.content) == 10240
    # bilet niczego więcej nie otwiera
    numer = url.split("=")[1]
    for metoda, adres in (("GET", f"/api/plugins/jarvo-hq/host?bilet={numer}"), ("POST", url), ("GET", f"{panel.trasa}?path={film}"),
                          ("GET", f"{panel.trasa}/wersje?path={film}&bilet={numer}"), ("GET", f"{panel.trasa}?bilet=zmyslony")):
        assert panel.obcy.request(metoda, adres).status_code == 401, adres
    r = panel.wlasciciel.get(f"{panel.trasa}?bilet=zmyslony").json()["blad"]
    assert r["komunikat"].startswith("Link do pliku wygasł") and r["komunikat_en"].startswith("This file link expired")
    brak = panel.wlasciciel.post(panel.trasa + "/bilet", json={"path": str(panel.praca / "nie-ma.mp4")})
    assert brak.status_code == 404 and brak.json()["blad"]["komunikat_en"]


def test_bilet_gasnie_dopiero_po_ostatnim_uzyciu():
    teraz = [0.0]
    b = B.Bilety(lambda: teraz[0])
    n = b.wydaj("/x")
    for _ in range(5):                                    # długi film: każdy kawałek przedłuża
        teraz[0] += B.BILET_S - 1
        assert b.plik(n) == ("/x", None)
    teraz[0] += B.BILET_S + 1
    assert b.plik(n) is None
    numery = [b.wydaj(str(i)) for i in range(B.BILETOW + 20)]
    assert len(b._wydane) == B.BILETOW and b.plik(numery[-1]) == (str(B.BILETOW + 19), None)


@pytest.mark.skipif(os.name == "nt", reason="dowiązania wymagają uprawnień")
def test_bilet_nie_idzie_za_podmienionym_dowiazaniem(panel, tmp_path):
    film, inny, poza = panel.praca / "film.mp4", panel.praca / "inny.mp4", tmp_path / "poza.mp4"
    for p in (film, inny, poza):
        p.write_bytes(p.name.encode())
    link = panel.praca / "link.mp4"
    link.symlink_to(film)
    url = bilet(panel, link)
    assert panel.obcy.get(url).content == b"film.mp4"
    link.unlink()
    link.symlink_to(poza)
    assert panel.obcy.get(url).content == b"film.mp4"     # bilet jest na plik, nie na dowiązanie
    for cel in (poza, inny):
        film.unlink()
        film.symlink_to(cel)
        assert panel.obcy.get(url).status_code == 404, cel
    film.unlink()
    assert panel.obcy.get(url).status_code == 404
    assert panel.wlasciciel.post(panel.trasa + "/bilet", json={"path": str(link)}).status_code == 404


def test_podglad_bierze_lzejsza_wersje_a_oryginal_zostaje(panel):
    api, film = panel.api, panel.praca / "film.mov"
    film.write_bytes(b"O" * 5000)
    url = bilet(panel, film)
    assert api.zlecone == [str(film)]                     # starszy film: wersja powstaje przy otwarciu
    assert panel.wlasciciel.get(panel.trasa + "/wersje", params={"path": str(film)}).json() == {"oryginal": 5000, "lekka": None}
    lekka = api.LEKKIE._miejsce(film)
    lekka.parent.mkdir()
    lekka.write_bytes(b"L" * 900)
    assert panel.obcy.get(url).content == b"O" * 5000     # film nie zmienia się w trakcie odtwarzania
    url = bilet(panel, film)
    r = panel.obcy.get(url + "&download=1")
    assert r.content == b"L" * 900 and 'filename="film.mp4"' in r.headers["content-disposition"]
    assert panel.obcy.get(bilet(panel, film, oryginal=True) + "&download=1").content == b"O" * 5000
    assert panel.wlasciciel.get(panel.trasa + "/wersje", params={"path": str(film)}).json() == {"oryginal": 5000, "lekka": 900}
    # film podmieniony po wydaniu biletu: stara lżejsza wersja nie wychodzi
    film.write_bytes(b"N" * 6000)
    assert panel.obcy.get(url).content == b"N" * 6000
    assert api.zlecone == [str(film)]


def test_bramka_sieci_przepuszcza_bilet_bez_ciasteczka(panel, tmp_path):
    from fastapi.testclient import TestClient
    s = panel.api.siec
    film = panel.praca / "film.mp4"
    film.write_bytes(b"film")
    numer = panel.api.BILETY.wydaj(str(film.resolve()))
    sc = s.Sciezki(tmp_path / "siec")
    s.nowy_sekret(sc)
    b = s.Bramka(panel.app, s.Sesje(sc), {ADRES, NAZWA}, f"127.0.0.1:{PORT}", https=NAZWA)
    siec, trasa = TestClient(b, base_url=f"http://{ADRES}:{PORT}"), panel.trasa
    r = siec.get(f"{trasa}?bilet={numer}&download=1", headers={"Range": "bytes=1-"})
    assert (r.status_code, r.content) == (206, b"ilm")
    assert siec.head(f"{trasa}?bilet={numer}").status_code == 200
    for adres in (f"{trasa}?bilet=zmyslony", f"{trasa}?path={film}", f"/api/plugins/jarvo-hq/host?bilet={numer}"):
        assert siec.get(adres).status_code == 401, adres
    assert siec.get(f"{trasa}?bilet={numer}", headers={"Host": "zly.example"}).status_code == 400


# ------------------------------------------------------------------ lżejsza wersja

def test_filmy_z_odpowiedzi_bez_adresow_i_innych_plikow():
    tekst = ("Gotowe.\nMEDIA:/dane/moje filmy/a b.mp4\nTeż `/dane/x/c.MOV`, (/dane/d.webm). MEDIA: \"/dane/e.mkv\"\n"
             "D:\\dane\\f.mp4 oraz /dane/h.png, https://przyklad.pl/i.mp4")
    assert L.filmy_w_tekscie(tekst) == sorted(["/dane/moje filmy/a b.mp4", "/dane/x/c.MOV", "/dane/d.webm", "/dane/e.mkv", "D:\\dane\\f.mp4"])
    assert L.filmy_w_tekscie(None) == []


def test_lzejsza_wersja_tylko_dla_ciezkiego_filmu_bez_hdr():
    info = {"video": True, "w": 720, "h": 720, "fps": 24.0, "duration": 8.0, "hdr": None}
    assert L.warto(info, 7_335_512) and not L.warto(info, 400_000)
    assert not L.warto({**info, "hdr": "HLG"}, 7_335_512) and not L.warto({"ok": False}, 7_335_512)


def nagraj(cel: Path, crf: int, dzwiek: str = "aac", sek: int = 4) -> Path:
    # 12 zaszumionych klatek w 4 s wystarcza, żeby nawet CRF 20 przekroczył próg 1 MiB.
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc2=s=640x360:r=3:d={sek},noise=alls=12:allf=t", "-f", "lavfi",
                    "-i", f"sine=d={sek}", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-crf", str(crf),
                    "-threads", "2", "-c:a", dzwiek, str(cel)], check=True)
    return cel


def czekaj(warunek, sek: float = 60):
    koniec = time.time() + sek
    while not (w := warunek()):
        assert time.time() < koniec, "limit czasu"
        time.sleep(0.05)
    return w


@FF
def test_oddany_film_dostaje_lzejsza_wersje_w_tle(tmp_path):
    ciezki, skromny = nagraj(tmp_path / "ciezki.mp4", 4), nagraj(tmp_path / "skromny.mp4", 20)
    przed, dziennik = ciezki.read_bytes(), []
    # Skromny ma odpaść dopiero po kodowaniu, a nie przez rozmiar lub niski bitrate.
    bajty = skromny.stat().st_size
    assert bajty >= L.MIN_BAJTOW and L.warto(ed.probe(skromny), bajty)
    lekkie = L.Lekkie(tmp_path / "filmy", film=lambda s: Path(s) if Path(s).is_file() else None, ed=ed, log=dziennik.append)
    stara = tmp_path / "filmy" / "stara.1.part"
    stara.parent.mkdir()
    stara.write_bytes(b"x")
    os.utime(stara, (time.time() - 3600,) * 2)            # panel padł w trakcie dawnego kodowania
    t0 = time.monotonic()
    lekkie.z_odpowiedzi(f"Gotowe.\nMEDIA:{ciezki}\noraz {skromny} i /nie/ma.mp4")
    lekkie.zlec(str(ciezki))
    assert time.monotonic() - t0 < 0.2                    # odpowiedź agenta nie czeka na ffmpeg
    lekka = czekaj(lambda: lekkie.gotowa(ciezki))
    czekaj(lambda: not lekkie._czekaja)
    assert lekka.stat().st_size * 4 <= len(przed) * 3 and ciezki.read_bytes() == przed
    info = ed.probe(lekka)
    assert (info["w"], info["h"], info["acodec"], info["vcodec"]) == (640, 360, "aac", "h264")
    assert info["fps"] == 3 and abs(info["duration"] - 4) < 0.2
    assert lekkie.gotowa(skromny) is None and dziennik == []
    assert sorted(p.suffix for p in (tmp_path / "filmy").iterdir()) == [".mp4", ".nie"]
    assert lekkie._miejsce(skromny).with_suffix(".nie").read_bytes() == b""
    dane = lekka.read_bytes()
    assert dane.index(b"moov") < dane.index(b"mdat")      # indeks na początku: gra przed końcem pobierania
    ciezki.write_bytes(b"inny film")
    assert lekkie.gotowa(ciezki) is None                  # zmiana filmu unieważnia wersję


@FF
def test_nieudane_kodowanie_nie_wraca_w_kolko_i_nie_zostawia_resztek(tmp_path, monkeypatch):
    film = nagraj(tmp_path / "film.mp4", 4)
    proby = []
    lekkie = L.Lekkie(tmp_path / "filmy", film=Path, ed=ed, log=proby.append)
    monkeypatch.setattr(L, "polecenie", lambda ff, f, cel, _k: [ff, "-v", "error", "-y", "-t", "1", "-i", str(f), "-f", "mp4", str(cel)])
    with pytest.raises(RuntimeError, match="inną długość"):
        lekkie.zrob(film)
    lekkie.zrob(film)                                     # znacznik: ta sama próba dopiero po dobie
    assert [p.suffix for p in (tmp_path / "filmy").iterdir()] == [".nie"] and lekkie.gotowa(film) is None
    monkeypatch.undo()
    nie = next((tmp_path / "filmy").iterdir())
    os.utime(nie, (time.time() - 2 * 86400,) * 2)
    lekkie.zrob(film)
    assert lekkie.gotowa(film)


def test_wynik_i_zalacznik_skonczonej_karty_trafiaja_do_kolejki(api):
    import sqlite3
    db = sqlite3.connect(api.HOME / "kanban.db")
    db.execute("CREATE TABLE task_attachments (task_id TEXT, stored_path TEXT)")
    db.execute("INSERT INTO task_attachments VALUES ('t1', '/dane/za lacznik.mp4')")
    db.commit()
    db.close()
    os_floty = api.OS_FLOTY
    teraz = time.time()

    def karta(id_, stan, koniec, wynik="MEDIA:/dane/wynik.mp4"):
        os_floty._zapisz(os_floty._wpis(id_=id_, rodzaj="karta", agent="jarvo-wideo", zlecil="JARO", kanal="lista", prompt="film",
                                        stan=stan, start_at=teraz - 60, koniec_at=koniec, wynik=wynik))
    karta("k:t1", "w_toku", None)
    assert api.zlecone == []
    karta("k:t1", "gotowe", teraz)
    assert api.zlecone == ["/dane/wynik.mp4", "/dane/za lacznik.mp4"]
    karta("k:t1", "gotowe", teraz, "MEDIA:/dane/wynik.mp4 dopisek")
    karta("k:t0", "gotowe", teraz - 7200)                 # historia przy pierwszym obiegu nie zapycha kolejki
    assert len(api.zlecone) == 2
    api.roz.po_koncu({}, "gotowe", "MEDIA:/dane/z rozmowy.mp4")
    api.roz.po_koncu({}, "blad", "MEDIA:/dane/nie.mp4")
    assert api.zlecone[2:] == ["/dane/z rozmowy.mp4"]


# ------------------------------------------------------------------ link podglądu (:9120)

@pytest.fixture
def link(api, tmp_path):
    from http.server import ThreadingHTTPServer
    strona = api.HOME / "jarvo" / "workspaces" / "strona"
    strona.mkdir()
    (strona / "index.html").write_text("<h1>x</h1>", encoding="utf-8")
    srv = api.nasluch(ThreadingHTTPServer, "127.0.0.1", 0, api._preview_handler())
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    token = api.core.link_for(api.core.LINKS_FILE, strona, time.time())

    def pobierz(nazwa, metoda="GET", ile=None, **naglowki):
        c = http.client.HTTPConnection("127.0.0.1", srv.server_address[1], timeout=10)
        c.request(metoda, f"/{token}/{nazwa}", headers={k.replace("_", "-"): v for k, v in naglowki.items()})
        r = c.getresponse()
        tresc = r.read(ile) if ile else r.read()
        c.close()
        return r.status, r.headers, tresc
    yield strona, pobierz
    srv.shutdown()
    srv.server_close()


def test_film_z_linku_podgladu_kawalkami(link):
    strona, pobierz = link
    dane = bytes(range(250)) * 4
    (strona / "film.mp4").write_bytes(dane)
    (strona / "pusty.mp4").write_bytes(b"")
    s, h, t = pobierz("film.mp4")
    assert (s, t, h["Accept-Ranges"], h["Content-Type"], h["Content-Range"]) == (200, dane, "bytes", "video/mp4", None)
    for zakres, a, b in (("bytes=0-1", 0, 1), ("bytes=990-", 990, 999), ("bytes=-5", 995, 999), ("bytes=900-5000", 900, 999), ("bytes=-5000", 0, 999)):
        s, h, t = pobierz("film.mp4", Range=zakres)
        assert (s, t, h["Content-Range"], h["Content-Length"]) == (206, dane[a:b + 1], f"bytes {a}-{b}/1000", str(b - a + 1)), zakres
        assert "sandbox" in h["Content-Security-Policy"]
    for zakres in ("bytes=1000-", "bytes=-0"):
        s, h, t = pobierz("film.mp4", Range=zakres)
        assert (s, h["Content-Range"], t) == (416, "bytes */1000", b""), zakres
    for zakres in ("bytes=5-2", "bytes=-", "bytes=0-1,5-6", "klatki=0-1"):
        assert pobierz("film.mp4", Range=zakres)[::2] == (200, dane), zakres
    assert pobierz("film.mp4", Range="bytes=0-1", If_Range='"stary"')[::2] == (200, dane)
    s, h, t = pobierz("film.mp4", "HEAD")
    assert (s, h["Content-Length"], t) == (200, "1000", b"")
    assert pobierz("pusty.mp4")[::2] == (200, b"") and pobierz("nie-ma.mp4")[0] == 404
    assert b"_jarvo/most.js" in pobierz("index.html?jarvo-podglad=1")[2] and pobierz("index.html")[2] == b"<h1>x</h1>"


@pytest.mark.skipif(os.name == "nt", reason="plik rzadki")
def test_duzy_film_z_linku_nie_wchodzi_do_pamieci(link):
    strona, pobierz = link
    ile = 6 * 2**30
    with (strona / "duzy.mp4").open("wb") as f:
        f.truncate(ile)
        f.seek(ile - 4)
        f.write(b"kniec"[:4])
    import resource
    przed, t0 = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss, time.monotonic()
    s, h, t = pobierz("duzy.mp4", ile=65536)               # odtwarzacz czyta początek i przerywa
    assert s == 200 and h["Content-Length"] == str(ile) and t == bytes(65536)
    assert pobierz("duzy.mp4", Range="bytes=-4")[2] == b"knie"
    assert time.monotonic() - t0 < 3 and resource.getrusage(resource.RUSAGE_SELF).ru_maxrss - przed < 64 * 1024


# ------------------------------------------------------------------ próba z prawdziwym dashboardem Hermesa (opcjonalna)

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
PROBA_HERMESA = r'''
import json, os, sys
from pathlib import Path
from starlette.testclient import TestClient
from hermes_cli import web_server as ws
ws.app.state.bound_host = "127.0.0.1"; ws.app.state.auth_required = False
ws.app.state.trusted_public_hosts = frozenset()
film = Path(sys.argv[1])
c = TestClient(ws.app, base_url="http://127.0.0.1:9119", client=("127.0.0.1", 50000))
trasa, klucz = "/api/plugins/jarvo-hq/file", {"X-Hermes-Session-Token": ws._SESSION_TOKEN, "X-Jarvo-Request": "1"}
w = {"bez_klucza": c.post(trasa + "/bilet", json={"path": str(film)}, headers={"X-Jarvo-Request": "1"}).status_code}
r = c.post(trasa + "/bilet", json={"path": str(film)}, headers=klucz)
w["bilet"] = r.status_code
b = r.json()["bilet"]
r = c.get(f"{trasa}?bilet={b}", headers={"Range": "bytes=2-4"})
w["kawalek"] = [r.status_code, r.text]
w["obce"] = [c.get(a).status_code for a in (f"{trasa}?bilet=zmyslony", f"{trasa}?path={film}", f"/api/config?bilet={b}")]
siec = sys.modules["jarvo_hq_siec"]
sc = siec.Sciezki(film.parent / "siec"); siec.nowy_sekret(sc)
n = TestClient(siec.Bramka(ws.app, siec.Sesje(sc), {"100.64.0.1"}, "127.0.0.1:9119"), base_url="http://100.64.0.1:9119")
w["siec"] = [n.get(f"{trasa}?bilet={b}&download=1").text, n.get(f"{trasa}?path={film}").status_code]
print(json.dumps(w), flush=True)
os._exit(0)
'''


@pytest.mark.skipif(not (HERMES_SRC and os.environ.get("JARVO_HERMES_PYTHON")), reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON")
def test_bilet_w_prawdziwym_dashboardzie(tmp_path):
    import json
    import sys

    from conftest import REPO
    sys.path.insert(0, str(REPO / "scripts"))
    from hqbuild import build_plugin
    dane = tmp_path / "dane"
    film = dane / "jarvo" / "workspaces" / "film.mp4"
    film.parent.mkdir(parents=True)
    film.write_bytes(b"0123456789")
    build_plugin(dane / "plugins" / "jarvo-hq")
    (dane / "config.yaml").write_text("plugins:\n  enabled:\n    - jarvo-hq\n", encoding="utf-8")
    r = subprocess.run([os.environ["JARVO_HERMES_PYTHON"], "-c", PROBA_HERMESA, str(film)], capture_output=True, text=True, cwd=HERMES_SRC, timeout=120,
                       env={**os.environ, "PYTHONPATH": HERMES_SRC, "HERMES_HOME": str(dane), "JARVO_ROOT": str(tmp_path), "JARVO_HQ_SILNIK": "0",
                            "JARVO_SHARE_KEYS": "0", "JARVO_PREVIEW_PORT": "0"})
    assert r.returncode == 0 and r.stdout.strip(), r.stderr[-3000:]
    w = json.loads(r.stdout.strip().splitlines()[-1])
    assert w == {"bez_klucza": 401, "bilet": 200, "kawalek": [206, "234"], "obce": [401, 401, 401], "siec": ["0123456789", 401]}
