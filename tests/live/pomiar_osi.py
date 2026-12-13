#!/usr/bin/env python3
"""Pomiar czasu odpowiedzi osi rozmowy (`scalanie.os_watku` + serializacja JSON): zimny start, 20 powtórzeń w
spoczynku i 20 razy dopisanie 5 wiadomości osobnym połączeniem SQLite + pytanie o oś.

Buduje w katalogu tymczasowym deterministyczny próbny dom (rozmowy.db i state.db profilu w WAL, >= 50 MB, jedna długa
sesja ok. 3000 wiadomości z wynikami narzędzi po kilka kB, 200 innych sesji) i wypisuje medianę, najgorszy czas oraz
15 najdroższych funkcji z cProfile dla serii po dopisaniu. Opcje `--zapisz-wzorzec` i `--wzorzec` sprawdzają zgodność
JSON odpowiedzi bajt w bajt przed i po poprawkach.
"""
from __future__ import annotations

import argparse
import cProfile
import hashlib
import importlib.util
import io
import json
import os
import pstats
import sqlite3
import statistics
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
PLUGIN = REPO / "hq" / "plugin"
TESTS = REPO / "tests"
if str(TESTS) not in sys.path:
    sys.path.insert(0, str(TESTS))

import stan_hermesa  # noqa: E402

SESJA_GLOWNA = "s-glowna"
LIMIT_STRONY = 40
POWTORZENIA_SPOCZYNEK = 20
POWTORZENIA_DOPISEK = 20
INNYCH_SESJI = 200
TUR_GLOWNYCH = 96
KROKOW_NA_TURE = 15                  # 96 * (1 + 2*15 + 1) = 3072 + 5 kompresji = 3077 wierszy (~3000), strona 40 poz. ~117 KB JSON
WIADOMOSCI_INNEJ = 52                # 200 * 52 * ~5 KB >= 50 MB


def _zaladuj(nazwa: str):
    pelna = f"jarvo_hq_{nazwa}"
    if pelna in sys.modules:
        return sys.modules[pelna]
    spec = importlib.util.spec_from_file_location(pelna, PLUGIN / f"{nazwa}.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[pelna] = mod
    spec.loader.exec_module(mod)
    return mod


def _staly_zegar(start: float = 1_700_000_000.0):
    stan = [start]

    def zegar() -> float:
        stan[0] += 1.0
        return stan[0]

    return zegar


def _zbuduj_dom(tmp: Path, rozmowy_mod) -> tuple[Path, Path, object, list[dict]]:
    """Tworzy próbny dom z rozmowy.db, state.db profilu jarvo (>= 50 MB, WAL) i kilkoma plikami w workspaces."""
    dom = tmp / "dom"
    jarvo_dir = dom / "jarvo"
    (jarvo_dir / "state").mkdir(parents=True)
    roboczy = jarvo_dir / "workspaces"
    roboczy.mkdir(parents=True)
    for n in range(1, 15):
        p = roboczy / f"raport_{n}.md"
        p.write_text(f"# Raport {n}\nWynik pracy agenta w turze {n}.\n", encoding="utf-8")
        os.utime(p, (1_700_000_000, 1_700_000_000))

    profil = dom / "profiles" / "jarvo"
    profil.mkdir(parents=True)
    state_db = profil / "state.db"

    conn = sqlite3.connect(state_db)
    conn.execute("PRAGMA journal_mode = WAL")
    conn.execute("PRAGMA synchronous = NORMAL")
    conn.executescript(stan_hermesa.SCHEMAT.read_text(encoding="utf-8"))
    conn.execute("INSERT INTO schema_version (version) VALUES (30)")

    # Sesja główna i 200 innych sesji
    conn.execute(
        "INSERT INTO sessions (id, source, title, started_at, last_activity_at, input_tokens, output_tokens) "
        "VALUES (?, 'api_server', 'Główna rozmowa Jarva', 1700000000.0, 1700010000.0, 500000, 120000)",
        (SESJA_GLOWNA,),
    )
    inne_sesje = [
        (f"s-inna-{i:03d}", "api_server", f"Inna sesja {i}", 1_699_000_000.0 + i * 100, 1_699_000_090.0 + i * 100)
        for i in range(INNYCH_SESJI)
    ]
    conn.executemany(
        "INSERT INTO sessions (id, source, title, started_at, last_activity_at) VALUES (?, ?, ?, ?, ?)",
        inne_sesje,
    )

    # Przygotowanie wierszy głównej sesji (id i display_order podane wprost: bez triggera UPDATE przy budowie bazy)
    wiersze_gl: list[tuple] = []
    wpisy_meta: list[dict] = []
    next_id = 1
    ts = 1_700_000_010.0

    # Krótki blok ze starszego pokolenia kompresji (active=0, compacted=1) i duplikatem display_order
    komp_u = "Sprawdź stan projektu przed wdrożeniem."
    komp_a = "Sprawdziłem stan projektu, wszystko gotowe."
    ident_ku = stan_hermesa._tozsamosc("user", komp_u, ts, None, None, None)
    ident_ka = stan_hermesa._tozsamosc("assistant", komp_a, ts + 1.0, None, None, None)
    wiersze_gl.append((next_id, SESJA_GLOWNA, "user", komp_u, None, None, None, ts, 0, 0, 1, None, None, ident_ku, next_id))
    d_ku = next_id
    next_id += 1
    wiersze_gl.append((next_id, SESJA_GLOWNA, "assistant", komp_a, None, None, None, ts + 1.0, 0, 0, 1, None, None, ident_ka, next_id))
    d_ka = next_id
    next_id += 1
    ts += 2.0
    stresz = "[CONTEXT SUMMARY]: Właściciel pytał o stan projektu przed wdrożeniem."
    wiersze_gl.append((next_id, SESJA_GLOWNA, "user", stresz, None, None, None, ts, 1, 1, 0, None, None,
                       stan_hermesa._tozsamosc("user", stresz, ts, None, None, None), next_id))
    next_id += 1
    # Kopia ogona w nowym pokoleniu (te same display_identity i display_order)
    wiersze_gl.append((next_id, SESJA_GLOWNA, "user", komp_u, None, None, None, ts - 2.0, 0, 1, 0, None, None, ident_ku, d_ku))
    next_id += 1
    wiersze_gl.append((next_id, SESJA_GLOWNA, "assistant", komp_a, None, None, None, ts - 1.0, 0, 1, 0, None, None, ident_ka, d_ka))
    next_id += 1
    ts += 5.0

    narzedzia = ("terminal", "read_file", "grep", "kanban_list")
    blok_wyniku = ("linia wyniku narzedzia z katalogu /opt/data/jarvo/workspaces/dane.txt " * 56) + "\n"

    for tura in range(1, TUR_GLOWNYCH + 1):
        pytanie = f"Tura {tura}: przeanalizuj moduł {tura} i zapisz podsumowanie w raporcie."
        user_id = next_id
        user_ts = ts
        ident = stan_hermesa._tozsamosc("user", pytanie, user_ts, None, None, None)
        wiersze_gl.append((next_id, SESJA_GLOWNA, "user", pytanie, None, None, None, user_ts, 0, 1, 0, None, None, ident, next_id))
        next_id += 1
        ts += 1.0

        kroki_przebiegu = []
        for k in range(1, KROKOW_NA_TURE + 1):
            narz = narzedzia[(tura + k) % len(narzedzia)]
            cid = f"call_t{tura:03d}_{k:03d}"
            nr_pliku = ((tura - 1) % 14) + 1
            arg_json = json.dumps({"command": f"echo tura {tura} krok {k}", "path": f"/opt/data/jarvo/workspaces/raport_{nr_pliku}.md"})
            tc = json.dumps([{"id": cid, "type": "function", "function": {"name": narz, "arguments": arg_json}}])
            ident_a = stan_hermesa._tozsamosc("assistant", "", ts, None, tc, None)
            wiersze_gl.append((next_id, SESJA_GLOWNA, "assistant", "", None, tc, None, ts, 0, 1, 0, None, None, ident_a, next_id))
            next_id += 1
            ts += 0.2

            wynik_txt = f"Wynik tury {tura} kroku {k} ({narz}):\n" + blok_wyniku
            ident_t = stan_hermesa._tozsamosc("tool", wynik_txt, ts, cid, None, narz)
            wiersze_gl.append((next_id, SESJA_GLOWNA, "tool", wynik_txt, cid, None, narz, ts, 0, 1, 0, None, None, ident_t, next_id))
            next_id += 1
            ts += 0.2
            kroki_przebiegu.append({"narzedzie": narz, "czas_ms": 15 + (k % 40)})

        nr_pliku = ((tura - 1) % 14) + 1
        odp = (f"Zakończyłem turę {tura}. Szczegóły zapisałem w pliku "
               f"/opt/data/jarvo/workspaces/raport_{nr_pliku}.md oraz sprawdziłem zależności.")
        ident_o = stan_hermesa._tozsamosc("assistant", odp, ts, None, None, None)
        wiersze_gl.append((next_id, SESJA_GLOWNA, "assistant", odp, None, None, None, ts, 0, 1, 0, None, None, ident_o, next_id))
        next_id += 1
        ts += 5.0

        wpisy_meta.append({
            "tura": tura,
            "pytanie": pytanie,
            "user_id": user_id,
            "ts": user_ts,
            "sha": hashlib.sha256(pytanie.encode("utf-8")).hexdigest(),
            "kroki": kroki_przebiegu,
        })

    sql_insert = (
        "INSERT INTO messages (id, session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, "
        "_compressed_summary, active, compacted, display_kind, display_metadata, display_identity, display_order) "
        "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )
    conn.executemany(sql_insert, wiersze_gl)

    # 200 innych sesji z wynikami narzędzi (~5 KB na wiadomość), żeby baza przekroczyła 50 MB
    tresc_inna = ("Dane archiwalne innej sesji profilu jarvo " * 125) + "\n"
    paczkowane: list[tuple] = []
    for idx in range(INNYCH_SESJI):
        sid = f"s-inna-{idx:03d}"
        t0 = 1_699_000_001.0 + idx * 100
        for m in range(WIADOMOSCI_INNEJ):
            rola = "tool" if m % 2 == 1 else "assistant"
            tresc = f"[{sid}:{m}] " + tresc_inna
            ident = stan_hermesa._tozsamosc(rola, tresc, t0 + m, None, None, None)
            paczkowane.append((next_id, sid, rola, tresc, None, None, None, t0 + m, 0, 1, 0, None, None, ident, next_id))
            next_id += 1
        if len(paczkowane) >= 2000:
            conn.executemany(sql_insert, paczkowane)
            paczkowane.clear()
    if paczkowane:
        conn.executemany(sql_insert, paczkowane)
        paczkowane.clear()

    conn.commit()
    conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    conn.close()

    # rozmowy.db z wątkiem, członkiem, sesją, wpisami i przebiegami (deterministyczne ID do porównania wzorca)
    oryg_nowe_id = rozmowy_mod.nowe_id
    licznik_id = [0]

    def _det_id(prefiks: str, _ts: float | None = None) -> str:
        licznik_id[0] += 1
        return f"{prefiks}_{licznik_id[0]:021x}"

    rozmowy_mod.nowe_id = _det_id
    try:
        db = rozmowy_mod.Rozmowy(jarvo_dir / "state" / "rozmowy.db", zegar=_staly_zegar())
        db.migruj()
        watek = db.utworz_watek(tytul="Główna rozmowa Jarva", rodzaj="zwykly")
        wid = watek["id"]
        db.ustaw_sesje(wid, "jarvo", SESJA_GLOWNA, rola="rozmowa")

        for info in wpisy_meta:
            w = db.dodaj_wpis(
                wid,
                rodzaj="wlasciciel",
                tekst=info["pytanie"],
                tryb="bezposrednio",
                klucz=f"k-tura-{info['tura']:02d}",
                at=info["ts"] - 0.1,
            )
            db.dodaj_przebieg(
                id=f"p_{info['tura']:021x}",
                watek_id=wid,
                wpis_id=w["id"],
                lancuch_id=w["id"],
                agent="jarvo",
                rola="rozmowa",
                sesja_id=SESJA_GLOWNA,
                stan="gotowe",
                wyslany_at=info["ts"],
                user_msg_id=info["user_id"],
                payload_sha=info["sha"],
                kroki=info["kroki"],
                utworzony_at=info["ts"] - 0.05,
            )
    finally:
        rozmowy_mod.nowe_id = oryg_nowe_id

    return dom, state_db, db, wid


def _dopisz_5_wiadomosci(state_db: Path, numer: int) -> None:
    """Dopisuje 5 wiadomości do sesji głównej osobnym połączeniem SQLite (jak Hermes podczas/po turze)."""
    conn = sqlite3.connect(state_db, timeout=10)
    ts = 1_700_100_000.0 + numer * 10.0
    blok = ("Nowy wynik narzedzia dopisany po pracy agenta " * 80) + "\n"
    cid1 = f"call_d{numer:02d}_1"
    cid2 = f"call_d{numer:02d}_2"
    tc1 = json.dumps([{"id": cid1, "type": "function", "function": {"name": "terminal", "arguments": '{"command": "git status"}'}}])
    tc2 = json.dumps([{"id": cid2, "type": "function", "function": {"name": "read_file", "arguments": '{"path": "/opt/data/jarvo/workspaces/raport_1.md"}'}}])
    wiersze = [
        ("assistant", "", None, tc1, None, ts),
        ("tool", f"Wynik dopisku {numer}.1:\n{blok}", cid1, None, "terminal", ts + 0.2),
        ("assistant", "", None, tc2, None, ts + 0.4),
        ("tool", f"Wynik dopisku {numer}.2:\n{blok}", cid2, None, "read_file", ts + 0.6),
        ("assistant", f"Odpowiedź po dopisku {numer}. Plik: /opt/data/jarvo/workspaces/raport_1.md.", None, None, None, ts + 0.8),
    ]
    with conn:
        for rola, tresc, tcid, tc, tname, t in wiersze:
            ident = stan_hermesa._tozsamosc(rola, tresc, t, tcid, tc, tname)
            conn.execute(
                "INSERT INTO messages (session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, "
                "active, compacted, display_identity) VALUES (?, ?, ?, ?, ?, ?, ?, 1, 0, ?)",
                (SESJA_GLOWNA, rola, tresc, tcid, tc, tname, t, ident),
            )
    conn.close()


def _normalizuj_json(tekst: str, dom: Path) -> str:
    """Zamienia losowy prefix katalogu tymczasowego na stały `/opt/data`, żeby wzorzec był porównywalny między biegami."""
    return tekst.replace(dom.resolve().as_posix(), "/opt/data").replace(dom.as_posix(), "/opt/data")


def _wykonaj_zapytanie(db, wid: str, czytnik, scalanie, budzenia, hq_core, ochrona, plik_fn, dom: Path) -> tuple[float, str, int]:
    t0 = time.perf_counter()
    assert db.watek(wid) is not None
    wynik = scalanie.os_watku(
        db,
        czytnik,
        wid,
        limit=LIMIT_STRONY,
        budzenia=budzenia,
        etykieta=hq_core.tool_label,
        utajnij=ochrona.utajnij,
        plik=plik_fn,
    )
    json_txt = json.dumps(wynik, ensure_ascii=False, separators=(",", ":"))
    ms = (time.perf_counter() - t0) * 1000.0
    return ms, _normalizuj_json(json_txt, dom), len(wynik["pozycje"])


def _podsumuj(nazwa: str, czasy: list[float]) -> tuple[float, float]:
    med = statistics.median(czasy)
    maks = max(czasy)
    print(f"  {nazwa:<24} mediana: {med:8.2f} ms | najgorszy: {maks:8.2f} ms | min: {min(czasy):8.2f} ms (n={len(czasy)})")
    return med, maks


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Pomiar wydajności osi rozmowy w spoczynku i po dopisaniu do state.db.")
    ap.add_argument("--zapisz-wzorzec", metavar="PLIK", help="zapisz wzorzec JSON wszystkich kroków do pliku")
    ap.add_argument("--wzorzec", metavar="PLIK", help="porównaj JSON każdego kroku bajt w bajt ze wzorcem")
    args = ap.parse_args(argv)

    t_start = time.perf_counter()
    hq_core = _zaladuj("hq_core")
    ochrona = _zaladuj("ochrona")
    rozmowy = _zaladuj("rozmowy")
    czytnik_mod = _zaladuj("czytnik")
    budzenia = _zaladuj("budzenia")
    scalanie = _zaladuj("scalanie")

    with tempfile.TemporaryDirectory(prefix="jarvo-pomiar-osi-") as tmp_str:
        tmp = Path(tmp_str)
        dom, state_db, db, wid = _zbuduj_dom(tmp, rozmowy)
        rozmiar_mb = state_db.stat().st_size / (1024 * 1024)
        conn_check = sqlite3.connect(state_db)
        wierszy_gl = conn_check.execute("SELECT COUNT(*) FROM messages WHERE session_id = ?", (SESJA_GLOWNA,)).fetchone()[0]
        sesji_razem = conn_check.execute("SELECT COUNT(*) FROM sessions").fetchone()[0]
        conn_check.close()
        budowa_s = time.perf_counter() - t_start
        print(f"Dom próbny gotowy w {budowa_s:.2f} s: state.db = {rozmiar_mb:.1f} MB, sesji = {sesji_razem}, "
              f"wierszy w głównej sesji = {wierszy_gl}")

        roots = hq_core.Roots(jarvo_dir=dom / "jarvo", korzen=dom)

        def plik_fn(raw: str) -> dict | None:
            p = hq_core.safe_path(str(raw or ""), roots)
            if p is None:
                return None
            try:
                return hq_core.file_entry(p)
            except OSError:
                return None

        czytnik = czytnik_mod.Czytnik(dom / "profiles", lambda: ["jarvo"], tryb="auto")
        print(f"Tryb czytnika: {czytnik.tryb}")

        odpowiedzi: dict[str, str] = {}

        # 1. Zimny start
        ms_zimny, txt_zimny, ile_poz = _wykonaj_zapytanie(db, wid, czytnik, scalanie, budzenia, hq_core, ochrona, plik_fn, dom)
        odpowiedzi["zimny"] = txt_zimny
        print(f"Pozycji na stronie: {ile_poz}, rozmiar JSON: {len(txt_zimny.encode('utf-8')) / 1024:.1f} KB")

        # 2. 20 powtórzeń w spoczynku
        czasy_spoczynek: list[float] = []
        for idx in range(POWTORZENIA_SPOCZYNEK):
            ms, txt, _ = _wykonaj_zapytanie(db, wid, czytnik, scalanie, budzenia, hq_core, ochrona, plik_fn, dom)
            czasy_spoczynek.append(ms)
            if idx == 0:
                odpowiedzi["spoczynek"] = txt
            elif txt != odpowiedzi["spoczynek"]:
                raise AssertionError(f"Rozbieżność JSON w spoczynku (próba {idx + 1})")

        # 3. 20 razy: dopisz 5 wiadomości osobnym połączeniem, potem zapytaj o oś (czysty pomiar bez narzutu cProfile)
        czasy_dopisek: list[float] = []
        for idx in range(1, POWTORZENIA_DOPISEK + 1):
            _dopisz_5_wiadomosci(state_db, idx)
            ms, txt, _ = _wykonaj_zapytanie(db, wid, czytnik, scalanie, budzenia, hq_core, ochrona, plik_fn, dom)
            czasy_dopisek.append(ms)
            odpowiedzi[f"dopisek_{idx:02d}"] = txt

        # 4. Osobny bieg z cProfile dla serii po dopisaniu (żeby narzut profilera nie zniekształcał czasów wyżej)
        prof = cProfile.Profile()
        for idx in range(POWTORZENIA_DOPISEK + 1, 2 * POWTORZENIA_DOPISEK + 1):
            _dopisz_5_wiadomosci(state_db, idx)
            prof.enable()
            _wykonaj_zapytanie(db, wid, czytnik, scalanie, budzenia, hq_core, ochrona, plik_fn, dom)
            prof.disable()

        print("\nWyniki czasów:")
        _podsumuj("Zimny start", [ms_zimny])
        _podsumuj("Spoczynek (20x)", czasy_spoczynek)
        _podsumuj("Po dopisaniu 5 wiad. (20x)", czasy_dopisek)
        print(f"Licznik odczytów czytnika: {czytnik.odczyty}")

        print("\nTop 15 funkcji (cProfile, czas łączny cumtime, seria po dopisaniu):")
        buf = io.StringIO()
        pstats.Stats(prof, stream=buf).sort_stats("cumulative").print_stats(15)
        print(buf.getvalue().rstrip())

        print("\nTop 15 funkcji (cProfile, czas własny tottime, seria po dopisaniu):")
        buf2 = io.StringIO()
        pstats.Stats(prof, stream=buf2).sort_stats("tottime").print_stats(15)
        print(buf2.getvalue().rstrip())

        czytnik.zamknij()
        czytnik_mod.zamknij_pule()
        db.zamknij()

        if args.zapisz_wzorzec:
            cel = Path(args.zapisz_wzorzec)
            cel.parent.mkdir(parents=True, exist_ok=True)
            cel.write_text(json.dumps(odpowiedzi, ensure_ascii=False, sort_keys=True), encoding="utf-8")
            print(f"\nZapisano wzorzec JSON ({len(odpowiedzi)} odpowiedzi) do {cel}")

        if args.wzorzec:
            wzorzec = json.loads(Path(args.wzorzec).read_text(encoding="utf-8"))
            if set(wzorzec) != set(odpowiedzi):
                print(f"BŁĄD WZORCA: różne klucze {sorted(wzorzec)} vs {sorted(odpowiedzi)}", file=sys.stderr)
                return 1
            for klucz in sorted(wzorzec):
                if wzorzec[klucz] != odpowiedzi[klucz]:
                    a, b = wzorzec[klucz], odpowiedzi[klucz]
                    poz = next((i for i, (ca, cb) in enumerate(zip(a, b)) if ca != cb), min(len(a), len(b)))
                    print(f"BŁĄD WZORCA na kluczu {klucz!r}: różnica od znaku {poz}", file=sys.stderr)
                    print(f"  wzorzec: {a[max(0, poz - 40):poz + 80]!r}", file=sys.stderr)
                    print(f"  teraz:   {b[max(0, poz - 40):poz + 80]!r}", file=sys.stderr)
                    return 1
            print(f"\nPorównanie wzorca JSON ({len(odpowiedzi)} odpowiedzi): ZGODNE BAJT W BAJT.")

    print(f"Całkowity czas skryptu: {time.perf_counter() - t_start:.2f} s")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
