"""Atrapa programu `omp` dla testów sesji omp (tests/test_sesje_omp.py, tests/test_omp_sesje.py, test_centrum_silnik).

Zachowanie z plików w katalogu `ATRAPA_OMP` (tworzy je `zrob`): `argv.jsonl` (każde wywołanie), `held.json` (lista
trzymanych sesji dla `session lease`), `kod_terminala` (kod wyjścia terminalu), `tryb` (czytany przy każdym prompcie).

`--mode rpc` mówi protokołem JSONL jak omp 19 (omp://rpc.md): ramka `ready`, komendy ze stdin do `rpc.jsonl` (obrazy
jako liczba), odpowiedzi `response` z `id`. Tura (`prompt`) w osobnym wątku, więc komendy (steer, abort) działają
w jej trakcie: `agent_start`, wiadomość użytkownika, narzędzie z argumentami i wynikiem (z napisem SEKRET, którego
nie wolno przepuścić dalej), przyrosty tekstu, `message_end` asystenta z `usage`, `agent_end`, `prompt_result`,
`session_settled`. Steer w trakcie tury: `queue_update`, a w punkcie dostarczenia `message_end` użytkownika ze
`steering: true` (odpowiedź mówi wtedy „Dopiski: N.”); steer bez tury rusza turę sam (jak omp). Udana tura dopisuje
do pliku sesji `<session-dir>/2026_<sesja>.jsonl` (format v3: nagłówek, wiadomości użytkownika, wywołanie narzędzia,
wynik z SEKRET, odpowiedź z modelem i zużyciem). Prompt ze znacznikiem `[plan]` daje odpowiedź z planem
i `[[czeka-na-tak]]`. `compact` daje `tokensBefore` 5000 i kontekst 1200 (plik `compact_blad` = odmowa omp).

Tryby: ok | blad (prompt_result z błędem modelu) | spi (tura czeka na abort do 60 s, plik `spi`) | czekaj (tura
czeka na steer do 30 s, plik `czeka`, potem go dostarcza) | nie_dostarczaj (jak czekaj, ale steer zostaje
w kolejce) | wyjdz (proces kończy się w trakcie tury bez błędu) | padnij (proces kończy się w trakcie tury kodem 3) | limit (prompt_result z 429 i retry-after-ms=1500) |
oddaj (przed narzędziem wiadomość asystenta „[[oddaj]] Pierwsza sprawa gotowa.” z wywołaniem narzędzia) |
duzo (narzędzie z wyjściem 0,6 MB, przy każdej linii w całości) |
kompresja (zdarzenie `auto_compaction_end` z wynikiem po narzędziu, potem jak czekaj).
Plik `stary_omp`: omp bez `set_event_filter` i protokołu 2 (odmowa bez `id`). Tryby poza ok i blad działają na jedną turę (plik
`tryb` znika), następna tura jest zwykła.
"""
from __future__ import annotations

from pathlib import Path

import atrapy

KOD = r'''
import base64, datetime, json, os, sys, threading, time, uuid
from pathlib import Path
k = Path(os.environ["ATRAPA_OMP"])
a = sys.argv[1:]
with (k / "argv.jsonl").open("a") as f:
    f.write(json.dumps(a) + "\n")
if a[:2] == ["session", "lease"]:
    ids = a[a.index("--") + 1:]
    held = json.loads((k / "held.json").read_text()) if (k / "held.json").exists() else []
    print(json.dumps({"held": [i for i in ids if i in held], "unknown": []}))
    sys.exit(0)
if not ("--mode" in a and a[a.index("--mode") + 1] == "rpc"):
    sys.exit(int((k / "kod_terminala").read_text()) if (k / "kod_terminala").exists() else 0)

zamek = threading.Lock()
stan = {"kolejka": [], "abort": threading.Event(), "tura": None, "odpowiedzi": 0, "kontekst": 5000}


def e(**z):
    """Ramka jak w omp: ponad 1 MiB idzie w kawałkach `rpc_chunk` (protokół 2), a w protokole 1 odpowiedź zamienia
    się na błąd transportu."""
    if stan.get("filtr") is not None and z["type"] in SESYJNE and z["type"] not in stan["filtr"]:
        return
    linia = json.dumps(z, separators=(",", ":"))
    with zamek:
        if len(linia) <= 1024 * 1024:
            print(linia, flush=True)
        elif stan.get("protokol") == 2:
            dane = linia.encode()
            czesci = [dane[i:i + 256 * 1024] for i in range(0, len(dane), 256 * 1024)]
            for i, cz in enumerate(czesci):
                print(json.dumps(dict(type="rpc_chunk", chunkId="rpc-1", index=i, count=len(czesci),
                                      byteLength=len(dane), data=base64.b64encode(cz).decode())), flush=True)
        else:
            print(json.dumps(dict(id=z.get("id"), type="response", command=z.get("command"), success=False,
                                  error="RPC response exceeded the transport limit")), flush=True)


# zdarzenia sesji: tylko te obejmuje `set_event_filter` (odpowiedzi, prompt_result i session_settled idą zawsze)
SESYJNE = {"agent_start", "agent_end", "turn_start", "message_update", "message_end", "tool_execution_start",
           "tool_execution_update", "tool_stream_update", "tool_execution_end", "queue_update", "auto_compaction_end",
           "manual_compaction_start", "manual_compaction_end", "model_changed"}


def tryb():
    return (k / "tryb").read_text().strip() if (k / "tryb").exists() else "ok"


def zapisz_sesje(wiadomosci_uzytkownika, odp):
    if "--session-dir" not in a or "--resume" not in a:
        return
    sd, sid = Path(a[a.index("--session-dir") + 1]), a[a.index("--resume") + 1]
    plik, lisc = sd / f"2026_{sid}.jsonl", k / f"lisc_{sid}"
    rodzic = lisc.read_text() if lisc.exists() else None
    teraz = datetime.datetime.now(datetime.timezone.utc).isoformat()
    linie = [] if plik.exists() else [dict(type="session", version=3, id=sid, timestamp=teraz, cwd=os.getcwd())]
    wpisy = [("user", [{"type": "text", "text": t}]) for t in wiadomosci_uzytkownika]
    wpisy += [("assistant", [{"type": "toolCall", "id": "c1", "name": "bash", "intent": "Sprawdzam GPU",
                              "arguments": {"command": "cat SEKRET"}}]),
              ("toolResult", [{"type": "text", "text": "SEKRET"}]),
              ("assistant", [{"type": "text", "text": odp}])]
    for rola, tresc in wpisy:
        i = uuid.uuid4().hex[:8]
        wiad = dict(role=rola, content=tresc, **({"toolCallId": "c1", "toolName": "bash"} if rola == "toolResult" else {}))
        if rola == "assistant" and tresc[0]["type"] == "text":
            wiad.update(provider="atrapa", model="model-x",
                        usage={"input": 100, "output": 10, "cacheRead": 900, "cacheWrite": 50, "cost": {"total": 0.01}})
        linie.append(dict(type="message", id=i, parentId=rodzic, timestamp=teraz, message=wiad))
        rodzic = i
    sd.mkdir(parents=True, exist_ok=True)
    with plik.open("a") as f:
        for z in linie:
            f.write(json.dumps(z, ensure_ascii=False) + "\n")
    lisc.write_text(rodzic)


def dostarcz(dopiski):
    while stan["kolejka"]:
        s = stan["kolejka"].pop(0)
        e(type="queue_update", steering=list(stan["kolejka"]), followUp=[])
        e(type="message_end", message={"role": "user", "content": [{"type": "text", "text": s}], "steering": True})
        dopiski.append(s)


def koniec(id_, status, **reszta):
    e(type="agent_end", messages=[], isTerminal=True, yielded=True)
    tlo = (k / "praca_po_odpowiedzi").exists()
    if id_:
        e(type="prompt_result", id=id_, agentInvoked=True, status=status, sessionSettled=not tlo, **reszta)
    if tlo:
        while (k / "praca_po_odpowiedzi").exists() and not stan["abort"].wait(0.02):
            pass
    e(type="session_settled")
    stan["tura"] = None


def tura(id_, prompt):
    t = tryb()
    if t not in ("ok", "blad"):
        (k / "tryb").unlink()
    stan["abort"].clear()
    e(type="agent_start")
    dopiski = []
    if prompt is not None:
        e(type="message_end", message={"role": "user", "content": [{"type": "text", "text": prompt}]})
    else:
        dostarcz(dopiski)
    if t == "blad":
        print("model niedostępny", file=sys.stderr, flush=True)
        return koniec(id_, "error", error={"message": "model niedostępny", "retryable": False})
    if t == "limit":                              # limit konta Claude (29.11): 429 z retry-after jak w omp 19.2.1
        return koniec(id_, "error", error={"message": '429 {"type":"error","error":{"type":"rate_limit_error","message":'
                                                      '"This request would exceed your account\'s rate limit."}} '
                                                      "retry-after-ms=1500", "retryable": False})
    if t == "wyjdz":                              # stop usługi: omp dostał sygnał razem ze skrzynką i wyszedł z kodem 0
        os._exit(0)
    if t == "padnij":
        print("omp padł", file=sys.stderr, flush=True)
        os._exit(3)
    if t == "oddaj":                              # skończona sprawa w trakcie tury (29.11): tekst z [[oddaj]] przy narzędziu
        e(type="message_end", message={"role": "assistant", "content": [
            {"type": "text", "text": "[[oddaj]] Pierwsza sprawa gotowa."},
            {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "cat SEKRET"}}]})
    if t == "oddaj_poleceniem":                   # 9.12: wiadomość w trakcie tury poleceniem `jarvo oddaj`, bez tekstu asystenta
        polecenie = "jarvo oddaj <<'EOF'\nPierwsza sprawa gotowa.\nEOF"
        e(type="message_end", message={"role": "assistant", "content": [
            {"type": "thinking", "thinking": "Pierwsza sprawa gotowa."},
            {"type": "toolCall", "id": "c0", "name": "bash", "arguments": {"command": polecenie}}]})
        e(type="tool_execution_start", toolCallId="c0", toolName="bash", intent="", args={"command": polecenie})
        e(type="tool_execution_end", toolCallId="c0", toolName="bash", isError=False,
          result={"content": [{"type": "text", "text": "oddane właścicielowi (23 znaków)"}]})
    e(type="tool_execution_start", toolCallId="c1", toolName="bash", intent="Sprawdzam GPU", args={"command": "cat SEKRET"})
    e(type="tool_execution_end", toolCallId="c1", toolName="bash", isError=False, result={"content": [{"type": "text", "text": "SEKRET"}]})
    if t == "duzo":                               # omp przy każdej linii wysyła całe dotychczasowe wyjście narzędzia
        e(type="tool_execution_start", toolCallId="d1", toolName="bash", intent="Buduję", args={"command": "make"})
        wyjscie = ""
        for i in range(400):
            wyjscie += "x" * 1500 + f" linia {i}\n"
            e(type="tool_stream_update", toolCallId="d1", toolName="bash", update={"tekst": wyjscie})
            e(type="tool_execution_update", toolCallId="d1", toolName="bash", args={"command": "make"},
              partialResult={"content": [{"type": "text", "text": wyjscie}]})
        (k / "czeka").write_text("")
        time.sleep(0.5)
        e(type="tool_execution_end", toolCallId="d1", toolName="bash", isError=False,
          result={"content": [{"type": "text", "text": wyjscie + "KONIEC BUDOWY"}]})
    if t == "spi":
        # atomowo: test czeka na istnienie pliku i od razu czyta pid (21.12: pusty plik pod obciążeniem, int(''))
        (k / "spi.tmp").write_text(str(os.getpid()))
        os.replace(k / "spi.tmp", k / "spi")
        stan["abort"].wait(60)
    if t == "kompresja":                          # kompresja kontekstu w trakcie tury (omp: auto_compaction_end)
        e(type="auto_compaction_end", action="context-full", result={"tokensBefore": 5000}, aborted=False, willRetry=False)
    if t in ("czekaj", "nie_dostarczaj", "kompresja"):
        (k / "czeka").write_text(str(os.getpid()))
        for _ in range(300):
            if stan["kolejka"] or stan["abort"].is_set():
                break
            time.sleep(0.1)
    if stan["abort"].is_set():
        return koniec(id_, "aborted")
    if t != "nie_dostarczaj":
        dostarcz(dopiski)
    for d in ("Gotowe", ", zrobione."):
        e(type="message_update", assistantMessageEvent={"type": "text_delta", "contentIndex": 0, "delta": d})
        e(type="message_update", assistantMessageEvent={"type": "toolcall_delta", "contentIndex": 1, "delta": "SEKRET"})
    e(type="message_end", message={"role": "toolResult", "content": [{"type": "text", "text": "SEKRET"}]})
    odp = "Plan: restart bramy. [[czeka-na-tak]]" if "[plan]" in (prompt or "") else "Gotowe, zrobione."
    if t == "oddaj_poleceniem" and "[powtorka]" in (prompt or ""):
        odp = "Pierwsza sprawa gotowa.\n\nDrugi wynik: 123."
    if dopiski:
        odp += f" Dopiski: {len(dopiski)}."
    stan["odpowiedzi"] += 1
    stan["kontekst"] = 5000
    e(type="message_end", message={"role": "assistant", "content": [{"type": "text", "text": odp}], "provider": "atrapa",
                                   "model": "model-x", "usage": {"input": 100, "output": 10, "cacheRead": 900,
                                                                 "cacheWrite": 50, "cost": {"total": 0.01}}})
    zapisz_sesje(([prompt] if prompt is not None else []) + dopiski, odp)
    koniec(id_, "completed")


def odpowiedz(c, sukces=True, **reszta):
    e(id=c.get("id"), type="response", command=c.get("type"), success=sukces, **reszta)


def statystyki():
    n = stan["odpowiedzi"]
    return {"tokens": {"input": 100 * n, "output": 10 * n, "cacheRead": 900 * n, "cacheWrite": 50 * n},
            "cost": 0.01 * n, "contextUsage": {"tokens": stan["kontekst"], "contextWindow": 200000,
                                               "percent": stan["kontekst"] / 2000}}


e(type="ready", protocolVersion=1, supportedProtocolVersions=[1, 2], maxFrameBytes=1048576)
for linia in sys.stdin:
    try:
        c = json.loads(linia)
    except ValueError:
        continue
    zapis = {**c, **({"images": len(c["images"])} if "images" in c else {})}
    with (k / "rpc.jsonl").open("a") as f:
        f.write(json.dumps(zapis, ensure_ascii=False) + "\n")
    typ = c.get("type")
    if typ == "get_state":
        odpowiedz(c, data={"model": {"provider": "atrapa", "id": "model-x", "contextWindow": 200000},
                           "isStreaming": stan["tura"] is not None, "thinkingLevel": stan.get("myslenie", "medium"),
                           "fastModeEnabled": stan.get("fast", False),
                           **({} if (k / "bez_kontekstu").exists() else {"contextUsage": statystyki()["contextUsage"]})})
    elif typ == "set_thinking_level":
        stan["myslenie"] = c.get("level")
        odpowiedz(c)
    elif typ == "set_fast_mode":
        stan["fast"] = bool(c.get("enabled"))
        odpowiedz(c)
    elif typ == "get_session_stats":
        odpowiedz(c, data=statystyki())
    elif typ == "prompt":
        odpowiedz(c)
        stan["tura"] = threading.Thread(target=tura, args=(c.get("id"), c.get("message")))
        stan["tura"].start()
    elif typ == "steer":
        stan["kolejka"].append(c.get("message"))
        e(type="queue_update", steering=list(stan["kolejka"]), followUp=[])
        odpowiedz(c)
        if stan["tura"] is None:
            stan["tura"] = threading.Thread(target=tura, args=(None, None))
            stan["tura"].start()
    elif typ == "remove_queued_message":
        jest = c.get("message") in stan["kolejka"]
        if jest:
            stan["kolejka"].remove(c.get("message"))
            e(type="queue_update", steering=list(stan["kolejka"]), followUp=[])
        odpowiedz(c, data={"removed": jest})
    elif typ in ("abort", "abort_and_restore_queue"):
        zwrot = [{"text": s} for s in stan["kolejka"]]
        stan["kolejka"].clear()
        stan["abort"].set()
        odpowiedz(c, data={"steering": zwrot, "followUp": []} if typ == "abort_and_restore_queue" else None)
    elif typ == "compact":
        if (k / "compact_blad").exists():
            e(type="manual_compaction_start")
            e(type="manual_compaction_end", aborted=False, skipped=True, errorMessage="Nothing to compact (session too small)")
            odpowiedz(c, False, error="Nothing to compact (session too small)")
        else:
            e(type="manual_compaction_start")
            stan["kontekst"] = 1200
            duzy = (k / "compact_duzy").exists()       # odpowiedź ponad limit jednej ramki (1 MiB)
            wynik = {"summary": "streszczenie" * (120000 if duzy else 1), "firstKeptEntryId": "x",
                     "tokensBefore": 5000, "details": {}}
            e(type="manual_compaction_end", aborted=False, result=wynik)
            odpowiedz(c, data=wynik)
    elif typ == "set_event_filter" and not (k / "stary_omp").exists():
        stan["filtr"] = c.get("events")
        odpowiedz(c, data={"events": c.get("events"), "messageUpdates": c.get("messageUpdates", "full")})
    elif (k / "stary_omp").exists() and typ in ("set_event_filter", "negotiate_protocol"):
        e(type="response", command=typ, success=False, error=f"Unknown command: {typ}")   # przed 18.12 bez `id`
    elif typ == "negotiate_protocol":
        stan["protokol"] = c.get("protocolVersion")
        odpowiedz(c, data={"protocolVersion": 2})
    elif typ == "extension_ui_response":
        pass
    else:
        odpowiedz(c, False, error=f"Unknown command: {typ}")
t = stan["tura"]
if t is not None:
    t.join()
'''


def zrob(katalog: Path) -> Path:
    katalog.mkdir(parents=True, exist_ok=True)
    return atrapy.program(katalog, "omp", KOD)
