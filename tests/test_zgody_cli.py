"""`jarvo doctor`: wtyczka zgód w każdym profilu bramy i restart po jej dodaniu (jarvo/zgody_cli.py, ryzyko Z39).
Prawdziwy skrypt na Pythonie testów (PyYAML jak w Hermesie) na atrapie <dane>: host, profile floty i obcy."""
from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(REPO))
from jarvo import sciezki, zgody_cli as zc  # noqa: E402


def _profil(dom: Path, *, wlaczona=True, jest=True):
    dom.mkdir(parents=True, exist_ok=True)
    (dom / "config.yaml").write_text("plugins:\n  enabled: [jarvo-wiedza" + (", jarvo-zgody" if wlaczona else "")
                                     + "]\nmodel:\n  default: atrapa\n", encoding="utf-8")
    if jest:
        (dom / "plugins" / zc.NAZWA).mkdir(parents=True, exist_ok=True)
        (dom / "plugins" / zc.NAZWA / "plugin.yaml").write_text("name: jarvo-zgody\n", encoding="utf-8")
        (dom / "plugins" / zc.NAZWA / "__init__.py").write_text("# plugin", encoding="utf-8")


@pytest.fixture
def u(tmp_path, monkeypatch):
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "j")})
    _profil(u.dane)
    for p in ("jarvo", "jarvo-web"):
        _profil(u.dane / "profiles" / p)
    monkeypatch.setattr(zc, "_python_hermesa", lambda _u: Path(sys.executable))
    return u


def test_wszystkie_profile_z_wtyczka(u):
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)
    assert w["stan"] == "ok" and "host i 2 profili" in w["opis"]


def test_doctor_wymaga_kazdego_profilu_i_kodu_wtyczki(u):
    u.build.mkdir(parents=True, exist_ok=True)
    (u.build / "BUILD.json").write_text(json.dumps({"agents": [{"agent": "jarvo"}, {"agent": "jarvo-web"}]}))
    web = u.dane / "profiles" / "jarvo-web"
    web.rename(u.dane / "odlozony")
    wynik = zc.sprawdzenie(u, start=None)
    assert wynik["stan"] == "blad" and "jarvo-web" in wynik["opis"]
    (u.dane / "odlozony").rename(web)
    (web / "plugins" / zc.NAZWA / "__init__.py").unlink()
    assert zc.sprawdzenie(u, start=None)["stan"] == "blad"


def test_sam_obrocony_log_nie_ukrywa_bledu(u):
    _log_bledow(u.dane, ["2026-12-12 03:17:28,925 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': timeout"])
    log = u.dane / "logs/errors.log"
    log.rename(log.with_name("errors.log.1"))
    wynik = zc.sprawdzenie_ladowania(u, start=1)
    assert wynik["stan"] == "uwaga" and "jarvo-zgody" in wynik["opis"]


def test_profil_floty_bez_wtyczki_to_blad(u):
    _profil(u.dane / "profiles" / "jarvo-web", wlaczona=False)
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)
    assert w["stan"] == "blad" and "jarvo-web" in w["opis"] and "instalację ponownie" in w["rada"]
    _profil(u.dane / "profiles" / "jarvo-web")
    (u.dane / "profiles" / "jarvo-web" / "plugins" / zc.NAZWA / "plugin.yaml").unlink()        # włączona, ale nie ma
    assert zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)["stan"] == "blad"


def test_obcy_profil_bez_wtyczki_to_uwaga_a_katalog_bez_configu_pomijany(u):
    _profil(u.dane / "profiles" / "moj-wlasny", wlaczona=False, jest=False)
    (u.dane / "profiles" / "po-usunieciu" / "logs").mkdir(parents=True)          # resztka bez config.yaml
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)
    assert w["stan"] == "uwaga" and "moj-wlasny" in w["opis"] and "po-usunieciu" not in w["opis"]


def test_profil_trybu_lekkiego_bez_wtyczki_nie_jest_uwaga(u):
    """10.12 CI natywnie: doctor dawał uwagę na `jarvo-lekki` (profil pomocniczy bez narzędzi, więc bez zapisów)."""
    _profil(u.dane / "profiles" / "jarvo-lekki", wlaczona=False, jest=False)
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)
    assert w["stan"] == "ok" and "host i 2 profili" in w["opis"]


def _lacze(cel: Path, wpis: Path) -> None:
    """Wtyczka profilu jak z instalatora floty: dowiązanie (POSIX) albo junction (Windows, bez administratora)."""
    if os.name == "nt":
        import _winapi
        _winapi.CreateJunction(str(cel), str(wpis))
    else:
        wpis.symlink_to(cel, target_is_directory=True)


def test_wtyczka_dodana_po_starcie_bramy(u):
    """Z39: dowiązanie wtyczki powstałe po starcie bramy = uwaga z radą restartu; po restarcie (późniejszy start) ok.
    Kopia katalogu (host) i import w bramie (__pycache__) nie dają uwagi: data kopii nie mówi, kiedy doszła."""
    import shutil
    web = u.dane / "profiles" / "jarvo-web" / "plugins"
    shutil.rmtree(web / zc.NAZWA)
    _lacze(u.dane / "plugins" / zc.NAZWA, web / zc.NAZWA)
    (u.dane / "plugins" / zc.NAZWA / "__pycache__").mkdir()          # import w bramie po jej starcie
    start = time.time() - 60
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=start)
    assert w["stan"] == "uwaga" and "jarvo-web" in w["opis"] and w["rada"] == "jarvo serwis --restart brama"
    assert "host" not in w["opis"] and "jarvo," not in w["opis"]
    assert zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=time.time() + 5)["stan"] == "ok"



def test_config_nieczytelny_to_brak_wtyczki(u):
    (u.dane / "profiles" / "jarvo" / "config.yaml").write_text("plugins: [\n", encoding="utf-8")
    w = zc.sprawdzenie(u, flota_agenci=["jarvo", "jarvo-web"], start=None)
    assert w["stan"] == "blad" and "jarvo" in w["opis"]


def test_bez_hermesa_i_bez_instalacji(u, tmp_path, monkeypatch):
    monkeypatch.setattr(zc, "_python_hermesa", lambda _u: None)
    assert zc.sprawdzenie(u, flota_agenci=[], start=None)["stan"] == "uwaga"
    pusty = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "nic")})
    assert "nie jest zainstalowane" in zc.sprawdzenie(pusty, flota_agenci=[], start=None)["opis"]


def test_start_bramy_z_nadzorca_json(u):
    assert zc.start_bramy(u) is None                                   # nadzorca nigdy nie działał
    u.stan.mkdir(parents=True, exist_ok=True)
    (u.stan / "nadzorca.json").write_text(json.dumps({"nadzorca": {"pid": 1, "odcisk": "x", "stan": "dziala"},
                                                      "uslugi": {"brama": {"stan": "dziala",
                                                                           "od": "2026-10-25T07:30:18+00:00"}}}),
                                          encoding="utf-8")
    assert zc.start_bramy(u) is None                                   # zapisany pid nie żyje: stan nieaktualny


def _log_bledow(dom: Path, linie: list[str]):
    (dom / "logs").mkdir(parents=True, exist_ok=True)
    (dom / "logs" / "errors.log").write_text("\n".join(linie) + "\n", encoding="utf-8")


def test_brama_bez_wtyczki_po_starcie_to_uwaga(u):
    """8.12 i 12.12 Hermes sześć razy pominął wtyczkę Komputera (start dłuższy niż limit), a doctor miał same ok."""
    start = time.mktime(time.strptime("2026-12-12 03:17:00", "%Y-%m-%d %H:%M:%S"))
    _log_bledow(u.dane / "profiles" / "jarvo", [
        "2026-12-12 02:53:09,606 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': load timed out after 10s",
        "2026-12-12 03:17:28,925 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-komputer': load timed out "
        "after 10s (import + register() never returned)",
        "2026-12-12 03:17:36,152 WARNING hermes_cli.plugins: Plugin 'jarvo-komputer' called register_tool() after its "
        "load timed out; ignored"])
    w = zc.sprawdzenie_ladowania(u, start=start)
    assert w["stan"] == "uwaga" and "jarvo: jarvo-komputer" in w["opis"] and "restart brama" in w["rada"]
    # 13.12 Windows ARM: wbudowana wtyczka Hermesa do komunikatora padła na jego wyścigu, a aktualizacja wracała do
    # starej wersji; liczą się tylko wtyczki Jarva
    _log_bledow(u.dane, ["2026-12-12 03:18:00,571 WARNING hermes_cli.plugins: Failed to load plugin 'discord-platform': "
                         "dictionary changed size during iteration"])
    _log_bledow(u.dane / "profiles" / "jarvo-web", [])
    assert zc.skanuj_ladowanie(u, start)[0] == [("jarvo", "jarvo-komputer")]
    # wpis sprzed startu działającej bramy (poprzedni start) nie liczy się, brama z pełnymi logami bez błędów jest ok
    assert zc.sprawdzenie_ladowania(u, start=start + 3600)["stan"] == "ok"
    assert zc.sprawdzenie_ladowania(u, start=None)["stan"] == "ok"


def test_ladowanie_ocenia_tylko_dzialajaca_brame_i_nie_daje_bledu(u):
    """Pozycja 7: weryfikacja PID i odcisku bramy, pomijanie obcych katalogów bez config.yaml, maksymalnie uwaga."""
    from jarvo import aktualizacja, nadzorca
    pid = os.getpid()
    odcisk = nadzorca._odcisk(pid)
    assert odcisk
    u.stan.mkdir(parents=True, exist_ok=True)
    # żywy nadzorca, ale brama z nieaktualnym odciskiem nie działa
    (u.stan / "nadzorca.json").write_text(json.dumps({
        "nadzorca": {"pid": pid, "odcisk": odcisk, "stan": "dziala"},
        "uslugi": {"brama": {"stan": "dziala", "pid": pid, "odcisk": "inny-odcisk",
                             "od": "2026-12-12T03:17:00+00:00"}},
    }), encoding="utf-8")
    assert zc.start_bramy(u) is None
    assert zc.sprawdzenie_ladowania(u)["stan"] == "ok"
    # żywa brama (ten sam PID i odcisk)
    (u.stan / "nadzorca.json").write_text(json.dumps({
        "nadzorca": {"pid": pid, "odcisk": odcisk, "stan": "dziala"},
        "uslugi": {"brama": {"stan": "dziala", "pid": pid, "odcisk": odcisk,
                             "od": "2026-12-12T03:17:00+00:00"}},
    }), encoding="utf-8")
    assert zc.start_bramy(u) is not None
    # katalog po usuniętym profilu (bez config.yaml) i jarvo-lekki nie wchodzą do oceny
    _log_bledow(u.dane / "profiles" / "po-usunieciu", [
        "2026-12-12 03:17:28,925 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-komputer': timeout"])
    _profil(u.dane / "profiles" / "jarvo-lekki", wlaczona=False, jest=False)
    _log_bledow(u.dane / "profiles" / "jarvo-lekki", [
        "2026-12-12 03:17:28,925 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': timeout"])
    start = time.mktime(time.strptime("2026-12-12 03:17:00", "%Y-%m-%d %H:%M:%S"))
    assert zc.skanuj_ladowanie(u, start)[0] == []
    # błąd w logu aktywnego profilu (może pochodzić z innego wywołania Hermesa): tylko uwaga, nie cofa aktualizacji
    _log_bledow(u.dane / "profiles" / "jarvo", [
        "2026-12-12 03:17:28,925 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-komputer': timeout"])
    w = zc.sprawdzenie_ladowania(u, start=start)
    assert w["stan"] == "uwaga" and "jarvo: jarvo-komputer" in w["opis"]
    przed = {"wyniki": [{"nazwa": zc.LADOWANIE, "stan": "ok"}]}
    po = {"wyniki": [w]}
    assert aktualizacja.regresje(przed, po) == ([], [])


def test_ladowanie_rotacja_duzy_log_formaty_i_brak_dowodu(u, monkeypatch):
    """errors.log.1, >512 KiB ogona, [sesja], skipped/not loaded/has no register(), log bez odczytu = uwaga."""
    start = time.mktime(time.strptime("2026-12-12 03:17:00", "%Y-%m-%d %H:%M:%S"))
    # profil bez errors.log nie zapisał żadnego błędu (świeża instalacja, 13.12: 2 z 19 żywych profili): ok, nie uwaga
    assert zc.sprawdzenie_ladowania(u, start=start)["stan"] == "ok"
    # z pustymi logami we wszystkich profilach (host, jarvo, jarvo-web) też ok
    for dom in (u.dane, u.dane / "profiles" / "jarvo", u.dane / "profiles" / "jarvo-web"):
        _log_bledow(dom, [])
    assert zc.sprawdzenie_ladowania(u, start=start)["stan"] == "ok"
    # odmowa odczytu errors.log to brak dowodu = uwaga
    orig_czytaj = zc._czytaj_log
    cel = u.dane / "profiles" / "jarvo" / "logs" / "errors.log"
    monkeypatch.setattr(zc, "_czytaj_log", lambda p: (None, False) if p == cel else orig_czytaj(p))
    w_odm = zc.sprawdzenie_ladowania(u, start=start)
    assert w_odm["stan"] == "uwaga" and "jarvo" in w_odm["opis"]
    monkeypatch.setattr(zc, "_czytaj_log", orig_czytaj)
    # błąd przykryty 520 KiB kolejnych ostrzeżeń nie znika
    wypelniacz = "2026-12-12 03:18:00,000 WARNING other: " + ("x" * 1000)
    _log_bledow(u.dane / "profiles" / "jarvo", [
        "2026-12-12 03:17:05,100 WARNING [sesja-1] hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': timeout",
        *([wypelniacz] * 550),
    ])
    assert ("jarvo", "jarvo-zgody") in zc.skanuj_ladowanie(u, start)[0]
    # błąd zrotowany do errors.log.1 oraz pozostałe komunikaty Hermesa (skipped, not loaded, has no register())
    (u.dane / "profiles" / "jarvo-web" / "logs" / "errors.log.1").write_text(
        "2026-12-12 03:16:00,000 INFO hermes_cli.plugins: start\n"
        "2026-12-12 03:17:10,200 WARNING [sesja-2] hermes_cli.plugins: Plugin 'jarvo-komputer' skipped: bad config\n"
        "2026-12-12 03:17:11,300 WARNING hermes_cli.plugins: Plugin 'jarvo-wiedza' not loaded: error\n"
        "2026-12-12 03:17:12,400 WARNING hermes_cli.plugins: Plugin 'jarvo-styl' has no register() function\n",
        encoding="utf-8",
    )
    wyn = zc.skanuj_ladowanie(u, start)[0]
    for wtyczka in ("jarvo-komputer", "jarvo-wiedza", "jarvo-styl"):
        assert ("jarvo-web", wtyczka) in wyn
    # gdy rotacja nadpisała wpisy ze startu (errors.log.1 zaczyna się po starcie bramy, bez błędów): uwaga
    for dom in (u.dane, u.dane / "profiles" / "jarvo", u.dane / "profiles" / "jarvo-web"):
        _log_bledow(dom, ["2026-12-12 03:20:00,000 WARNING other: zwykly wpis"])
    (u.dane / "profiles" / "jarvo-web" / "logs" / "errors.log.1").write_text(
        "2026-12-12 03:19:00,000 WARNING other: po starcie bramy\n", encoding="utf-8")
    w_rot = zc.sprawdzenie_ladowania(u, start=start)
    assert w_rot["stan"] == "uwaga" and "jarvo-web" in w_rot["opis"]


def test_ladowanie_rozna_strefa_czasu_bramy_i_doctora(u, monkeypatch):
    """Pozycja 19: porównanie w jednej strefie (UTC) z milisekundami i tolerancją 1 s mimo różnej TZ bramy i doctora."""
    import datetime as dt
    stary_tz = os.environ.get("TZ")
    try:
        # 1. Brama w UTC (start 10:00 UTC, wpis 10:01:05,123 UTC), doctor w Europe/Warsaw (UTC+1)
        monkeypatch.setenv("TZ", "Europe/Warsaw")
        if hasattr(time, "tzset"):
            time.tzset()
        start_utc = dt.datetime(2026, 12, 13, 10, 0, 0, tzinfo=dt.timezone.utc).timestamp()
        wpis_utc = dt.datetime(2026, 12, 13, 10, 1, 5, 123000, tzinfo=dt.timezone.utc).timestamp()
        for dom in (u.dane, u.dane / "profiles" / "jarvo-web"):
            _log_bledow(dom, [])
        _log_bledow(u.dane / "profiles" / "jarvo", [
            "2026-12-13 10:01:05,123 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-komputer': timeout"])
        os.utime(u.dane / "profiles" / "jarvo" / "logs" / "errors.log", (wpis_utc, wpis_utc))
        assert zc.skanuj_ladowanie(u, start_utc)[0] == [("jarvo", "jarvo-komputer")]

        # 2. Poprzednia brama w UTC+1 (wpis 10:55:00 CET = 09:55:00 UTC), doctor w UTC przy starcie 10:00 UTC
        monkeypatch.setenv("TZ", "UTC")
        if hasattr(time, "tzset"):
            time.tzset()
        przed_utc = dt.datetime(2026, 12, 13, 9, 55, 0, tzinfo=dt.timezone.utc).timestamp()
        _log_bledow(u.dane / "profiles" / "jarvo", [
            "2026-12-13 10:55:00,000 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': timeout"])
        os.utime(u.dane / "profiles" / "jarvo" / "logs" / "errors.log", (przed_utc, przed_utc))
        assert zc.skanuj_ladowanie(u, start_utc)[0] == []

        # 3. Milisekundy i tolerancja 1 s: 09:59:58,999 poza tolerancją, 09:59:59,500 w tolerancji
        t_blisko = dt.datetime(2026, 12, 13, 9, 59, 59, 500000, tzinfo=dt.timezone.utc).timestamp()
        _log_bledow(u.dane / "profiles" / "jarvo", [
            "2026-12-13 09:59:58,999 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-zgody': stary",
            "2026-12-13 09:59:59,500 WARNING hermes_cli.plugins: Failed to load plugin 'jarvo-wiedza': granica",
        ])
        os.utime(u.dane / "profiles" / "jarvo" / "logs" / "errors.log", (t_blisko, t_blisko))
        assert zc.skanuj_ladowanie(u, start_utc)[0] == [("jarvo", "jarvo-wiedza")]
    finally:
        if stary_tz is None:
            monkeypatch.delenv("TZ", raising=False)
        else:
            monkeypatch.setenv("TZ", stary_tz)
        if hasattr(time, "tzset"):
            time.tzset()
