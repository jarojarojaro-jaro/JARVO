"""Skrzynki sesji zewnętrznych: „… gpu” od właściciela trafia do skrzynki sesji zamiast do Jarva."""

import asyncio
import importlib.util
import json
from pathlib import Path
from types import SimpleNamespace

REPO = Path(__file__).resolve().parents[1]


def load():
    spec = importlib.util.spec_from_file_location("jarvo_sesje_t", REPO / "sesje" / "plugin" / "__init__.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class Brama:
    def __init__(self, dozwolony=True):
        self.wyslane = []
        self.dozwolony = dozwolony
        brama = self

        class Adapter:
            async def send(self, chat_id, tekst):
                brama.wyslane.append((chat_id, tekst))

        self.adapter = Adapter()

    def _is_user_authorized_for_source(self, _zrodlo):
        return self.dozwolony

    def _delivery_adapter_for(self, _zrodlo):
        return self.adapter


def ustaw(tmp_path, monkeypatch):
    dane = tmp_path / "dane"
    (dane / "jarvo" / "konfig").mkdir(parents=True)
    skrzynka = tmp_path / "kernel" / "skrzynka"
    (dane / "jarvo" / "konfig" / "sesje.json").write_text(
        json.dumps({"GPU": {"nazwa": "Kernel", "skrzynka": str(skrzynka)}}), encoding="utf-8")
    monkeypatch.setenv("HERMES_HOME", str(dane))
    return skrzynka


def zdarzenie(tekst, mid="41", media=()):
    return SimpleNamespace(text=tekst, internal=False, message_id=mid, media_urls=list(media), reply_to_text=None,
                           source=SimpleNamespace(chat_id="777", platform="telegram"))


def test_rozpoznaje_tylko_ostatnie_slowo():
    s = load()
    dopiski = {"gpu": {}}
    assert s.rozpoznaj("https://x.com/a/status/1 ciekawe gpu", dopiski) == ("gpu", "https://x.com/a/status/1 ciekawe")
    assert s.rozpoznaj("zobacz to, GPU.", dopiski) == ("gpu", "zobacz to")
    assert s.rozpoznaj("gpu", dopiski) == ("gpu", "")
    assert s.rozpoznaj("nowe gpu od nvidii, co myślisz", dopiski) is None      # słowo w środku: zwykła rozmowa
    assert s.rozpoznaj("kup gpus", dopiski) is None


def test_wiadomosc_z_dopiskiem_idzie_do_skrzynki_raz(tmp_path, monkeypatch):
    s = load()
    skrzynka = ustaw(tmp_path, monkeypatch)
    zdjecie = tmp_path / "zdj.jpg"
    zdjecie.write_bytes(b"\xff\xd8")
    brama = Brama()
    ev = zdarzenie("https://x.com/a/status/1 to dla nas? gpu", media=[zdjecie])
    wynik = asyncio.run(s.przechwyc(event=ev, gateway=brama))
    assert wynik["action"] == "skip"
    pliki = list((skrzynka / "nowe").glob("*.json"))
    assert len(pliki) == 1
    wpis = json.loads(pliki[0].read_text(encoding="utf-8"))
    assert wpis["tekst"] == "https://x.com/a/status/1 to dla nas?" and wpis["nazwa"] == "Kernel"
    assert Path(wpis["media"][0]).read_bytes() == b"\xff\xd8"           # kopia: plik Hermesa może zniknąć
    assert brama.wyslane == [("777", "📥 Kernel: przyjąłem, analizuję.")]
    # ten sam event drugi raz (druga rejestracja wtyczki, ponowienie): bez drugiego pliku i potwierdzenia
    assert asyncio.run(s.przechwyc(event=ev, gateway=brama))["action"] == "skip"
    assert len(list((skrzynka / "nowe").glob("*.json"))) == 1 and len(brama.wyslane) == 1


def test_obcy_nadawca_i_zwykla_wiadomosc_ida_do_jarva(tmp_path, monkeypatch):
    s = load()
    skrzynka = ustaw(tmp_path, monkeypatch)
    assert asyncio.run(s.przechwyc(event=zdarzenie("link gpu"), gateway=Brama(dozwolony=False))) is None
    assert asyncio.run(s.przechwyc(event=zdarzenie("co nowego w briefie?", mid="42"), gateway=Brama())) is None
    assert not (skrzynka / "nowe").exists()


def test_bez_konfiguracji_nic_nie_przechwytuje(tmp_path, monkeypatch):
    s = load()
    monkeypatch.setenv("HERMES_HOME", str(tmp_path / "pusto"))
    assert asyncio.run(s.przechwyc(event=zdarzenie("link gpu"), gateway=Brama())) is None


def test_dlugi_tekst_dzielony_po_liniach():
    from jarvo.wiedza_cli import kawalki_wiadomosci
    tekst = "\n".join(f"wiersz {i:03d} " + "x" * 90 for i in range(100))
    czesci = kawalki_wiadomosci(tekst, limit=1000)
    assert all(len(c) <= 1000 for c in czesci) and "\n".join(czesci) == tekst
    assert kawalki_wiadomosci("a" * 2500, limit=1000) == ["a" * 1000, "a" * 1000, "a" * 500]


class AdapterHermesa:
    """Jak gateway/platforms/base.py: obsługa wiadomości do zajętej rozmowy ustawiana przez set_busy_session_handler."""
    def __init__(self):
        self.do_jarva = []

        async def hermes(event, session_key):           # obsługa Hermesa: wiadomość trafia do trwającej tury Jarva
            self.do_jarva.append(event.text)
            return True
        self._busy_session_handler = hermes

    def set_busy_session_handler(self, handler):
        self._busy_session_handler = handler


def test_dopisek_do_zajetej_rozmowy_idzie_do_skrzynki(tmp_path, monkeypatch):
    """14.11: Jarvo był w trakcie tury, a trzy linki „… gpu” poszły do niego, bo zajęta rozmowa omija pre_gateway_dispatch."""
    s = load()
    skrzynka = ustaw(tmp_path, monkeypatch)
    brama = Brama()
    adapter = AdapterHermesa()
    brama.adapters = {"telegram": adapter}
    assert asyncio.run(s.hak_bramy(event=zdarzenie("cześć", mid="1"), gateway=brama)) is None
    asyncio.run(s.hak_bramy(event=zdarzenie("drugie", mid="2"), gateway=brama))   # bez drugiego owinięcia
    obsluga = adapter._busy_session_handler
    assert asyncio.run(obsluga(zdarzenie("https://x.com/a/status/1 gpu", mid="3"), "sesja")) is True
    assert asyncio.run(obsluga(zdarzenie("a to do Jarva", mid="4"), "sesja")) is True
    assert adapter.do_jarva == ["a to do Jarva"]
    assert len(list((skrzynka / "nowe").glob("*.json"))) == 1 and len(brama.wyslane) == 1


# -- grupa „Jarvo HQ”: wykrycie grupy, wątek Kernela, dopisek profilu (karta kanbana)

class BramaGrupy(Brama):
    """Jak Brama, ale adapter przyjmuje metadata (wątek grupy), jak plugins/platforms/telegram/adapter.py send."""
    def __init__(self, dozwolony=True):
        super().__init__(dozwolony)
        brama = self

        class Adapter:
            async def send(self, chat_id, tekst, metadata=None):
                brama.wyslane.append((chat_id, tekst, (metadata or {}).get("thread_id")))

        self.adapter = Adapter()


GRUPA = "-1001234567890"


def w_grupie(tekst, watek="7", temat=None, mid="51", nazwa_grupy="Jarvo HQ"):
    """Event z supergrupy z tematami jak adapter Telegrama Hermesa: chat_type "group", thread_id, raw_message (PTB)."""
    odpowiedz = SimpleNamespace(forum_topic_created=SimpleNamespace(name=temat)) if temat else None
    surowa = SimpleNamespace(chat=SimpleNamespace(id=int(GRUPA), title=nazwa_grupy, is_forum=True),
                             reply_to_message=odpowiedz, forum_topic_created=None, forum_topic_edited=None)
    return SimpleNamespace(text=tekst, internal=False, message_id=mid, media_urls=[], reply_to_text=None,
                           raw_message=surowa,
                           source=SimpleNamespace(chat_id=GRUPA, chat_type="group", thread_id=watek, chat_name=nazwa_grupy,
                                                  chat_topic=None, platform="telegram"))


def konfig_sesji(tmp_path, monkeypatch, wpisy):
    dane = tmp_path / "dane"
    (dane / "jarvo" / "konfig").mkdir(parents=True, exist_ok=True)
    (dane / "jarvo" / "konfig" / "sesje.json").write_text(json.dumps(wpisy), encoding="utf-8")
    monkeypatch.setenv("HERMES_HOME", str(dane / "profiles" / "jarvo"))       # zakres profilu trasy
    return dane


def test_wiadomosc_w_grupie_zapisuje_grupe_i_watek_a_idzie_dalej(tmp_path, monkeypatch):
    s = load()
    dane = konfig_sesji(tmp_path, monkeypatch, {})
    brama = BramaGrupy()
    assert asyncio.run(s.przechwyc(event=w_grupie("co u was?", temat="Sherlock"), gateway=brama)) is None
    plik = dane / "jarvo" / "state" / "telegram-grupy.json"
    grupa = json.loads(plik.read_text(encoding="utf-8"))["grupy"][GRUPA]
    assert grupa["nazwa"] == "Jarvo HQ" and grupa["forum"] is True and grupa["watki"]["7"]["nazwa"] == "Sherlock"
    mtime = plik.stat().st_mtime_ns
    assert s.zapamietaj_grupe(w_grupie("drugie", temat="Sherlock", mid="52"), dane) is False      # bez zmian: bez zapisu
    assert plik.stat().st_mtime_ns == mtime
    assert s.zapamietaj_grupe(w_grupie("ogólne", watek="1", mid="53"), dane) is True
    assert json.loads(plik.read_text(encoding="utf-8"))["grupy"][GRUPA]["watki"]["1"]["nazwa"] == "General"
    # obcy w grupie: nic nie zapisuje, wiadomość idzie zwykłą drogą
    asyncio.run(s.przechwyc(event=w_grupie("spam", watek="9", temat="Obcy", mid="54"), gateway=BramaGrupy(dozwolony=False)))
    assert "9" not in json.loads(plik.read_text(encoding="utf-8"))["grupy"][GRUPA]["watki"]
    assert brama.wyslane == []


def test_start_w_watku_zapisuje_potwierdza_i_zleca_watki_operatorowi(tmp_path, monkeypatch):
    """Instalacja z inżynierem floty (plik zleceń DLA-CLAUDE.md istnieje): „start” nie budzi Jarva i nie każe
    właścicielowi nic uruchamiać (14.11: „uruchom na serwerze: jarvo telegram tematy”): bot potwierdza, a zlecenie
    wątków idzie do pliku zleceń, jedno na grupę."""
    s = load()
    dane = konfig_sesji(tmp_path, monkeypatch, {})
    (dane / "jarvo" / "missions").mkdir(parents=True, exist_ok=True)
    (dane / "jarvo" / "missions" / "DLA-CLAUDE.md").write_text("# Zlecenia dla Claude Code\n", encoding="utf-8")
    brama = BramaGrupy()
    wynik = asyncio.run(s.przechwyc(event=w_grupie("Start", watek="12", temat="Kernel", mid="60"), gateway=brama))
    assert wynik["action"] == "skip"
    assert brama.wyslane[0][0] == GRUPA and brama.wyslane[0][2] == "12" and "„Kernel”" in brama.wyslane[0][1]
    assert "jarvo " not in brama.wyslane[0][1] and "uruchom" not in brama.wyslane[0][1]
    assert json.loads((dane / "jarvo" / "state" / "telegram-grupy.json").read_text(encoding="utf-8"))[
        "grupy"][GRUPA]["watki"]["12"]["nazwa"] == "Kernel"
    zlecenia = dane / "jarvo" / "missions" / "DLA-CLAUDE.md"
    asyncio.run(s.przechwyc(event=w_grupie("start", watek="1", mid="61"), gateway=brama))     # drugi „start”: bez drugiego
    otwarte = [l for l in zlecenia.read_text(encoding="utf-8").splitlines() if l.startswith("- [ ]")]
    assert len(otwarte) == 1 and f"jarvo telegram tematy --grupa {GRUPA}" in otwarte[0]
    assert s.zlec_tematy(GRUPA, {"gpu": {"nazwa": "Kernel", "czat": GRUPA, "watek": "12"}}, dane) is False  # wątki są


def test_start_bez_pliku_zlecen_mowi_wlascicielowi_polecenie(tmp_path, monkeypatch):
    """30.11, instalacja bez inżyniera floty: bot nie zakłada pliku zleceń i nie odsyła do operatora, którego tam nie
    ma, tylko mówi właścicielowi, jakie polecenie założy wątki."""
    s = load()
    dane = konfig_sesji(tmp_path, monkeypatch, {})
    brama = BramaGrupy()
    wynik = asyncio.run(s.przechwyc(event=w_grupie("Start", watek="12", temat="Kernel", mid="60"), gateway=brama))
    assert wynik["action"] == "skip"
    assert "„Kernel”" in brama.wyslane[0][1] and "`jarvo telegram tematy`" in brama.wyslane[0][1]
    assert "operator" not in brama.wyslane[0][1].lower()
    assert not (dane / "jarvo" / "missions" / "DLA-CLAUDE.md").exists()
    assert s.zlec_tematy(GRUPA, {}, dane) is False


def test_wiadomosc_w_watku_kernela_idzie_do_skrzynki_bez_dopisku(tmp_path, monkeypatch):
    s = load()
    skrzynka = tmp_path / "kernel" / "skrzynka"
    konfig_sesji(tmp_path, monkeypatch, {"gpu": {"nazwa": "Kernel", "skrzynka": str(skrzynka), "czat": GRUPA, "watek": "12"}})
    brama = BramaGrupy()
    assert asyncio.run(s.przechwyc(event=w_grupie("https://x.com/a/status/9 zobacz", watek="12", mid="70"),
                                   gateway=brama))["action"] == "skip"
    wpis = json.loads(next((skrzynka / "nowe").glob("*.json")).read_text(encoding="utf-8"))
    assert wpis["tekst"] == "https://x.com/a/status/9 zobacz" and wpis["dopisek"] == "gpu"
    assert wpis["chat_id"] == GRUPA and wpis["watek"] == "12"
    assert brama.wyslane == [(GRUPA, "📥 Kernel: przyjąłem, analizuję.", "12")]
    # inny wątek tej grupy bez dopisku: zwykła droga (Jarvo / agent wątku)
    assert asyncio.run(s.przechwyc(event=w_grupie("a to dla Jarva", watek="1", mid="71"), gateway=brama)) is None
    # DM z dopiskiem „gpu” (17.11: DM tylko wejściem zapasowym): skrzynka, odpowiedź Kernela w jego wątku, nie w DM;
    # potwierdzenie w DM mówi, gdzie szukać odpowiedzi
    assert asyncio.run(s.przechwyc(event=zdarzenie("link gpu", mid="72"), gateway=brama))["action"] == "skip"
    wpisy = {w["message_id"]: w for w in (json.loads(p.read_text(encoding="utf-8"))
                                          for p in (skrzynka / "nowe").glob("*.json"))}
    assert (wpisy["72"]["chat_id"], wpisy["72"]["watek"]) == (GRUPA, "12")
    assert (wpisy["72"]["zrodlo_chat_id"], wpisy["72"]["zrodlo_watek"]) == ("777", "")
    assert (wpisy["70"]["zrodlo_chat_id"], wpisy["70"]["zrodlo_watek"]) == (GRUPA, "12")
    assert brama.wyslane[-1] == ("777", "📥 Kernel: przyjąłem, analizuję (w kolejce: 2). Odpowiedź w temacie KERNEL.",
                                 None)


def test_dopisek_dev_zaklada_karte_dla_profilu(tmp_path, monkeypatch):
    s = load()
    konfig_sesji(tmp_path, monkeypatch, {"dev": {"nazwa": "Sklep", "profil": "jarvo-sklep"}})
    karty = []

    def zaloz(profil, tytul, tresc, klucz):
        karty.append({"profil": profil, "tytul": tytul, "tresc": tresc, "klucz": klucz})
        return "t_abc123"

    monkeypatch.setattr(s, "zaloz_karte", zaloz)
    brama = Brama()
    tekst = "Dodaj eksport CSV do raportu kosztów w panelu, z filtrem dat i sumą na końcu dev"
    assert asyncio.run(s.przechwyc(event=zdarzenie(tekst, mid="80"), gateway=brama))["action"] == "skip"
    assert asyncio.run(s.przechwyc(event=zdarzenie(tekst, mid="80"), gateway=brama))["action"] == "skip"   # ponowienie
    assert len(karty) == 1
    k = karty[0]
    assert k["profil"] == "jarvo-sklep" and k["klucz"] == "telegram:777:80"
    assert k["tytul"] == "Dodaj eksport CSV do raportu kosztów w panelu, z filtrem…"
    assert k["tresc"] == ("Dodaj eksport CSV do raportu kosztów w panelu, z filtrem dat i sumą na końcu\n\n"
                          "— od właściciela przez Telegram, dopisek dev")
    assert brama.wyslane == [("777", "📥 Sklep: przyjąłem, karta t_abc123.")]


def test_temat_profilu_to_rozmowa_z_brama(tmp_path, monkeypatch):
    """D6 (17.11): temat JARODEV = rozmowa z bramą profilu jarvo-jarodev; hak nic nie robi (bez karty, bez
    potwierdzenia), a dopisek „… dev” spoza tematu dalej zakłada kartę."""
    s = load()
    konfig_sesji(tmp_path, monkeypatch, {"dev": {"nazwa": "Jarodev", "profil": "jarvo-jarodev", "czat": GRUPA, "watek": "15"}})
    assert s.konfiguracja()["dev"] == {"nazwa": "Jarodev", "profil": "jarvo-jarodev", "czat": GRUPA, "watek": "15"}
    karty = []
    monkeypatch.setattr(s, "zaloz_karte", lambda *a: karty.append(a) or "t_1")
    brama = BramaGrupy()
    assert asyncio.run(s.przechwyc(event=w_grupie("popraw testy panelu", watek="15", mid="90"), gateway=brama)) is None
    assert asyncio.run(s.przechwyc(event=w_grupie("a to z dopiskiem dev", watek="15", mid="91"), gateway=brama)) is None
    assert karty == [] and brama.wyslane == []
    assert asyncio.run(s.przechwyc(event=zdarzenie("zrób to dev", mid="92"), gateway=brama))["action"] == "skip"
    assert len(karty) == 1


def test_karta_przez_api_kanbana_hermesa(monkeypatch):
    """zaloz_karte woła hermes_cli.kanban_db.create_task jak narzędzie kanban_create (atrapa modułów Hermesa)."""
    import sys
    import contextlib
    import types
    s = load()
    wolania = []
    kb = types.ModuleType("hermes_cli.kanban_db")
    kb.create_task = lambda conn, **kw: wolania.append((conn, kw)) or "t_42"
    kbc = types.ModuleType("hermes_cli.kanban_db_connect")
    kbc.connect_closing = contextlib.contextmanager(lambda board=None: (yield "polaczenie"))
    pakiet = types.ModuleType("hermes_cli")
    pakiet.kanban_db, pakiet.kanban_db_connect = kb, kbc
    for nazwa, mod in (("hermes_cli", pakiet), ("hermes_cli.kanban_db", kb), ("hermes_cli.kanban_db_connect", kbc)):
        monkeypatch.setitem(sys.modules, nazwa, mod)
    assert s.zaloz_karte("jarvo-sklep", "Tytuł", "Treść", "telegram:1:2") == "t_42"
    assert wolania == [("polaczenie", {"title": "Tytuł", "body": "Treść", "assignee": "jarvo-sklep",
                                       "created_by": "user", "idempotency_key": "telegram:1:2"})]


def test_nieudana_karta_idzie_do_jarva_i_mozna_ponowic(tmp_path, monkeypatch):
    s = load()
    konfig_sesji(tmp_path, monkeypatch, {"dev": {"nazwa": "Sklep", "profil": "jarvo-sklep"}})
    monkeypatch.setattr(s, "zaloz_karte", lambda *a: (_ for _ in ()).throw(RuntimeError("kanban zajęty")))
    assert asyncio.run(s.przechwyc(event=zdarzenie("napraw build dev", mid="90"), gateway=Brama())) is None
    monkeypatch.setattr(s, "zaloz_karte", lambda *a: "t_1")
    assert asyncio.run(s.przechwyc(event=zdarzenie("napraw build dev", mid="90"), gateway=Brama()))["action"] == "skip"


def test_wlacz_strumien_panelu_wysyla_mysl_i_tool_generating(monkeypatch):
    """Wtyczka jarvo-sesje owija `_execute_run` i `_run_agent_sync` w api_server_runs: delty myślenia
    (`reasoning.delta`) i start argumentów narzędzia (`tool.generating`) trafiają do kolejki SSE przebiegu."""
    import types
    s = load()
    monkeypatch.setattr(s, "MYSL_KOALESCENCJA_S", 0.05)

    class _Run:
        def __init__(self, rid):
            self.run_id = rid
            self.queue = asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    class _Adapter:
        def __init__(self, run):
            self._run_streams = {run.run_id: run.queue}

    mod = types.SimpleNamespace()
    wczesniejsze = {"r": [], "t": [], "s": []}

    def _run_agent_sync(_adapter, _run, agent, _approval, *, _api_server=None):
        agent.reasoning_callback("Najpierw ")
        agent.reasoning_callback("sprawdzam ")
        agent.reasoning_callback("pliki.")
        agent.tool_gen_callback("write_file")
        agent.reasoning_callback("Potem piszę odpowiedź.")
        agent.stream_delta_callback("Gotowe.")
        return {"final_response": "Gotowe."}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        loop = asyncio.get_running_loop()
        agent = SimpleNamespace(
            reasoning_callback=lambda t: wczesniejsze["r"].append(t),
            tool_gen_callback=lambda n: wczesniejsze["t"].append(n),
            stream_delta_callback=lambda d: (
                wczesniejsze["s"].append(d),
                loop.call_soon_threadsafe(run.put_event, {"event": "message.delta", "delta": d}),
            ),
            tool_progress_callback=None,
        )
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run = _execute_run
    mod._run_agent_sync = _run_agent_sync

    assert s.wlacz_strumien_panelu(mod) is True
    assert s.wlacz_strumien_panelu(mod) is False        # idempotentne

    async def _uruchom():
        run = _Run("run_abc")
        adapter = _Adapter(run)
        await mod._execute_run(adapter, run)
        await asyncio.sleep(0)
        zdarzenia = []
        while not run.queue.empty():
            zdarzenia.append(run.queue.get_nowait())
        return zdarzenia

    zdarzenia = asyncio.run(_uruchom())
    typy = [(e["event"], e.get("delta") or e.get("tool")) for e in zdarzenia]
    # pierwsza delta od razu, kolejne sklejone przed tool.generating, przed message.delta też fluszowane
    assert typy[0] == ("reasoning.delta", "Najpierw ")
    assert ("reasoning.delta", "sprawdzam pliki.") in typy
    idx_gen = typy.index(("tool.generating", "write_file"))
    idx_txt = typy.index(("message.delta", "Gotowe."))
    assert typy.index(("reasoning.delta", "sprawdzam pliki.")) < idx_gen
    assert typy.index(("reasoning.delta", "Potem piszę odpowiedź.")) < idx_txt
    assert wczesniejsze == {"r": ["Najpierw ", "sprawdzam ", "pliki.", "Potem piszę odpowiedź."],
                            "t": ["write_file"], "s": ["Gotowe."]}
    assert s._PETLE_PRZEBIEGOW == {}


def _kawalki(tekst: str, rozmiary: tuple[int, ...]):
    i = k = 0
    while i < len(tekst):
        n = rozmiary[k % len(rozmiary)]
        yield tekst[i:i + n]
        i, k = i + n, k + 1


def test_argumenty_na_zywo_odczytuja_kod_z_kazdego_podzialu_json():
    """Kod z argumentów narzędzia przy dowolnym podziale tekstu JSON na kawałki: ucieczki (także \\u i pary zastępcze
    rozdzielone między kawałki), polskie znaki, cudzysłowy, klucz kodu w zagnieżdżonym obiekcie pominięty."""
    s = load()
    kod = 'linia "1"\n\tC:\\ścieżka\\plik\\n 😀 \u2028 koniec\\'
    przypadki = [
        ({"path": "gra/index.html", "content": kod, "extra": {"content": "nie"}}, kod, "gra/index.html"),
        ({"content": kod, "path": "a.txt"}, kod, "a.txt"),
        ({"mode": "replace", "path": "a.py", "old_string": "x = 1", "new_string": kod}, kod, "a.py"),
        ({"files": [{"content": "nie", "path": "nie"}], "content": "tak"}, "tak", None),
        ({"content": kod, "new_string": "drugi klucz nie miesza"}, kod, None),
    ]
    for args, oczekiwany, sciezka in przypadki:
        for ascii_ in (True, False):
            tekst = json.dumps(args, ensure_ascii=ascii_)
            for rozmiary in ((1,), (2,), (3, 1, 7), (5, 11, 2), (len(tekst),)):
                p = s.ArgumentyNaZywo()
                assert "".join(p.karm(c) for c in _kawalki(tekst, rozmiary)) == oczekiwany, (args, ascii_, rozmiary)
                assert p.sciezka == sciezka


def test_kod_z_argumentow_i_tempo_tury_ida_do_strumienia_raz_i_po_starcie_kroku(monkeypatch):
    """Akumulator głównej pętli oddaje każdy kawałek argumentów raz (kopia Relay ma oryginalną klasę), kod idzie
    po `tool.generating`, cały przed `tool.started`; `run.tempo` liczy tokeny zakończonych wywołań z bieżącymi
    kawałkami. Agent bez odbiorcy (inne kanały) nic nie wysyła."""
    import types
    s = load()
    monkeypatch.setattr(s, "TEMPO_ODSTEP_S", 0.0)

    class Akum:                                            # kształt `_ToolCallAccumulator` Hermesa
        def __init__(self):
            self.acc, self._notified, self._active_slot_by_idx = {}, set(), {}

        def feed(self, d):
            idx = self._active_slot_by_idx.setdefault(d.index or 0, d.index or 0)
            e = self.acc.setdefault(idx, {"function": {"name": "", "arguments": ""}})
            if d.function.name:
                e["function"]["name"] = d.function.name
            if d.function.arguments:
                e["function"]["arguments"] += d.function.arguments
            if e["function"]["name"] and idx not in self._notified:
                self._notified.add(idx)
                return e["function"]["name"]
            return None

    cch = types.SimpleNamespace(_ToolCallAccumulator=Akum)
    kopia_relay = []

    class Wolanie:
        def __init__(self, agent):
            self.agent = agent

        def _call_chat_completions(self, delty):
            import time as _t
            glowny, relay = cch._ToolCallAccumulator(), Akum()     # relay: klasa zaimportowana po nazwie
            for i, d in enumerate(delty):
                if i and i % 40 == 0:
                    _t.sleep(0.01)                                 # model pisze w tempie: kilka paczek kodu
                relay.feed(d)
                nazwa = glowny.feed(d)
                if nazwa:
                    self.agent.tool_gen_callback(nazwa)
            kopia_relay.append(relay.acc[0]["function"]["arguments"])
            return glowny.acc

    cch._StreamingCall = Wolanie
    assert s.wlacz_argumenty_na_zywo(cch) is True
    assert s.wlacz_argumenty_na_zywo(cch) is False

    kod = "<html>\n" + "".join(f"<p>{i} ąę</p>\n" for i in range(200)) + "</html>"
    tekst = json.dumps({"path": "gra/index.html", "content": kod})
    delty = [SimpleNamespace(index=0, function=SimpleNamespace(name="write_file", arguments=""))]
    delty += [SimpleNamespace(index=0, function=SimpleNamespace(name=None, arguments=c)) for c in _kawalki(tekst, (3, 9, 1))]

    class _Run:
        def __init__(self):
            self.run_id, self.queue = "run_k", asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    mod = types.SimpleNamespace()

    def _run_agent_sync(_adapter, run, agent, _approval, *, _api_server=None):
        Wolanie(agent)._call_chat_completions(delty)
        agent.session_completion_tokens += 700             # usage zakończonego wywołania
        agent.tool_progress_callback("tool.started", "write_file")
        for _ in range(5):
            agent.stream_delta_callback("x")
        Wolanie(SimpleNamespace(tool_gen_callback=lambda n: None))._call_chat_completions(delty[:3])  # inny kanał
        return {"final_response": "x"}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        loop = asyncio.get_running_loop()
        agent = SimpleNamespace(reasoning_callback=None, tool_gen_callback=None, session_completion_tokens=50,
                                stream_delta_callback=lambda d: None,
                                tool_progress_callback=lambda *a: loop.call_soon_threadsafe(
                                    run.put_event, {"event": a[0], "tool": a[1]}))
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run, mod._run_agent_sync = _execute_run, _run_agent_sync
    s.wlacz_strumien_panelu(mod)

    async def _uruchom():
        run = _Run()
        await mod._execute_run(SimpleNamespace(_run_streams={run.run_id: run.queue}), run)
        await asyncio.sleep(0.05)
        return [run.queue.get_nowait() for _ in range(run.queue.qsize())]

    zd = asyncio.run(_uruchom())
    typy = [e["event"] for e in zd]
    args = [e for e in zd if e["event"] == "tool.args"]
    assert typy.index("tool.generating") < typy.index("tool.args")
    assert max(i for i, t in enumerate(typy) if t == "tool.args") < typy.index("tool.started")
    assert "".join(e["delta"] for e in args) == kod and len(args) >= 2
    assert {e["slot"] for e in args} == {args[0]["slot"]} and {e["tool"] for e in args} == {"write_file"}
    assert args[0]["path"] == "gra/index.html" and all("path" not in e for e in args[1:])
    assert kopia_relay[0] == tekst                                  # Relay składa swoje, panel dostał kawałki raz
    tempo = [e for e in zd if e["event"] == "run.tempo"]
    assert tempo and tempo[-1]["tokeny"] == 700 + 5 and all(e["tps"] > 0 for e in tempo)


def test_straznik_petli_przerywa_ture_raz_a_zwykly_dlugi_tekst_zostaje(monkeypatch):
    """12.12 (post o Qwen4: te same zdania i „Actually…” do końca okna): Hermes sprawdza powtórzenia tylko przy
    ucięciu odpowiedzi, a serwer lokalny bez `max_tokens` liczy do końca okna. Pętla w myśli przerywa turę raz
    i daje `run.petla`; długi kod i tekst z różnymi liniami (także podobnymi) nie są pętlą."""
    import importlib.util as iu
    import types
    s = load()
    rg = Path("/home/jaro/.local/share/jarvo/program/hermes/f97608f178d1/agent/repetition_guard.py")
    if rg.is_file():                                   # miara Hermesa, gdy jest checkout (na serwerze)
        spec = iu.spec_from_file_location("hermes_repetition_guard_t", rg)
        mod = iu.module_from_spec(spec)
        spec.loader.exec_module(mod)
        miara = mod.is_runaway_repetition
        petla = "Actually, wait. Let me reconsider whether the loop is correct here.\n" * 200
        kod = "".join(f'  <div class="cell" data-i="{i}">#........#</div>\n' for i in range(400))
        mapa = "".join("#" + "".join(".#c~"[(i * 7 + j * j) % 4] for j in range(30)) + "#\n" for i in range(400))
        dwa_wiersze = "".join(("#" + "." * 30 + "#\n") if i % 3 else ("#" + "." * 14 + "c" + "." * 15 + "#\n")
                              for i in range(400))
        assert s.petla_powtorzen(petla[-s.PETLA_OKNO:], miara) is True
        assert s.petla_powtorzen(dwa_wiersze[-s.PETLA_OKNO:], miara) is True   # 2 wiersze na zmianę przez 8 tys. znaków
        assert s.petla_powtorzen(kod[-s.PETLA_OKNO:], miara) is False
        assert s.petla_powtorzen(mapa[-s.PETLA_OKNO:], miara) is False          # mapa poziomu z różnymi wierszami
    monkeypatch.setattr(s, "_miara_petli", lambda: (lambda t: len(set(t.split("\n"))) < 5))

    class _Run:
        def __init__(self):
            self.run_id, self.queue = "run_p", asyncio.Queue()

        def put_event(self, ev):
            self.queue.put_nowait(ev)

    przerwania = []
    mod = types.SimpleNamespace()

    def _run_agent_sync(_adapter, run, agent, _approval, *, _api_server=None):
        for _ in range(400):
            agent.reasoning_callback("Actually, wait. Let me reconsider.\n")
        for i in range(600):
            agent.stream_delta_callback(f"wiersz {i}: inna treść\n")
        return {"final_response": "x"}, {}, {}

    async def _execute_run(adapter, run, *, _api_server=None):
        agent = SimpleNamespace(reasoning_callback=None, tool_gen_callback=None, tool_progress_callback=None,
                                stream_delta_callback=lambda d: None, interrupt=lambda *a, **k: przerwania.append(1))
        return await asyncio.to_thread(mod._run_agent_sync, adapter, run, agent, None, _api_server=_api_server)

    mod._execute_run, mod._run_agent_sync = _execute_run, _run_agent_sync
    s.wlacz_strumien_panelu(mod)

    async def _uruchom():
        run = _Run()
        await mod._execute_run(SimpleNamespace(_run_streams={run.run_id: run.queue}), run)
        await asyncio.sleep(0.05)
        return [run.queue.get_nowait() for _ in range(run.queue.qsize())]

    zd = asyncio.run(_uruchom())
    petle = [e for e in zd if e["event"] == "run.petla"]
    assert przerwania == [1] and len(petle) == 1 and petle[0]["gdzie"] == "mysl"
    assert "Actually" in petle[0]["probka"]


def test_cele_delegacji_zapisane_obok_manifestu(tmp_path, monkeypatch):
    """Hak po delegate_task zapisuje pełne cele i konteksty w katalogu delegacji (manifest Hermesa ucina cel do 300
    znaków, a panel z nich robi wyróżniki wierszy podagentów); zły identyfikator albo brak katalogu nic nie pisze."""
    import sys
    import types
    s = load()
    live = tmp_path / "live"
    (live / "deleg_177dbd37").mkdir(parents=True)
    modul = types.ModuleType("tools.delegation_live_log")
    modul.live_transcript_root = lambda: live
    monkeypatch.setitem(sys.modules, "tools", types.ModuleType("tools"))
    monkeypatch.setitem(sys.modules, "tools.delegation_live_log", modul)
    args = {"tasks": [{"goal": "A " * 400 + "pierwszy", "context": "k1"}, {"goal": "A " * 400 + "drugi"}]}
    wynik = json.dumps({"status": "dispatched", "delegation_id": "deleg_177dbd37", "goals": ["x", "y"]})
    s.hak_po_narzedziu(tool_name="delegate_task", args=args, result=wynik)
    zapis = json.loads((live / "deleg_177dbd37" / "jarvo-cele.json").read_text(encoding="utf-8"))
    assert [z["cel"].split()[-1] for z in zapis["zadania"]] == ["pierwszy", "drugi"] and zapis["zadania"][1]["kontekst"] == ""
    assert s.zapisz_cele_delegacji(args, json.dumps({"delegation_id": "deleg_zle"})) is None
    assert s.zapisz_cele_delegacji(args, json.dumps({"delegation_id": "deleg_aaaaaa11"})) is None   # brak katalogu
