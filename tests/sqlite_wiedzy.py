"""Połączenie z `wiedza.db` w osobnym procesie SQLite, wyłącznie dla testów.

Proces testu nie otwiera `sqlite3` na `wiedza.db` (jeden silnik SQLite w procesie na
tym samym pliku). `with polaczenie(ix) as db:` uruchamia osobny proces Pythona,
wykonuje polecenia `db.execute(...)`/`db.executescript(...)`, przy wyjściu zatwierdza
transakcję (bez wyjątku) albo ją wycofuje (z wyjątkiem) i zamyka połączenie.
"""
from __future__ import annotations

import base64
import contextlib
import json
import subprocess
import sys
from pathlib import Path


def _zakoduj(wartosc):
    if isinstance(wartosc, (bytes, bytearray, memoryview)):
        return {"__bajty__": base64.b64encode(bytes(wartosc)).decode("ascii")}
    if isinstance(wartosc, (list, tuple)):
        return [_zakoduj(x) for x in wartosc]
    if isinstance(wartosc, dict):
        return {k: _zakoduj(v) for k, v in wartosc.items()}
    return wartosc


def _odkoduj(wartosc):
    if isinstance(wartosc, dict):
        if set(wartosc) == {"__bajty__"}:
            return base64.b64decode(wartosc["__bajty__"])
        return {k: _odkoduj(v) for k, v in wartosc.items()}
    if isinstance(wartosc, list):
        return [_odkoduj(x) for x in wartosc]
    return wartosc


class _Wynik:
    def __init__(self, rows, rowcount):
        self._rows = [tuple(_odkoduj(x) for x in (r or [])) for r in (rows or [])]
        self.rowcount = rowcount

    def fetchone(self):
        return self._rows[0] if self._rows else None

    def fetchall(self):
        return list(self._rows)

    def __iter__(self):
        return iter(self._rows)


class _Polaczenie:
    def __init__(self, proces):
        self._proces = proces

    def _wyslij(self, zadanie):
        self._proces.stdin.write(json.dumps(_zakoduj(zadanie), ensure_ascii=False) + "\n")
        self._proces.stdin.flush()
        linia = self._proces.stdout.readline()
        if not linia:
            blad = self._proces.stderr.read() if self._proces.poll() is not None else ""
            raise RuntimeError(f"proces SQLite zakończył się bez odpowiedzi: {blad.strip()}")
        odpowiedz = json.loads(linia)
        if not odpowiedz.get("ok"):
            raise RuntimeError(odpowiedz.get("error") or "błąd SQLite")
        return odpowiedz

    def execute(self, sql, params=()):
        parametry = params if isinstance(params, dict) else list(params)
        odpowiedz = self._wyslij({"op": "execute", "sql": sql, "params": parametry})
        return _Wynik(odpowiedz.get("rows"), odpowiedz.get("rowcount"))

    def executescript(self, sql):
        self._wyslij({"op": "executescript", "sql": sql})

    def commit(self):
        self._wyslij({"op": "commit"})

    def rollback(self):
        self._wyslij({"op": "rollback"})


def _zamknij(proces):
    try:
        if proces.poll() is None:
            with contextlib.suppress(OSError, ValueError):
                proces.stdin.write(json.dumps({"op": "close"}) + "\n")
                proces.stdin.flush()
                proces.stdout.readline()
            with contextlib.suppress(OSError, ValueError):
                proces.stdin.close()
        proces.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proces.kill()
        proces.wait()
    finally:
        for strumien in (proces.stdin, proces.stdout, proces.stderr):
            if strumien is not None:
                with contextlib.suppress(OSError, ValueError):
                    strumien.close()


@contextlib.contextmanager
def polaczenie(ix):
    sciezka = Path(ix.sk.stan) / "wiedza.db"
    proces = subprocess.Popen(
        [sys.executable, str(Path(__file__).resolve()), str(sciezka)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )
    try:
        linia = proces.stdout.readline()
        if not linia:
            blad = proces.stderr.read() if proces.poll() is not None else ""
            raise RuntimeError(f"nie udało się uruchomić procesu SQLite: {blad.strip()}")
        odpowiedz = json.loads(linia)
        if not odpowiedz.get("ok"):
            raise RuntimeError(odpowiedz.get("error") or "błąd startu SQLite")
        db = _Polaczenie(proces)
        try:
            yield db
        except BaseException:
            with contextlib.suppress(Exception):
                db.rollback()
            raise
        else:
            db.commit()
    finally:
        _zamknij(proces)


def _serwer(sciezka):
    import sqlite3

    polaczenie_db = sqlite3.connect(sciezka, timeout=10)

    def wyslij(obiekt):
        print(json.dumps(_zakoduj(obiekt), ensure_ascii=False), flush=True)

    wyslij({"ok": True})
    try:
        for linia in sys.stdin:
            if not linia.strip():
                continue
            zadanie = _odkoduj(json.loads(linia))
            operacja = zadanie.get("op")
            try:
                if operacja == "execute":
                    kursor = polaczenie_db.execute(zadanie["sql"], zadanie.get("params") or [])
                    wiersze = [list(w) for w in kursor.fetchall()] if kursor.description is not None else None
                    wyslij({"ok": True, "rows": wiersze, "rowcount": kursor.rowcount})
                elif operacja == "executescript":
                    polaczenie_db.executescript(zadanie["sql"])
                    wyslij({"ok": True})
                elif operacja == "commit":
                    polaczenie_db.commit()
                    wyslij({"ok": True})
                elif operacja == "rollback":
                    polaczenie_db.rollback()
                    wyslij({"ok": True})
                elif operacja == "close":
                    polaczenie_db.close()
                    wyslij({"ok": True})
                    break
                else:
                    wyslij({"ok": False, "error": f"nieznana operacja: {operacja}"})
            except Exception as e:  # noqa: BLE001 - błąd wraca do procesu testu
                wyslij({"ok": False, "error": f"{type(e).__name__}: {e}"})
    finally:
        with contextlib.suppress(Exception):
            polaczenie_db.close()


if __name__ == "__main__":
    _serwer(sys.argv[1])
