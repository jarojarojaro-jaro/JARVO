"""Budzenie agenta po zmianie zadania (kanban) przez panel HQ zamiast bezpośrednio przez bramę Hermesa (12.12).

Pokrywa wszystkie punkty (a)–(d) i blokadę w bramie Hermesa (Docker: branding/patch_dashboard.py, natywnie:
sesje/plugin/__init__.py):
- (a) tura budzenia idzie na modelu wybranym w rozmowie (np. lokalny qwen4-sc117), a nie na domyślnym modelu profilu,
- (b) tura budzenia jest pracą panelu w tabeli `przebiegi` (widoczna z przyciskiem Stop i zatrzymywana przez Stop),
- (c) wiadomość właściciela ma pierwszeństwo przed budzeniem (w kolejce idzie przed nim, podczas pracy właściciela
      budzenie czeka, a gdy budzenie już trwa, wiadomość właściciela dopisuje się do niego zamiast wisieć w kolejce),
- (d) Reactor widzi aktywny przebieg wątku na modelu lokalnym (tura w toku + praca serwera lokalnego).
"""
from __future__ import annotations

import json
import secrets
import sqlite3
import time
from types import SimpleNamespace
from pathlib import Path

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import atrapa_bramy  # noqa: E402
from conftest import load_script  # noqa: E402

M = SimpleNamespace(**{n: load_script(f"hq/plugin/{p}.py", f"jarvo_test_bp_{n}") for n, p in (
    ("hq_core", "hq_core"), ("ochrona", "ochrona"), ("agenci", "agenci"), ("rozmowy", "rozmowy"),
    ("czytnik", "czytnik"), ("kontekst", "kontekst"), ("wzmianki", "wzmianki"), ("budzenia", "budzenia"),
    ("scalanie", "scalanie"), ("brama", "brama"), ("strumien", "strumien"), ("przebiegi", "przebiegi"),
    ("prace", "prace"), ("karty", "karty"), ("obserwator", "obserwator"), ("tematy", "tematy"), ("lustro", "lustro"),
    ("omp_sesje", "omp_sesje"), ("rozmowcy", "rozmowcy"), ("silnik", "silnik"), ("komendy", "komendy"))})
trasy = load_script("hq/plugin/trasy_rozmow.py", "jarvo_test_bp_trasy")
reaktor_mod = load_script("hq/plugin/reaktor_lokalny.py", "jarvo_test_bp_reaktor")
patch_dash = load_script("branding/patch_dashboard.py", "jarvo_test_bp_patch")
sesje_plugin = load_script("sesje/plugin/__init__.py", "jarvo_test_bp_sesje")
P = "/api/plugins/jarvo-hq"
DO_ZATRZYMANIA = {"wysylanie", "przyjety", "pracuje", "czeka_na_ture", "czeka_na_zgode", "zatrzymywanie"}


def czekaj(warunek, czas: float = 10.0, opis: str = ""):
    koniec = time.monotonic() + czas
    while time.monotonic() < koniec:
        wynik = warunek()
        if wynik:
            return wynik
        time.sleep(0.05)
    raise AssertionError(f"nie doczekałem się: {opis or warunek}")


def _utworz_kanban(sciezka: Path) -> None:
    conn = sqlite3.connect(sciezka)
    conn.executescript(
        "CREATE TABLE IF NOT EXISTS tasks ("
        "  id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, result TEXT, created_at INT);\n"
        "CREATE TABLE IF NOT EXISTS task_events ("
        "  id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT, created_at INT);\n"
        "CREATE TABLE IF NOT EXISTS kanban_notify_subs ("
        "  task_id TEXT, platform TEXT, chat_id TEXT, thread_id TEXT DEFAULT '', notifier_profile TEXT, "
        "  delivery_mode TEXT, created_at INT, last_event_id INT DEFAULT 0);\n"
    )
    conn.commit()
    conn.close()


def _dodaj_zdarzenie_kanbana(
    sciezka: Path,
    *,
    task_id: str,
    title: str,
    assignee: str,
    chat_id: str,
    kind: str = "blocked",
    payload: dict | None = None,
    notifier_profile: str = "jarvo",
    platform: str = "api_server",
    delivery_mode: str = "notify+wake",
) -> None:
    conn = sqlite3.connect(sciezka)
    teraz = int(time.time())
    conn.execute(
        "INSERT OR REPLACE INTO tasks (id, title, assignee, status, result, created_at) VALUES (?, ?, ?, ?, '', ?)",
        (task_id, title, assignee, "blocked" if kind == "blocked" else "done", teraz),
    )
    conn.execute(
        "INSERT OR IGNORE INTO kanban_notify_subs "
        "(task_id, platform, chat_id, thread_id, notifier_profile, delivery_mode, created_at, last_event_id) "
        "VALUES (?, ?, ?, '', ?, ?, ?, 0)",
        (task_id, platform, chat_id, notifier_profile, delivery_mode, teraz),
    )
    conn.execute(
        "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES (?, ?, ?, ?)",
        (task_id, kind, json.dumps(payload or {}), teraz),
    )
    conn.commit()
    conn.close()


class SwiatBudzen:
    def __init__(self, tmp: Path, *, auto_dopisek: bool = True, wybierz_tryb=None, przerwij_lokalny=None):
        self.home = tmp / "data"
        self.jarvo = self.home / "jarvo"
        (self.jarvo / "state").mkdir(parents=True)
        klucze = {"jarvo": secrets.token_hex(8)}
        (self.home / "profiles" / "jarvo").mkdir(parents=True)
        (self.home / "profiles" / "jarvo" / ".env").write_text(f"API_SERVER_KEY={klucze['jarvo']}\n", encoding="utf-8")
        (self.home / "profiles" / "jarvo" / "config.yaml").write_text(
            "model:\n  provider: commandcode\n  default: deepseek/deepseek-v4.1-flash\n", encoding="utf-8"
        )
        atrapa_bramy.baza_profilu(self.home / "profiles" / "jarvo" / "state.db")
        _utworz_kanban(self.home / "kanban.db")
        fleet = tmp / "fleet.json"
        fleet.write_text(json.dumps({"agents": [{"name": "jarvo", "handle": "jarvo", "aliasy": ["jarvo"],
                                                 "short": "Jarvo"}]}), encoding="utf-8")
        (self.jarvo / "state" / "agenci.json").write_text("{}", encoding="utf-8")
        self.agenci = M.agenci.Agenci(fleet, self.jarvo / "state" / "agenci.json", e2e=lambda: True)
        self.brama = atrapa_bramy.AtrapaBramy(self.home, klucze)
        self.hub = M.strumien.Hub(zycie=1.5, ping=0.5)
        self.logi: list[str] = []
        M.przebiegi.Rejestr.auto_dopisek = auto_dopisek
        self.sil = M.silnik.Silnik(
            moduly=M, home=self.home, jarvo_dir=self.jarvo, api_base="http://brama.test",
            agenci=self.agenci, hub=self.hub, log=self.logi.append, limit=8,
            http=httpx.AsyncClient(transport=self.brama.transport()), odstep_odpytania=0.1,
        )
        self.sil.start(czekaj=10)
        assert self.sil.dziala(), self.sil.blad
        if wybierz_tryb is not None:
            self.sil.rejestr.wybierz_tryb = wybierz_tryb
        if przerwij_lokalny is not None:
            self.sil.rejestr.przerwij_lokalny = przerwij_lokalny
        app = FastAPI()
        router = APIRouter(route_class=M.ochrona.Trasa)
        trasy.dolacz(router, m=M, silnik=lambda: self.sil, hub=self.hub, agenci=self.agenci,
                     inbox=self.jarvo / "inbox", log=self.logi.append)
        app.include_router(router, prefix=P)
        self.k = TestClient(app, headers={"X-Jarvo-Request": "1"})

    def zamknij(self):
        self.sil.zamknij()
        self.brama.zamknij()


def _watek_z_sesja(sw: SwiatBudzen, *, model: dict | None = None) -> tuple[str, str]:
    """Tworzy rozmowę i jedną krótką turę, żeby Jarvo miał sesję `jarvo_<wid>_jarvo` w rozmowy.db i state.db."""
    r = sw.k.post(f"{P}/rozmowy", json={"wiadomosc": {"tekst": "jak tam co slychac", "klucz": secrets.token_hex(6)}})
    assert r.status_code == 201, r.text
    wid = r.json()["watek"]["id"]
    pid = r.json()["przebiegi"][0]["id"]
    czekaj(lambda: (sw.sil.db.przebieg(pid) or {}).get("stan") == "gotowe", opis="pierwsza tura")
    sesja_id = sw.sil.db.czlonek(wid, "jarvo")["sesja_id"]
    assert sesja_id and sesja_id.startswith("jarvo_")
    if model is not None:
        sw.sil.db.ustaw_model_czlonka(wid, "jarvo", model)
    return wid, sesja_id


def test_budzenie_po_awarii_zapisu_bez_zmiany_kanbana(tmp_path, monkeypatch):
    monkeypatch.setattr(M.obserwator, "BUDZENIA_PO_BLEDZIE_S", 0.2)   # przerwa po błędzie, krótka w teście
    sw = SwiatBudzen(tmp_path)
    try:
        wid, sid = _watek_z_sesja(sw)
        db = sw.sil.db
        meta = M.obserwator.BUDZENIA_KANBANA_META
        with sqlite3.connect(db.sciezka) as c:
            c.execute(f"""CREATE TRIGGER przerwij BEFORE INSERT ON meta WHEN NEW.klucz='{meta}'
                          BEGIN SELECT RAISE(ABORT, 'brak miejsca'); END""")
        _dodaj_zdarzenie_kanbana(sw.home / "kanban.db", task_id="t_ponow", title="Wynik",
                                assignee="jarvo-web", chat_id=sid)
        czekaj(lambda: any("budzenia kanbana, ponowię" in x for x in sw.logi))
        def budzenia():
            return [p for p in db.przebiegi_watku(wid) if p["lancuch_zrodlo"] == "budzenie"]
        assert not budzenia() and db.meta(meta) is None
        with sqlite3.connect(db.sciezka) as c:
            c.execute("DROP TRIGGER przerwij")
        czekaj(lambda: any(p["stan"] == "gotowe" for p in budzenia()))
        assert json.loads(db.meta(meta))[f"default:t_ponow:{sid}"] == 1
        with pytest.raises(ValueError, match="Kursor"):
            db.dodaj_przebieg(watek_id=wid, agent="jarvo", lancuch_id="kanban:default:t_ponow:1",
                              kursor_budzenia=(meta, f"default:t_ponow:{sid}", 1))
        assert len(budzenia()) == 1 and len(db.przebiegi_watku(wid)) == 2
    finally:
        sw.zamknij()


def test_a_budzenie_idzie_na_modelu_rozmowy_nie_domyslnym_i_bez_trybu_lekkiego(tmp_path):
    """(a) W rozmowie wybrano lokalnego qwen4-sc117: budzenie kanbana idzie na qwen4-sc117 (nie deepseek
    i nie jarvo-lekki), pojawia się na osi jako karta budzenia i nie powtarza się po kolejnym cyklu."""
    wybory_lekkie = []
    sw = SwiatBudzen(tmp_path)
    try:
        wid, sid = _watek_z_sesja(sw, model={"provider": "local-ai", "model": "qwen4-sc117"})
        sw.sil.rejestr.wybierz_tryb = lambda w, ag, m: (wybory_lekkie.append((w, ag)), {"tryb": "lekki"})[1]
        przed = len([x for x in sw.brama.dziennik if x["sciezka"].endswith("/v1/runs")])

        _dodaj_zdarzenie_kanbana(
            sw.home / "kanban.db",
            task_id="t_qwen1",
            title="Sprawdź wynik pracy",
            assignee="jarvo-web",
            chat_id=sid,
            kind="blocked",
            payload={"reason": "potrzebna decyzja"},
        )

        # Panel sam tworzy przebieg budzenia i wysyła POST /v1/runs
        budz = czekaj(
            lambda: next(
                (p for p in sw.sil.db.przebiegi_watku(wid) if p.get("lancuch_zrodlo") == "budzenie"),
                None,
            ),
            opis="przebieg budzenia w rozmowy.db",
        )
        czekaj(lambda: (sw.sil.db.przebieg(budz["id"]) or {}).get("stan") == "gotowe", opis="koniec tury budzenia")

        wysylki = [x for x in sw.brama.dziennik if x["sciezka"].endswith("/v1/runs")][przed:]
        assert len(wysylki) == 1
        cialo = wysylki[0]["cialo"]
        assert cialo["model"] == "qwen4-sc117"
        assert cialo["provider"] == "local-ai"
        assert cialo["session_id"] == sid
        assert cialo["input"].startswith("[kanban] Task t_qwen1 blocked; needs attention.")
        assert wybory_lekkie == []                       # budzenie kanbana nie schodzi do jarvo-lekki

        # Oś czasu pokazuje kartę budzenia (parsowaną przez budzenia.py) i odpowiedź agenta
        os_ = sw.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
        assert any(x.get("rodzaj") == "budzenie" and (x.get("budzenie") or {}).get("task_id") == "t_qwen1" for x in os_)

        # Drugi przebieg obserwatora nie dubluje tego samego zdarzenia (kursor w rozmowy.db meta)
        time.sleep(0.3)
        budzenia_watku = [p for p in sw.sil.db.przebiegi_watku(wid) if p.get("lancuch_zrodlo") == "budzenie"]
        assert len(budzenia_watku) == 1
    finally:
        sw.zamknij()


def test_b_budzenie_widoczne_w_panelu_z_przyciskiem_stop_i_przerwaniem_lokalnym(tmp_path):
    """(b) Budzenie kanbana jest przebiegiem panelu w rozmowy.db (widocznym w migawce wątku ze stanem
    z DO_ZATRZYMANIA = przycisk Stop), a POST /przebiegi/{id}/stop zatrzymuje je i przerywa serwer lokalny."""
    przerwania = []
    sw = SwiatBudzen(tmp_path, przerwij_lokalny=lambda: przerwania.append(1))
    try:
        wid, sid = _watek_z_sesja(sw, model={"provider": "local-ai", "model": "qwen4-sc117"})
        _dodaj_zdarzenie_kanbana(
            sw.home / "kanban.db",
            task_id="t_stop1",
            title="[wolno:8] Długa analiza blokady",
            assignee="jarvo-web",
            chat_id=sid,
            kind="blocked",
        )
        budz = czekaj(
            lambda: next(
                (p for p in sw.sil.db.przebiegi_watku(wid)
                 if p.get("lancuch_zrodlo") == "budzenie" and p["stan"] == "pracuje"),
                None,
            ),
            opis="budzenie w stanie pracuje",
        )
        # Migawka rozmowy dla UI zawiera aktywny przebieg budzenia (przycisk Stop w 33-kompozytor.js / 33-stopka.js)
        migawka = sw.k.get(f"{P}/rozmowy/{wid}").json()
        aktywne_ui = [p for p in migawka["watek"]["przebiegi_aktywne"] if p["id"] == budz["id"] and p["stan"] in DO_ZATRZYMANIA]
        assert len(aktywne_ui) == 1 and aktywne_ui[0]["run_id"]

        # Właściciel klika Stop
        rs = sw.k.post(f"{P}/przebiegi/{budz['id']}/stop")
        assert rs.status_code == 202, rs.text
        czekaj(lambda: (sw.sil.db.przebieg(budz["id"]) or {}).get("stan") == "zatrzymane", opis="stop budzenia")
        assert len(przerwania) >= 1                      # przerwano generowanie w lokalnym serwerze
    finally:
        sw.zamknij()


def test_c_pierwszenstwo_wiadomosci_wlasciciela_przed_budzeniem(tmp_path):
    """(c) Pierwszeństwo właściciela w trzech przypadkach:
    1) w kolejce za zajętą sesją: wiadomość właściciela (nowsza) startuje PRZED budzeniem (starszym),
    2) podczas trwającej tury właściciela: budzenie czeka w kolejce (zajety_agent),
    3) podczas trwającej tury budzenia: wiadomość właściciela dopisuje się (steer) od razu, nie wisi w kolejce(tura)."""
    sw = SwiatBudzen(tmp_path, auto_dopisek=False)
    try:
        wid, sid = _watek_z_sesja(sw, model={"provider": "local-ai", "model": "qwen4-sc117"})

        # Przypadek 1 i 2: trwa tura właściciela [wolno:1.2]; przychodzi budzenie (wcześniej), potem kolejna
        # wiadomość właściciela (później, tryb_kolejki="kolejka"): obie czekają w kolejce, ale po zakończeniu
        # pierwszej tury wiadomość właściciela musi ruszyć PRZED budzeniem!
        r1 = sw.k.post(f"{P}/rozmowy/{wid}/wiadomosci",
                       json={"tekst": "[wolno:1.2] pierwsza tura wlasciciela", "klucz": secrets.token_hex(6), "tryb_kolejki": "czekaj"})
        assert r1.status_code in (200, 201, 202), r1.text
        p_t1 = r1.json()["przebiegi"][0]["id"]
        czekaj(lambda: (sw.sil.db.przebieg(p_t1) or {}).get("stan") == "pracuje", opis="pierwsza tura pracuje")

        _dodaj_zdarzenie_kanbana(
            sw.home / "kanban.db",
            task_id="t_prio1",
            title="Karta czekająca w kolejce",
            assignee="jarvo-web",
            chat_id=sid,
            kind="blocked",
        )
        p_budz = czekaj(
            lambda: next(
                (p for p in sw.sil.db.przebiegi_watku(wid) if p.get("lancuch_zrodlo") == "budzenie"),
                None,
            ),
            opis="budzenie w kolejce za właścicielem",
        )
        assert p_budz["stan"] == "kolejka"

        # Teraz właściciel wysyła drugą wiadomość (późniejszy utworzony_at niż budzenie!)
        r2 = sw.k.post(f"{P}/rozmowy/{wid}/wiadomosci",
                       json={"tekst": "druga pilna wiadomosc wlasciciela", "klucz": secrets.token_hex(6), "tryb_kolejki": "czekaj"})
        assert r2.status_code in (200, 201, 202), r2.text
        p_w2 = r2.json()["przebiegi"][0]["id"]
        assert sw.sil.db.przebieg(p_w2)["utworzony_at"] >= sw.sil.db.przebieg(p_budz["id"])["utworzony_at"]

        # Obie kończą pracę; sprawdzamy kolejność wysyłki do bramy!
        czekaj(lambda: (sw.sil.db.przebieg(p_w2) or {}).get("stan") == "gotowe", opis="koniec drugiej wiadomosci")
        czekaj(lambda: (sw.sil.db.przebieg(p_budz["id"]) or {}).get("stan") == "gotowe", opis="koniec budzenia")
        w2_wys = sw.sil.db.przebieg(p_w2)["wyslany_at"]
        budz_wys = sw.sil.db.przebieg(p_budz["id"])["wyslany_at"]
        assert w2_wys < budz_wys, f"wiadomość właściciela ({w2_wys}) miała ruszyć przed budzeniem ({budz_wys})"

        # Przypadek 3: budzenie już pracuje ([wolno:3]), a właściciel wysyła wiadomość domyślnym trybem (dopisz):
        # wiadomość NIE wisi w kolejka(tura), tylko od razu dopisuje się (/steer) do trwającego przebiegu budzenia!
        _dodaj_zdarzenie_kanbana(
            sw.home / "kanban.db",
            task_id="t_steer1",
            title="[wolno:3] Długie budzenie w trakcie",
            assignee="jarvo-web",
            chat_id=sid,
            kind="blocked",
        )
        p_budz2 = czekaj(
            lambda: next(
                (p for p in sw.sil.db.przebiegi_watku(wid)
                 if p.get("lancuch_zrodlo") == "budzenie" and p["id"] != p_budz["id"] and p["stan"] == "pracuje"),
                None,
            ),
            opis="drugie budzenie pracuje",
        )
        r3 = sw.k.post(f"{P}/rozmowy/{wid}/wiadomosci",
                       json={"tekst": "stop z tym, zrob teraz cos innego", "klucz": secrets.token_hex(6), "tryb_kolejki": "dopisz"})
        assert r3.status_code in (200, 201, 202), r3.text
        p_w3 = r3.json()["przebiegi"][0]
        assert p_w3["stan"] == "dopisany" and p_w3["dopisany_do"] == p_budz2["id"]
        assert p_w3.get("powod") != "tura"               # nigdy nie wisi w „Czeka na swoją kolej”
        steery = [x for x in sw.brama.dziennik if x["sciezka"].endswith("/steer")]
        assert any("stop z tym, zrob teraz cos innego" in str((x.get("cialo") or {}).get("input") or "") for x in steery)
    finally:
        sw.zamknij()


def test_d_reaktor_widzi_aktywna_ture_budzenia_na_modelu_lokalnym(tmp_path):
    """(d) Podczas budzenia kanbana na wybranym lokalnym modelu qwen4-sc117:
    1) panel ma aktywny przebieg wątku (42-reaktor.js: `tura` = true, więc Reactor odpytuje szybko),
    2) zapytanie do bramy idzie na provider=local-ai i model=qwen4-sc117,
    3) lokalny Reactor (reaktor_lokalny.LlamaLog) odczytuje z logu serwera prędkość tego modelu."""
    sw = SwiatBudzen(tmp_path)
    try:
        wid, sid = _watek_z_sesja(sw, model={"provider": "local-ai", "model": "qwen4-sc117"})
        _dodaj_zdarzenie_kanbana(
            sw.home / "kanban.db",
            task_id="t_reak1",
            title="[wolno:2] Zadanie z Reactorem",
            assignee="jarvo-web",
            chat_id=sid,
            kind="completed",
            payload={"summary": "gotowe"},
        )
        budz = czekaj(
            lambda: next(
                (p for p in sw.sil.db.przebiegi_watku(wid)
                 if p.get("lancuch_zrodlo") == "budzenie" and p["stan"] == "pracuje"),
                None,
            ),
            opis="budzenie aktywne",
        )
        # 1) Warunek UI 42-reaktor.js:234 (`Os.doZatrzymania(przebiegi wątku).length > 0`)
        migawka = sw.k.get(f"{P}/rozmowy/{wid}").json()
        tura_reaktora = any(p["watek_id"] == wid and p["stan"] in DO_ZATRZYMANIA for p in migawka["watek"]["przebiegi_aktywne"])
        assert tura_reaktora is True
        # 2) Brama dostała model lokalny rozmowy
        ostatni = [x for x in sw.brama.dziennik if x["sciezka"].endswith("/v1/runs")][-1]["cialo"]
        assert ostatni["provider"] == "local-ai" and ostatni["model"] == "qwen4-sc117"
        # 3) Lokalny Reactor pokazuje pracę modelu (prefill/decode) w trakcie tej tury
        log_serwera = tmp_path / "llama-server.log"
        log_serwera.write_text(
            "srv  load_model: loading model '/models/qwen4-sc117.gguf'\n"
            "slot launch_slot_: id 0 | task 10 | processing task\n"
            "slot update_slots: id 0 | task 10 | prompt processing progress, n_past = 512, n_tokens = 1024, progress = 0.500\n",
            encoding="utf-8",
        )
        ll = reaktor_mod.LlamaLog(log_serwera)
        ll.poll()
        assert ll.model == "qwen4-sc117" and ll.phase == "prefill" and ll.active is True
        sw.k.post(f"{P}/przebiegi/{budz['id']}/stop")
    finally:
        sw.zamknij()


def test_brama_hermesa_pomija_budzenia_panelu_docker_i_natywnie(tmp_path, monkeypatch):
    """Łatka w branding/patch_dashboard.py (kontener) i wtyczka sesje/plugin (natywnie, czysty checkout S12)
    zatrzymują budzenia `api_server` rozmów panelu w bramie Hermesa, a zostawiają Telegram i obce sesje."""
    # Utwórz rozmowy.db ze starą (zaimportowaną) sesją bez prefiksu jarvo_
    dane = tmp_path / "dane"
    db_path = dane / "jarvo" / "state" / "rozmowy.db"
    db_path.parent.mkdir(parents=True)
    db = M.rozmowy.Rozmowy(db_path)
    db.migruj()
    w = db.utworz_watek(tytul="Import")
    db.ustaw_sesje(w["id"], "jarvo", "import_sesja_42")
    db.zamknij()
    monkeypatch.setenv("HERMES_HOME", str(dane))
    monkeypatch.delenv("JARVO_PANEL_BUDZENIA", raising=False)

    # 1) Łatka Docker: branding/patch_dashboard.py:patch_kanban_budzenia
    notifier = tmp_path / "kanban_watchers_notifier.py"
    notifier.write_text(
        "from pathlib import Path\n"
        "from typing import Any, Optional\n\n\n"
        "def _adapter_for_subscription(runner: Any, platform: Any, sub: dict, owner_profile: Optional[str]) -> Any:\n"
        '    """Resolve a durable route without turning a missing secondary bot into primary authority."""\n'
        "    return ('ADAPTER', platform, sub['chat_id'])\n",
        encoding="utf-8",
    )
    patch_dash.patch_kanban_budzenia(notifier)
    patch_dash.patch_kanban_budzenia(notifier)        # idempotentna
    ns: dict = {}
    exec(compile(notifier.read_text(encoding="utf-8"), str(notifier), "exec"), ns)
    fn = ns["_adapter_for_subscription"]
    plat = lambda v: SimpleNamespace(value=v)

    assert fn(None, plat("api_server"), {"chat_id": "jarvo_w1_jarvo"}, "jarvo") is None
    assert fn(None, plat("api_server"), {"chat_id": "import_sesja_42"}, "jarvo") is None
    assert fn(None, plat("telegram"), {"chat_id": "123456"}, "jarvo") == ("ADAPTER", plat("telegram"), "123456")
    assert fn(None, plat("api_server"), {"chat_id": "obcy_klient_99"}, "jarvo") == ("ADAPTER", plat("api_server"), "obcy_klient_99")

    # 2) Wtyczka natywna: sesje/plugin/__init__.py:wycisz_budzenia_panelu
    atrapa_mod = SimpleNamespace(
        _adapter_for_subscription=lambda runner, platform, sub, owner: ("ADAPTER", platform, sub["chat_id"])
    )
    assert sesje_plugin.wycisz_budzenia_panelu(atrapa_mod) is True
    assert sesje_plugin.wycisz_budzenia_panelu(atrapa_mod) is False        # idempotentne
    fn2 = atrapa_mod._adapter_for_subscription
    assert fn2(None, plat("api_server"), {"chat_id": "jarvo_w1_jarvo"}, "jarvo") is None
    assert fn2(None, plat("api_server"), {"chat_id": "import_sesja_42"}, "jarvo") is None
    assert fn2(None, plat("telegram"), {"chat_id": "123456"}, "jarvo") == ("ADAPTER", plat("telegram"), "123456")
    assert fn2(None, plat("api_server"), {"chat_id": "obcy_klient_99"}, "jarvo") == ("ADAPTER", plat("api_server"), "obcy_klient_99")

    # Wyłącznik awaryjny JARVO_PANEL_BUDZENIA=0 przywraca domyślne zachowanie Hermesa
    monkeypatch.setenv("JARVO_PANEL_BUDZENIA", "0")
    assert fn(None, plat("api_server"), {"chat_id": "jarvo_w1_jarvo"}, "jarvo") is not None
    assert fn2(None, plat("api_server"), {"chat_id": "jarvo_w1_jarvo"}, "jarvo") is not None
