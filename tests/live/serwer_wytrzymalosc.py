#!/usr/bin/env python3
"""Wytrzymałość panelu Jarva: 50 klientów SSE i 6 rozmów piszących przez 30 minut.

Sprawdza po rozgrzaniu stałą pamięć procesu panelu, brak zgubionych i zdublowanych wiadomości/kroków,
restart panelu przez nadzorcę oraz wyłączoną, zajętą (SIGSTOP) i wracającą bramę Hermesa.
Uruchamiane w zadaniu GitHub `front` na instalacji Rust (po porównaniu frontu).
"""
from __future__ import annotations

import argparse
import json
import os
import signal
import sqlite3
import statistics
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))
LIVE = REPO / "tests" / "live"
if str(LIVE) not in sys.path:
    sys.path.insert(0, str(LIVE))

import serwer_front as SF  # noqa: E402

P = SF.P


def musi(warunek, opis):
    if not warunek:
        raise RuntimeError(opis)


def rss_kib(pid: int) -> int | None:
    try:
        for linia in Path(f"/proc/{pid}/status").read_text(encoding="utf-8").splitlines():
            if linia.startswith("VmRSS:"):
                return int(linia.split()[1])
    except (OSError, ValueError, IndexError):
        return None
    return None


def pid_uslugi(root: Path, nazwa: str) -> int | None:
    try:
        dane = json.loads((root / "stan" / "nadzorca.json").read_text(encoding="utf-8"))
        pid = ((dane.get("uslugi") or {}).get(nazwa) or {}).get("pid")
        return int(pid) if isinstance(pid, (int, float)) else None
    except (OSError, ValueError, TypeError):
        return None


class Api:
    def __init__(self):
        self._zamek = threading.Lock()
        self.token = SF.token_sesji()

    def odswiez(self):
        with self._zamek:
            for _ in range(20):
                try:
                    self.token = SF.token_sesji()
                    return self.token
                except Exception:
                    time.sleep(0.5)
            raise RuntimeError("nie udało się odświeżyć tokenu panelu")

    def zad(self, metoda: str, sciezka: str, cialo=None, czas: float = 60.0):
        ostatni = None
        for proba in range(8):
            token = self.token
            try:
                st, dane = SF.zadanie(metoda, sciezka, token, cialo, czas=czas)
            except (urllib.error.URLError, OSError, TimeoutError) as e:
                ostatni = e
                time.sleep(min(5.0, 0.5 * (proba + 1)))
                continue
            if st == 401:
                self.odswiez()
                continue
            return st, dane
        raise RuntimeError(f"{metoda} {sciezka}: {ostatni}")


class SseKlient(threading.Thread):
    def __init__(self, numer: int, api: Api, stop: threading.Event, wynik: dict, watki: list[str]):
        super().__init__(name=f"sse-{numer}", daemon=True)
        self.numer = numer
        self.api = api
        self.stop = stop
        self.wynik = wynik
        self.watki = list(watki)
        self.klient = f"wytrz-{numer}"

    def run(self):
        while not self.stop.is_set():
            token = self.api.token
            try:
                self.api.zad("POST", P + f"/strumien/{self.klient}/subskrypcje", {"watki": self.watki}, czas=10)
            except Exception:  # noqa: BLE001
                pass
            req = urllib.request.Request(
                SF.PANEL + P + f"/strumien?klient={self.klient}", headers={
                    "X-Hermes-Session-Token": token, "Accept": "text/event-stream"})
            try:
                with urllib.request.urlopen(req, timeout=60) as r:  # noqa: S310 (127.0.0.1)
                    self.wynik["polaczenia"] += 1
                    while not self.stop.is_set():
                        linia = r.readline()
                        if not linia:
                            break
                        if linia.startswith(b"data:"):
                            self.wynik["zdarzenia"] += 1
                            self.wynik["bajty"] += len(linia)
            except urllib.error.HTTPError as e:
                if e.code == 401:
                    self.api.odswiez()
                self.wynik["bledy"] += 1
            except Exception:  # noqa: BLE001 - zamknięcie przy restarcie panelu
                self.wynik["bledy"] += 1
            if not self.stop.is_set():
                time.sleep(0.5)


def _wyslij_wiadomosc(api: Api, wid: str, tekst: str, klucz: str) -> dict:
    for proba in range(5):
        st, d = api.zad("POST", P + f"/rozmowy/{wid}/wiadomosci", {"tekst": tekst, "klucz": klucz})
        if st in (200, 202):
            return d if isinstance(d, dict) else {}
        if st == 429:
            czekaj = ((d or {}).get("blad") or {}).get("ponow_za_s") if isinstance(d, dict) else None
            time.sleep(float(czekaj or 2.0))
            continue
        raise RuntimeError(f"wiadomość {klucz}: HTTP {st} {str(d)[:200]}")
    raise RuntimeError(f"wiadomość {klucz}: 429 po ponowieniach")


def _stan_przebiegu(api: Api, pid: str) -> dict:
    st, d = api.zad("GET", P + f"/przebiegi/{pid}")
    if st != 200 or not isinstance(d, dict):
        return {}
    p = d.get("przebieg") if isinstance(d.get("przebieg"), dict) else d
    return p if isinstance(p, dict) else {}


def _czekaj_gotowe(api: Api, pid: str, czas: float = 120.0) -> dict:
    koniec = time.monotonic() + czas
    ostatni = {}
    while time.monotonic() < koniec:
        ostatni = _stan_przebiegu(api, pid)
        if ostatni.get("stan") in ("gotowe", "blad", "zatrzymane", "przerwane", "zgubione"):
            return ostatni
        time.sleep(0.3)
    return ostatni


def wytrzymalosc(korzen: Path, wyniki: Path, czas_s: float, klienci: int, rozmowy: int) -> None:
    wyniki.mkdir(parents=True, exist_ok=True)
    inst = SF._instalacja(korzen)
    port = SF.wolny_port()
    atrapa = SF._atrapa(port, wyniki / "atrapa")
    api = None
    stop = threading.Event()
    wynik = {"czas_s": czas_s, "klienci_sse": klienci, "rozmowy": rozmowy,
             "sse": {"polaczenia": 0, "zdarzenia": 0, "bajty": 0, "bledy": 0},
             "pamiec": [], "wyslane": {}, "problemy": [], "zdarzenia": []}
    try:
        inst.jarvo_cmd("down", czas=120)
        SF._hermes_config(inst, "model.provider", "custom")
        SF._hermes_config(inst, "model.base_url", f"http://127.0.0.1:{port}/p/jarvo/v1")
        SF._hermes_config(inst, "model.default", "atrapa")
        inst.scal_config(inst.u.dane / "profiles" / "jarvo" / "config.yaml", {"approvals": {"mode": "manual"}})
        r = inst.jarvo_cmd("up", czas=300)
        musi(r.kod == 0, f"jarvo up: kod {r.kod}: {r.err[-500:]}")
        SF._czekaj_panel(180)
        api = Api()
        # 6 rozmów
        watki = []
        for i in range(rozmowy):
            st, d = api.zad("POST", P + "/rozmowy", {"czat": True, "tytul": f"Wytrzymałość {i + 1}"})
            musi(st in (200, 201) and isinstance(d, dict) and isinstance(d.get("watek"), dict),
                 f"nowa rozmowa {i}: HTTP {st} {str(d)[:200]}")
            watki.append(d["watek"]["id"])
        wynik["watki"] = watki
        # 50 klientów SSE
        klienty = [SseKlient(i, api, stop, wynik["sse"], watki) for i in range(klienci)]
        for k in klienty:
            k.start()
        time.sleep(2.0)

        wyslane: list[dict] = []
        blad_workera = []
        zamek_wysylki = threading.Lock()
        ostatnia_wysylka = [0.0]
        poczatek = time.monotonic()
        koniec = poczatek + czas_s

        def worker(nr: int, wid: str):
            numer = 0
            while not stop.is_set() and time.monotonic() < koniec:
                numer += 1
                klucz = f"wytrz-{nr}-{numer:04d}"
                tekst = f"Wytrzymałość rozmowa {nr + 1} wiadomość {numer:04d}."
                p = {}
                try:
                    with zamek_wysylki:
                        # najwyżej ~6 wysyłek na 10 s (limit 10/10 s)
                        odstep = max(0.0, 1.7 - (time.monotonic() - ostatnia_wysylka[0]))
                        if odstep:
                            time.sleep(odstep)
                        ostatnia_wysylka[0] = time.monotonic()
                    d = _wyslij_wiadomosc(api, wid, tekst, klucz)
                    p = (d.get("przebiegi") or [{}])[0] if isinstance(d, dict) else {}
                    with zamek_wysylki:
                        wyslane.append({"watek": wid, "klucz": klucz, "tekst": tekst,
                                        "przebieg": p.get("id") if isinstance(p, dict) else None,
                                        "t": time.monotonic() - poczatek})
                except Exception as e:  # noqa: BLE001
                    blad_workera.append(f"worker {nr}: {e}")
                    time.sleep(1.0)
                # nie zalewamy kolejki: czekamy na koniec tury (najwyżej 30 s)
                if isinstance(p, dict) and p.get("id"):
                    _czekaj_gotowe(api, p["id"], 30)
                # równomierne tempo: około 15 s między wiadomościami tej rozmowy
                cel = poczatek + numer * 15.0
                stop.wait(max(0.0, cel - time.monotonic()))

        workery = [threading.Thread(target=worker, args=(i, wid), name=f"rozmowa-{i}", daemon=True)
                   for i, wid in enumerate(watki)]
        for w in workery:
            w.start()

        # pętla nadzoru: pamięć, restart panelu, stany bramy
        nastepny_pomiar = poczatek + 30.0
        restart_zrobiony = False
        stop_bramy_zrobiony = False
        busy_zrobiony = False
        zdarzenia = wynik["zdarzenia"]

        def log(tekst: str):
            zdarzenia.append({"t": round(time.monotonic() - poczatek, 1), "co": tekst})

        while time.monotonic() < koniec:
            time.sleep(min(5.0, max(0.1, koniec - time.monotonic())))
            t = time.monotonic() - poczatek
            if time.monotonic() >= nastepny_pomiar:
                nastepny_pomiar += 30.0
                pid = pid_uslugi(korzen, "panel")
                rss = rss_kib(pid) if pid else None
                if rss is not None:
                    wynik["pamiec"].append({"t": round(t, 1), "pid": pid, "rss_kib": rss})
            if not restart_zrobiony and t >= min(120.0, czas_s * 0.2):
                restart_zrobiony = True
                log("restart panelu przez nadzorcę")
                rr = inst.jarvo_cmd("serwis", "--restart", "panel", czas=120)
                log(f"restart panelu: kod {rr.kod}")
                time.sleep(3.0)
                SF._czekaj_panel(120)
                api.odswiez()
                log("panel po restarcie odpowiada")
            if not busy_zrobiony and t >= min(240.0, czas_s * 0.4):
                busy_zrobiony = True
                pid = pid_uslugi(korzen, "brama")
                if pid:
                    log(f"brama zajęta (SIGSTOP {pid})")
                    os.kill(pid, signal.SIGSTOP)
                    time.sleep(12.0)
                    # wiadomość w trakcie zajętej bramy
                    wid = watki[0]
                    klucz = f"wytrz-busy-{int(t)}"
                    try:
                        d = _wyslij_wiadomosc(api, wid, "Wiadomość przy zajętej bramie.", klucz)
                        wyslane.append({"watek": wid, "klucz": klucz, "tekst": "Wiadomość przy zajętej bramie.",
                                        "przebieg": ((d.get("przebiegi") or [{}])[0] or {}).get("id"), "t": t})
                    except Exception as e:  # noqa: BLE001
                        wynik["problemy"].append(f"zajęta brama: {e}")
                    log(f"brama wraca (SIGCONT {pid})")
                    os.kill(pid, signal.SIGCONT)
                    time.sleep(2.0)
            if not stop_bramy_zrobiony and t >= min(360.0, czas_s * 0.6):
                stop_bramy_zrobiony = True
                pid = pid_uslugi(korzen, "brama")
                if pid:
                    log(f"brama wyłączona (SIGTERM {pid})")
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                    time.sleep(2.0)
                    wid = watki[1]
                    klucz = f"wytrz-off-{int(t)}"
                    try:
                        d = _wyslij_wiadomosc(api, wid, "Wiadomość przy wyłączonej bramie.", klucz)
                        wyslane.append({"watek": wid, "klucz": klucz, "tekst": "Wiadomość przy wyłączonej bramie.",
                                        "przebieg": ((d.get("przebiegi") or [{}])[0] or {}).get("id"), "t": t})
                    except Exception as e:  # noqa: BLE001
                        wynik["problemy"].append(f"wyłączona brama: {e}")
                    # czekaj na nowy pid bramy (nadzorca podnosi)
                    koniec_b = time.monotonic() + 90
                    nowy = None
                    while time.monotonic() < koniec_b:
                        nowy = pid_uslugi(korzen, "brama")
                        if nowy and nowy != pid:
                            break
                        time.sleep(1.0)
                    log(f"brama po wyłączeniu: pid {nowy}")

        stop.set()
        for w in workery:
            w.join(timeout=20)
        for k in klienty:
            k.join(timeout=5)
        wynik["wyslane"] = wyslane
        wynik["blad_workerow"] = blad_workera
        bez_przebiegu = [w["klucz"] for w in wyslane if not w.get("przebieg")]
        if bez_przebiegu:
            wynik["problemy"].append(f"wiadomości bez przebiegu: {len(bez_przebiegu)} ({bez_przebiegu[:5]})")
        # poczekaj na dokończenie wszystkich przebiegów
        koniec_drain = time.monotonic() + 180
        for wpis in wyslane:
            pid = wpis.get("przebieg")
            if pid:
                p = _czekaj_gotowe(api, pid, max(1.0, koniec_drain - time.monotonic()))
                if p.get("stan") != "gotowe":
                    wynik["problemy"].append(f"przebieg {pid} ({wpis['klucz']}) nie gotowy: {p.get('stan')}")
        # sprawdź bazę: każdy klucz dokładnie raz, brak zdublowanych przebiegów
        db_path = korzen / "dane" / "jarvo" / "state" / "rozmowy.db"
        conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        braki, duble = [], []
        for wpis in wyslane:
            n = conn.execute("SELECT COUNT(*) FROM wpisy WHERE watek_id=? AND klucz=? AND rodzaj='wlasciciel'",
                             (wpis["watek"], wpis["klucz"])).fetchone()[0]
            if n != 1:
                (braki if n == 0 else duble).append(wpis["klucz"])
        wynik["klucze_wyslane"] = len(wyslane)
        wynik["klucze_braki"] = braki[:20]
        wynik["klucze_duble"] = duble[:20]
        wynik["klucze_braki_ile"] = len(braki)
        wynik["klucze_duble_ile"] = len(duble)
        if braki or duble:
            wynik["problemy"].append(f"wpisy: braki {len(braki)}, duble {len(duble)}")
        # duble przebiegów na wpis
        duble_prz = conn.execute(
            "SELECT watek_id, wpis_id, COUNT(*) c FROM przebiegi WHERE wpis_id IS NOT NULL "
            "GROUP BY watek_id, wpis_id HAVING c > 1").fetchall()
        wynik["duble_przebiegow"] = len(duble_prz)
        if duble_prz:
            wynik["problemy"].append(f"zdublowane przebiegi: {len(duble_prz)}")
        conn.close()
        # pamięć po rozgrzaniu (3 min): nie rośnie
        pom = wynik["pamiec"]
        wynik["pamiec_szczyt_kib"] = max((x["rss_kib"] for x in pom), default=None)
        if pom:
            po_rozgrzaniu = [x["rss_kib"] for x in pom if x["t"] >= 180.0]
            if len(po_rozgrzaniu) >= 4:
                pierwsze = statistics.median(po_rozgrzaniu[:max(1, len(po_rozgrzaniu) // 4)])
                ostatnie = statistics.median(po_rozgrzaniu[-max(1, len(po_rozgrzaniu) // 4):])
                wynik["pamiec_po_rozgrzaniu"] = {"pierwsze": pierwsze, "ostatnie": ostatnie,
                                                 "min": min(po_rozgrzaniu), "max": max(po_rozgrzaniu)}
                if ostatnie > pierwsze * 1.20 + 20 * 1024:
                    wynik["problemy"].append(f"pamięć rośnie po rozgrzaniu: {pierwsze} -> {ostatnie} KiB")
        if wynik["sse"]["zdarzenia"] == 0:
            wynik["problemy"].append("brak zdarzeń SSE")
        if wynik["sse"]["polaczenia"] < klienci:
            wynik["problemy"].append(f"SSE połączeń {wynik['sse']['polaczenia']} < {klienci}")
        if blad_workera:
            wynik["problemy"].extend(blad_workera[:5])
        SF.json_zapis(wyniki / "wytrzymalosc.json", wynik)
        print(json.dumps({k: v for k, v in wynik.items() if k not in ("wyslane", "pamiec")},
                         ensure_ascii=False, indent=1))
        if wynik["problemy"]:
            raise SystemExit(1)
    finally:
        stop.set()
        try:
            if inst.jarvo is not None:
                inst.jarvo_cmd("down", czas=180)
        except Exception:
            pass
        if atrapa.poll() is None:
            atrapa.terminate()
            try:
                atrapa.wait(timeout=10)
            except subprocess.TimeoutExpired:
                atrapa.kill()


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--korzen", required=True)
    ap.add_argument("--wyniki", required=True)
    ap.add_argument("--czas", type=float, default=1800.0)
    ap.add_argument("--klienci", type=int, default=50)
    ap.add_argument("--rozmowy", type=int, default=6)
    a = ap.parse_args(argv)
    wytrzymalosc(Path(a.korzen), Path(a.wyniki), a.czas, a.klienci, a.rozmowy)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
