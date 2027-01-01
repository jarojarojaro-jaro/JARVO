"""Ochrona zapisu (CSRF) wtyczek dashboardu: hq/plugin/ochrona.py w jarvo-hq i jarvo-wiedza (docs/HQ.md §3).

Strony agentów (:9120) i serwery deweloperskie na innych portach localhost są dla przeglądarki tą samą witryną co
dashboard, więc ciasteczko SameSite=Lax jedzie z ich formularzami. Tu: macierz reguł bez FastAPI, każda trasa zapisu
obu routerów ma ochronę (przejście po routerach), odpowiedź 403 {"blad": …}, kopia pliku w wtyczce Wiedzy i trasa
testowa /csrf-proba tylko z JARVO_E2E=1.
"""
from __future__ import annotations

import ast
import re
import importlib.util
import sys

import pytest

from conftest import REPO, load_script

OCHRONA = REPO / "hq" / "plugin" / "ochrona.py"
API_HQ = REPO / "hq" / "plugin" / "plugin_api.py"
API_WIEDZA = REPO / "wiedza" / "plugin" / "dashboard" / "plugin_api.py"
JSON = "application/json"


@pytest.fixture(scope="module")
def ochrona():
    return load_script("hq/plugin/ochrona.py", "jarvo_test_ochrona")


# --------------------------------------------------------------- reguły (bez FastAPI)

@pytest.mark.parametrize("metoda,naglowki,ok", [
    # strona innej witryny: przeglądarka zawsze dokłada Sec-Fetch-Site
    ("POST", {"Sec-Fetch-Site": "cross-site", "Origin": "https://zla.example", "Content-Type": "text/plain"}, False),
    # strona agenta z :9120 (ta sama witryna, inne pochodzenie): formularz text/plain i fetch JSON
    ("POST", {"Sec-Fetch-Site": "same-site", "Origin": "http://localhost:9120", "Host": "localhost:9119",
              "Content-Type": "text/plain"}, False),
    ("POST", {"Sec-Fetch-Site": "same-site", "Origin": "http://localhost:9120", "Host": "localhost:9119",
              "Content-Type": JSON, "X-Jarvo-Request": "1"}, False),
    # ramka z sandbox (nieprzezroczyste pochodzenie)
    ("POST", {"Sec-Fetch-Site": "cross-site", "Origin": "null", "Content-Type": "text/plain"}, False),
    # stara przeglądarka bez Sec-Fetch-Site: Origin musi być tym samym serwerem
    ("POST", {"Origin": "null", "Host": "localhost:9119", "Content-Type": JSON}, False),
    ("POST", {"Origin": "http://localhost:9120", "Host": "localhost:9119", "Content-Type": JSON}, False),
    ("POST", {"Origin": "http://localhost:9119", "Host": "localhost:9119", "Content-Type": "text/plain"}, False),
    ("POST", {"Origin": "http://LOCALHOST:9119", "Host": "localhost:9119", "Content-Type": JSON}, True),
    # za proxy z TLS schemat bywa inny niż w Host; liczy się serwer (host:port)
    ("POST", {"Origin": "https://jarvo.example", "Host": "jarvo.example", "Content-Type": JSON}, True),
    ("POST", {"Origin": "ftp://localhost:9119", "Host": "localhost:9119", "Content-Type": JSON}, False),
    # curl i skrypty: bez Origin i Sec-Fetch-Site tylko z własnym nagłówkiem
    ("POST", {}, False),
    ("POST", {"Content-Type": JSON}, False),
    ("POST", {"X-Jarvo-Request": "1"}, True),
    ("POST", {"X-Jarvo-Request": "0", "Content-Type": JSON}, False),
    # panel: same-origin z JSON albo z nagłówkiem (wysyłka pliku)
    ("POST", {"Sec-Fetch-Site": "same-origin", "Content-Type": "application/json; charset=utf-8"}, True),
    ("POST", {"Sec-Fetch-Site": "same-origin", "Content-Type": "multipart/form-data; boundary=x"}, False),
    ("POST", {"Sec-Fetch-Site": "same-origin", "Content-Type": "application/octet-stream", "X-Jarvo-Request": "1"}, True),
    ("PUT", {"sec-fetch-site": "same-site", "content-type": JSON}, False),
    ("DELETE", {}, False),
    ("PATCH", {"X-Jarvo-Request": "1"}, True),
    # odczyt nie zmienia stanu
    ("GET", {"Sec-Fetch-Site": "cross-site"}, True),
    ("HEAD", {}, True),
    ("OPTIONS", {"Origin": "http://localhost:9120"}, True),
])
def test_macierz_regul(ochrona, metoda, naglowki, ok):
    powod = ochrona.powod_odmowy(metoda, naglowki)
    assert (powod is None) is ok, powod


def test_powod_bez_tresci(ochrona):
    """Powód do dziennika jest krótki i nie zawiera treści żądania (najwyżej 80 znaków Origin)."""
    powod = ochrona.powod_odmowy("POST", {"Origin": "http://x/" + "a" * 500, "Host": "y"})
    assert powod.startswith("origin=") and len(powod) <= 90


# --------------------------------------------------------------- kod wtyczek (bez FastAPI)

def _routery(sciezka):
    drzewo = ast.parse(sciezka.read_text(encoding="utf-8"))
    return [n for n in ast.walk(drzewo) if isinstance(n, ast.Call) and getattr(n.func, "id", "") == "APIRouter"]


@pytest.mark.parametrize("sciezka", [API_HQ, API_WIEDZA], ids=["jarvo-hq", "jarvo-wiedza"])
def test_router_z_klasa_trasy(sciezka):
    """Jeden router na wtyczkę i zawsze z route_class=ochrona.Trasa: nowa trasa POST dostaje ochronę sama."""
    wywolania = _routery(sciezka)
    assert len(wywolania) == 1, sciezka
    kw = {k.arg: ast.unparse(k.value) for k in wywolania[0].keywords}
    assert kw.get("route_class") == "ochrona.Trasa"


def test_kopia_w_wiedzy_identyczna(tmp_path):
    """scripts/build.py kopiuje ochrona.py do wtyczki Wiedzy bajt w bajt (jedna logika, dwa miejsca)."""
    build = load_script("scripts/build.py", "jarvo_test_build_csrf")
    out = build.build_wiedza_plugin(tmp_path / "jarvo-wiedza")
    assert (out / "dashboard" / "ochrona.py").read_bytes() == OCHRONA.read_bytes()


# --------------------------------------------------------------- routery na żywo (FastAPI)

def _api_hq(monkeypatch, e2e: bool):
    pytest.importorskip("fastapi")
    pytest.importorskip("httpx")
    if e2e:
        monkeypatch.setenv("JARVO_E2E", "1")
    else:
        monkeypatch.delenv("JARVO_E2E", raising=False)
    return load_script("hq/plugin/plugin_api.py", f"jarvo_test_csrf_hq_{int(e2e)}")


def _api_wiedza(tmp_path, monkeypatch):
    pytest.importorskip("fastapi")
    monkeypatch.setenv("JARVO_KNOWLEDGE_DIR", str(tmp_path / "knowledge"))
    monkeypatch.setenv("JARVO_STATE_DIR", str(tmp_path / "state"))
    monkeypatch.setenv("HERMES_HOME", str(tmp_path))
    for nazwa in ("jarvo_wiedza_panel", "jarvo_wiedza_ochrona"):
        sys.modules.pop(nazwa, None)
    spec = importlib.util.spec_from_file_location("jarvo_test_csrf_wiedza", API_WIEDZA)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["jarvo_test_csrf_wiedza"] = mod
    spec.loader.exec_module(mod)
    return mod


# trasy WebSocket nie mogą być ochrona.Trasa: przeglądarka nie wysyła nagłówka formularza, więc każda sprawdza sama
# token sesji, Host i Origin (podglad_zywo.py); nowa trasa WebSocket = dopisz ją tu po takim sprawdzeniu
WEBSOCKETY = {"jarvo-hq": {"/podglad/ws"}}


def _trasy(router):
    return [t for t in router.routes if hasattr(t, "dependant") and hasattr(t, "methods")]


def _sprawdz_router(api, nazwa):
    # każda trasa to Trasa: zwykła trasa Starlette (router.add_route, router.mount) ominęłaby route_class, a _trasy
    # (tylko trasy z .dependant) by jej nie zobaczyło
    obce = [f"{type(t).__name__} {getattr(t, 'path', '?')}" for t in api.router.routes
            if not isinstance(t, api.ochrona.Trasa) and getattr(t, "path", None) not in WEBSOCKETY.get(nazwa, ())]
    assert not obce, f"{nazwa}: trasy spoza ochrona.Trasa: {obce}"
    def _ma_ochrone(route) -> bool:
        return any(getattr(d, "call", None) is api.ochrona.wymagaj_zapisu
                   for d in getattr(getattr(route, "dependant", None), "dependencies", []))

    zapis = [t for t in _trasy(api.router) if set(t.methods) & api.ochrona.METODY_ZAPISU]
    assert zapis, f"{nazwa}: brak tras zapisu"
    bez = [f"{sorted(t.methods)} {t.path}" for t in zapis if not _ma_ochrone(t)]
    assert not bez, f"{nazwa}: trasy zapisu bez ochrony: {bez}"
    # odczyt bez ochrony (GET nie zmienia stanu) i bez metod spoza listy
    for t in _trasy(api.router):
        assert set(t.methods) <= {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"}, t.path
        if not set(t.methods) & api.ochrona.METODY_ZAPISU:
            assert not _ma_ochrone(t), t.path
    return zapis


def test_kazda_trasa_zapisu_hq(monkeypatch):
    api = _api_hq(monkeypatch, e2e=False)
    zapis = _sprawdz_router(api, "jarvo-hq")
    sciezki = {t.path for t in zapis}
    assert {"/chat/{name}/send", "/upload", "/edit/save", "/update"} <= sciezki
    # Aktualizacje (aktualizacje.py): odpowiedź z karty, miejsce w briefie, obejrzana lista i znacznik Historii
    assert {"/raporty/przeczytane", "/aktualizacje/{id}", "/aktualizacje/brief", "/aktualizacje/obejrzane"} <= sciezki
    assert "/csrf-proba" not in sciezki            # trasa testowa tylko z JARVO_E2E=1


def test_kazda_trasa_zapisu_wiedza(tmp_path, monkeypatch):
    api = _api_wiedza(tmp_path, monkeypatch)
    zapis = _sprawdz_router(api, "jarvo-wiedza")
    assert {t.path for t in zapis} == {"/remark", "/pamiec/{cel}", "/szkic"}


def test_odczyty_hq_bez_skutkow(monkeypatch):
    """Audyt: trasy GET niczego nie zapisują (lista znana; nowa trasa GET = przejrzyj, czy niczego nie zapisuje).
    Najwyżej pamięć podręczna w procesie. Link podglądu animacji wydaje token (zapis w state/preview-links.json, przy
    ponad 500 linkach wypycha najstarsze), więc to POST /anim/info, nie GET."""
    api = _api_hq(monkeypatch, e2e=False)
    get = {t.path for t in _trasy(api.router) if "GET" in t.methods}
    assert get == {
        "/file", "/edit/info", "/edit/maska", "/edit/media",
        # rozmiar filmu i jego lżejszej wersji (lekka.py): sam stat
        "/file/wersje",
        "/edit/dzwieki", "/edit/dzwiek-plik", "/edit/muzyka", "/edit/stamp", "/edit/srt", "/edit/speech",
        "/edit/kolor-looki",
        # podgląd pracy agenta na żywo (edytor.py): stat i listdir katalogu zadania, kanban.db mode=ro, pamięć w procesie
        "/edit/nazywo",
        "/edit/proxy-file", "/edit/job/{jid}", "/host",
        "/health", "/update", "/zasoby/{nazwa:path}",
        # rozmowy (trasy_rozmow.py): odczyt rozmowy.db i state.db profili tylko do odczytu; strumień trzyma
        # w pamięci procesu połączenie i jego subskrypcje
        "/rozmowy", "/rozmowy/{wid}", "/rozmowy/{wid}/os", "/rozmowy/{wid}/eksport", "/przebiegi/{pid}", "/strumien",
        "/agenci",
        # szczegóły kroku (rozwinięty krok): plik sesji omp i state.db członka tylko do odczytu, pamięć w procesie
        "/rozmowy/{wid}/krok",
        # podagenci tury (trasy_rozmow.py): dzienniki delegate_task z cache profilu tylko do odczytu
        "/rozmowy/{wid}/podagenci", "/rozmowy/{wid}/podagenci/{did}/{nr}",
        # karty pracy (karty.py): kanban.db i state.db pracowników tylko do odczytu (mode=ro)
        "/karty", "/karty/{tid}",
        # start aplikacji (trasy_aplikacji.py): USER.md, config i .env profilu Jarva tylko po nazwach, nawyki.db mode=ro
        "/app", "/app/agenci", "/podpowiedzi",
        # programy z subskrypcją (trasy_aplikacji.py): `which` i sesja próbna ACP bez generowania, wynik w pamięci procesu
        "/app/mozg/narzedzia",
        # spotkanie.py: zapisane pola profilu i odtwarzanie gotowych nagrań. Zmiana profilu pozostaje za POST.
        "/app/poznanie", "/app/glos/nagrania", "/app/glos/nagrania/{jezyk}/{kwestia}",
        # dostawcy klucza API (trasy_aplikacji.py): rejestr Hermesa i fleet.yaml tylko do odczytu
        "/app/klucz",
        # logowanie omp subskrypcją (klucze_omp.py): lista dostawców omp i stan trwającego logowania z pamięci procesu
        "/omp/logowania", "/omp/logowania/{lid}",
        # Mózg (mozg_zrodla.py): konfig/mozg.json, pliki grafów i notatki z katalogu źródła tylko do odczytu (wynik
        # grafu w pamięci procesu)
        "/mozg/zrodla", "/mozg/{klucz}", "/mozg/{klucz}/notatka",
        # rozmówcy centrum (rozmowcy.py lista): konfiguracja + odczyt rozmowy.db, bez zapisu
        "/rozmowcy",
        # komendy po „/” (komendy.py katalog): rejestr komend Hermesa, odczyt rozmowy.db i wpisów sesje.json, bez zapisu
        "/komendy",
        # licznik zużycia (komendy.py): licznik.json skrzynki omp, plik sesji omp, state.db członka (czytnik, mode=ro);
        # pamięć podręczna w procesie, bez zapisu
        "/rozmowy/{wid}/licznik",
        # trasy_rozmow.py: wyłącznie podgląd pracy znalezionej w tej rozmowie.
        "/rozmowy/{wid}/praca/{ident}",
        # opcje stopki (komendy.py): katalog modeli, poziomy myślenia, bieżący wybór z rozmowy/model.json, bez zapisu
        "/rozmowy/{wid}/opcje",
        # wybór modelu na starcie (komendy.py, ta sama lista bez rozmowy): katalog modeli z bramy, bez zapisu
        "/opcje",
        # Aktualizacje (aktualizacje.py lista spraw, wpisy sprawy, brief dnia; raporty.py Historia i kalendarz): odczyt
        # raporty.db, rozmów i tablicy; najwyżej dolicza streszczenie starego wiersza. Brief układa pętla redaktora
        "/raporty", "/raporty/kalendarz", "/aktualizacje", "/aktualizacje/{id}/wpisy", "/aktualizacje/brief/{dzien}",
        # limity planów (limity.py): `omp usage --json`, `grok models`, `agy-konta stan`, wynik w pamięci procesu,
        # bez zapisu panelu
        "/limity",
        # eksport wybranych rozmów (trasy_rozmow.py): odczyt rozmowy.db i sesji; ZIP w pliku tymczasowym, który znika
        # po wysłaniu
        "/eksport/rozmowy",
        # REACTOR (plugin_api.py): przekazuje odczyt monitora serwera GPU (tunel Kernela), bez zapisu
        "/reactor",
        # oś floty (os_floty.py lista, wpis): os-floty.db tylko do odczytu (mode=ro); bazę pisze zbieracz silnika
        "/flota/os", "/flota/os/{id:path}", "/flota/teraz",
        # aplikacje agentów (aplikacje_agentow.py): manifest app/app.json profilu, źródło danych = polecenie odczytu
        # z manifestu (np. gra.py aplikacja), własna strona aplikacji (app/<strona>.html do ramki) i stan mostu (to
        # samo źródło); zapis tylko akcją POST
        "/aplikacje", "/aplikacje/{agent}", "/aplikacje/{agent}/dane/{zrodlo}", "/aplikacje/{agent}/strona",
        "/aplikacje/{agent}/most/stan",
        # model na tym komputerze (trasy_aplikacji.py / lokalne.py): wykrywanie serwerów na 127.0.0.1, plan doboru
        # modelu do sprzętu z bieżącym stanem instalacji w pamięci procesu i odczyt listy plików repo HF, bez zapisu
        "/app/lokalne", "/app/lokalne/plan", "/app/lokalne/hf",
        # ściszanie w podglądzie edytora (plugin_api.py): ffmpeg czyta plik, poziom klucza w pamięci procesu
        "/edit/klucz",
        # rola elementu audio: jarvo-stt --mowa czyta plik (Silero VAD, wynik na stdout), wynik w pamięci procesu;
        # najwyżej pobiera model VAD do katalogu modeli przy pierwszym użyciu
        "/edit/rola",
        # profil CPU panelu (profil.py): sys._current_frames() i zegary wątków, wynik tylko w odpowiedzi
        "/diag/profil",
        # fragmenty przed i po jednej zmiany Wideografa: odczyt <film>.zmiany.json (zapis decyzji to POST /edit/zmiana)
        "/edit/zmiana"}
    zapis = {t.path for t in _trasy(api.router) if "POST" in t.methods}
    assert "/anim/info" in zapis


def test_odczyty_wiedzy_bez_skutkow(tmp_path, monkeypatch):
    """Audyt Wiedzy: trasy GET czytają skarbiec; najwyżej odświeżają pliki pochodne z jego treści (indeks wyszukiwania,
    raport LINT.md), nic z treści żądania; /pamiec czyta pliki pamięci Jarva. Zapis (orzeczenia, uwagi, kompilacja,
    reindeks) to POST, a pamięć z Mózgu to PUT."""
    api = _api_wiedza(tmp_path, monkeypatch)
    get = {t.path for t in _trasy(api.router) if "GET" in t.methods}
    assert get == {"/note", "/graph", "/search", "/pamiec"}


def test_ochrona_przezywa_include_router(monkeypatch):
    """Dashboard montuje router przez app.include_router. Starsze FastAPI (np. 0.133 z obrazu Hermesa) tworzy przy tym
    trasy od nowa, nowsze (0.156+) dołącza router bez kopiowania tras, więc sprawdzamy zachowanie, nie wnętrze
    FastAPI: każda trasa zapisu po dołączeniu odrzuca zwykły formularz 403 csrf, a ochrona jest jedna, nie podwójna."""
    fastapi = pytest.importorskip("fastapi")
    api = _api_hq(monkeypatch, e2e=True)
    prefiks = "/api/plugins/jarvo-hq"
    k = _klient(api, prefiks)
    zapis = [t for t in _trasy(api.router) if set(t.methods) & api.ochrona.METODY_ZAPISU]
    assert zapis
    for t in zapis:
        sciezka = re.sub(r"\{([^}:]+)(:[^}]*)?\}", "x", t.path)
        for metoda in sorted(set(t.methods) & api.ochrona.METODY_ZAPISU):
            r = k.request(metoda, prefiks + sciezka, content="x=1", headers={"Content-Type": "text/plain"})
            assert r.status_code == 403 and r.json()["blad"]["kod"] == "csrf", (metoda, t.path, r.status_code)
    app = fastapi.FastAPI()
    app.include_router(api.router, prefix=prefiks)
    stare = [t for t in app.routes if hasattr(t, "dependant") and set(t.methods) & {"POST"}]
    for t in stare:   # starsze FastAPI: trasa skopiowana przez include_router ma dalej dokładnie jedną ochronę
        assert type(t) is api.ochrona.Trasa, t.path
        assert sum(getattr(d, "call", None) is api.ochrona.wymagaj_zapisu for d in t.dependant.dependencies) == 1, t.path


def _klient(api, prefiks):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    app = fastapi.FastAPI()
    app.include_router(api.router, prefix=prefiks)
    return TestClient(app)


def test_odpowiedz_403_i_trasa_testowa(monkeypatch, capsys):
    api = _api_hq(monkeypatch, e2e=True)
    k = _klient(api, "/api/plugins/jarvo-hq")
    u = "/api/plugins/jarvo-hq/csrf-proba"
    r = k.post(u, content="x=1", headers={"Content-Type": "text/plain"})
    assert r.status_code == 403 and r.json() == api.ochrona.ODPOWIEDZ
    wyjscie = capsys.readouterr()          # dziennik jarvo.hq (stdout dashboardu) albo stderr, gdy go nie ma
    assert "odrzucony zapis (csrf) POST /api/plugins/jarvo-hq/csrf-proba" in wyjscie.out + wyjscie.err
    assert api.ochrona.ODMOWY["razem"] >= 1
    r = k.post(u, content="x", headers={"Sec-Fetch-Site": "same-site", "Origin": "http://localhost:9120",
                                       "Content-Type": "text/plain"})
    assert r.status_code == 403
    assert k.post(u, headers={"X-Jarvo-Request": "1"}).json() == {"ok": True}
    assert k.post(u, json={}, headers={"Sec-Fetch-Site": "same-origin"}).status_code == 200
    # odczyt bez nagłówków działa jak dawniej
    assert k.get("/api/plugins/jarvo-hq/zasoby/nie-ma.js").status_code == 404


@pytest.mark.parametrize("tekst", ["Kiedy wykonujemy kopie stron?", "When do we back up sites?"])
def test_szkic_przyspiesza_tylko_identyczne_pytanie_i_mozna_go_wycofac(tmp_path, monkeypatch, tekst):
    from atrapa_wektorow import koder, usluga_atrapy
    api = _api_wiedza(tmp_path, monkeypatch)
    k = _klient(api, "/api/plugins/jarvo-wiedza")
    zanotowane = []

    def koduj(teksty):
        zanotowane.extend(teksty)
        return koder(teksty)

    def szkic(nr, tekst):
        return k.post("/api/plugins/jarvo-wiedza/szkic", json={"klucz": "A", "nr": nr, "tekst": tekst},
                      headers={"X-Jarvo-Request": "1"})

    with usluga_atrapy(api.PANEL.sk.stan, koduj):
        assert k.post("/api/plugins/jarvo-wiedza/szkic", json={"klucz": "A", "nr": 0, "tekst": tekst},
                      headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
        assert szkic(1, tekst).json() == {"ok": True}
        pytanie = "query: " + tekst
        klient = api.PANEL.lib.KlientWektorow(api.PANEL.sk.stan)
        oryginal = klient.osadz([pytanie])
        assert oryginal and zanotowane == [pytanie]
        assert klient.osadz([pytanie + " jutro"]) != oryginal
        assert szkic(3, "").is_success
        assert szkic(2, tekst).is_success
        assert klient.osadz([pytanie]) == oryginal
        assert zanotowane == [pytanie, pytanie + " jutro", pytanie]
        assert szkic(4, "x" * 4097).status_code == 400
        assert szkic(5, "/model text here").is_success and len(zanotowane) == 3
        for i, prywatne in enumerate(("Password is 9myPass", "Moje hasło to 12test", "thanks very much", "Dzięki bardzo!",
                                     "My API  key: TestOnly937", "Mój klucz  do API: TestOnly937",
                                     "Hasło do serwera to TylkoPrzyklad", "Password for the server is JustAnExample"), 6):
            assert szkic(i, prywatne).is_success
        assert zanotowane == [pytanie, pytanie + " jutro", pytanie]
        assert not api.PANEL.sk.root.exists()


def test_wiedza_403_bez_zapisu(tmp_path, monkeypatch):
    """Formularz text/plain na /remark: 403 i żaden szkic nie powstaje (trasa nie rusza skarbca)."""
    api = _api_wiedza(tmp_path, monkeypatch)
    wywolane = []
    monkeypatch.setattr(api.PANEL, "add_remark", lambda *a: wywolane.append(a) or {"szkic": "x"})
    k = _klient(api, "/api/plugins/jarvo-wiedza")
    r = k.post("/api/plugins/jarvo-wiedza/remark", content='{"path":"a.md","uwaga":"zla uwaga"}',
               headers={"Content-Type": "text/plain", "Origin": "null", "Sec-Fetch-Site": "cross-site"})
    assert r.status_code == 403 and r.json()["blad"]["kod"] == "csrf" and not wywolane
    r = k.post("/api/plugins/jarvo-wiedza/remark", json={"path": "a.md", "uwaga": "dobra uwaga"},
               headers={"X-Jarvo-Request": "1"})
    assert r.status_code == 200 and wywolane == [("a.md", "dobra uwaga")]


def test_wiedza_put_pamieci_403_bez_naglowka(tmp_path, monkeypatch):
    """PUT /pamiec/{cel} (edytor pamięci w Mózgu) bez X-Jarvo-Request z innej witryny: 403 i plik pamięci bez zmian;
    z nagłówkiem zapis idzie do panelu."""
    api = _api_wiedza(tmp_path, monkeypatch)
    wywolane = []
    monkeypatch.setattr(api.PANEL, "zapisz_pamiec", lambda *a: wywolane.append(a) or {"wpisy": list(a[1])})
    k = _klient(api, "/api/plugins/jarvo-wiedza")
    u = "/api/plugins/jarvo-wiedza/pamiec/user"
    r = k.put(u, content='{"wpisy":["zly"],"wersja":"x"}', headers={"Content-Type": "text/plain", "Origin": "null",
                                                                     "Sec-Fetch-Site": "cross-site"})
    assert r.status_code == 403 and r.json()["blad"]["kod"] == "csrf" and not wywolane
    r = k.put(u, json={"wpisy": ["zły"], "wersja": "x"}, headers={"Sec-Fetch-Site": "same-site", "Origin": "http://localhost:9120"})
    assert r.status_code == 403 and not wywolane
    r = k.put(u, json={"wpisy": ["dobry"], "wersja": "x"}, headers={"X-Jarvo-Request": "1"})
    assert r.status_code == 200 and wywolane == [("user", ["dobry"], "x", "")]      # bez ?profil= pamięć Jarva


def test_front_wysyla_naglowek():
    """Panel HQ wysyła X-Jarvo-Request: 1."""
    api_js = (REPO / "hq" / "web" / "src" / "10-api.js").read_text(encoding="utf-8")
    assert '"X-Jarvo-Request": "1"' in api_js
    assert api_js.count("SDK.fetchJSON(") == 1           # tylko w jsonFetch: każde zapytanie JSON z nagłówkiem
