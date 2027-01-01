"""Modele na tym komputerze w oknie MODEL (docs/HQ.md „Model na tym komputerze”; 8.12 właściciel: lokalny model ma się
wykrywać sam, bez wpisywania adresu ani polecenia).

- **Wykrywanie.** Serwer zgodny z OpenAI na standardowym porcie 127.0.0.1 (llama-server 8080 i 9931, domyślny port
  llama-server b13077 bez --port; Ollama 11434, LM Studio 1234, vLLM 8000, llama-swap 18080) panel znajduje krótkim
  `GET /v1/models` (0,5 s, wszystkie porty naraz, wynik
  w pamięci 45 s) przy starcie i przy otwarciu okna MODEL. Jego modele stoją w oknie w sekcji „Na tym komputerze”
  (komendy.Wykonawca.opcje) z adresem do podpięcia.
- **Podpięcie.** Pierwszy wybór takiego modelu albo ręczne „Model na tym komputerze” z adresem (`POST /app/lokalne`,
  trasy_aplikacji.py) idzie tym samym kodem co `jarvo local-ai on` (jarvo/local_ai.wlacz aktywnej wersji Jarva:
  dostawca `local-ai` w `providers:` config.yaml każdego profilu, restart bramy tylko bez pracy w toku). Opcjonalny
  klucz serwera trafia do głównego .env jako LOCAL_AI_API_KEY i do profili jak inne klucze API (share_keys). Każde
  zapytanie panelu do podpiętego serwera podaje zapisany klucz (`klucz`), żaden inny adres go nie dostaje; ponowne
  podpięcie tego samego adresu bez wpisywania klucza bierze zapisany.
- **Jedna praca naraz.** `podlacz`, `uruchom` i samonaprawa zmieniają tę samą usługę, więc czekają na siebie (`_praca`),
  także gdy strona, która je zleciła, już się zamknęła. Instalacja czeka na ich koniec, a w jej trakcie serwera nie da
  się uruchomić drugi raz.
- **Powrót do chmury.** mozg.py po podłączeniu dostawcy w chmurze zdejmuje wybór modelu lokalnego (`zdejmij_domyslny`):
  serwer zostaje podpięty, a aktualizacja nie wpisuje go agentom z powrotem.
- **Adres.** Ścieżka pusta = `/v1`. Przez http tylko ten komputer (localhost, 127.0.0.0/8, ::1) i sieć prywatna
  (Tailscale 100.64.0.0/10, 10.0.0.0/8, 192.168.0.0/16; nazwa komputera musi się tam rozwiązać); poza nią tylko https.
  Sprawdzenie to jedno `GET <adres>/models` bez generowania.
"""
from __future__ import annotations

import ipaddress
import json
import os
import re
import socket
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any, Callable, Mapping

PORTY = ((8080, "llama-server"), (8091, "MLX"), (9931, "llama-server"), (11434, "Ollama"), (1234, "LM Studio"),
         (8000, "vLLM"), (18080, "llama-swap"))
DOSTAWCA = "local-ai"                    # = jarvo/local_ai.KLUCZ (dostawca Hermesa w providers: profili)
CZAS_WYKRYCIA_S = 0.5
STOI_S = 10.0                   # tyle sekund bez nowych bajtów: pobieranie stoi, prędkość 0 i bez czasu do końca
PAMIEC_S = 45.0
CZAS_SPRAWDZENIA_S = 5.0
MODELE_MAKS = 200
ODPOWIEDZ_MAKS = 2_000_000
PROG_PARAMETROW_MLD = 8.0                # modele lokalne poniżej 8 mld (dla MoE: aktywnych) → tryb lekki
MIN_OKNO_HERMESA = 64_000                # agent/model_metadata.py: także sesja bez narzędzi
PROG_PREFILL_PELNY = 800.0               # zmierzone czytanie ≥ 800 t/s: pełny prompt (~47 tys.) w ok. minutę → pełny
SIECI_PRYWATNE = tuple(ipaddress.ip_network(s) for s in ("100.64.0.0/10", "10.0.0.0/8", "192.168.0.0/16"))
KLUCZ_ENV = "LOCAL_AI_API_KEY"           # = jarvo/local_ai.KLUCZ_ENV

BLEDY = {
    "zly_adres": ("To nie jest adres serwera modelu. Wpisz na przykład http://127.0.0.1:8080/v1.",
                  "This is not a model server address. Enter for example http://127.0.0.1:8080/v1."),
    "adres_zewnetrzny": ("Bez https łączę się tylko z tym komputerem i siecią prywatną (Tailscale, 192.168.x.x, "
                         "10.x.x.x). Inny adres podaj z https.",
                         "Without https I only connect to this computer and the private network (Tailscale, "
                         "192.168.x.x, 10.x.x.x). Give any other address with https."),
    "brak_serwera": ("Pod {adres} nic nie odpowiada. Sprawdź, czy serwer modelu działa (np. llama-server --port 8080).",
                     "Nothing answers at {adres}. Check that the model server is running (e.g. llama-server --port 8080)."),
    "klucz": ("Serwer pod {adres} nie wpuszcza bez klucza albo odrzucił ten klucz. Wpisz klucz API serwera.",
              "The server at {adres} needs a key or rejected this one. Enter the server's API key."),
    "nie_openai": ("Pod {adres} działa coś innego niż API zgodne z OpenAI (nie ma listy /models).",
                   "Something other than an OpenAI compatible API runs at {adres} (no /models list)."),
    "brak_modeli": ("Serwer pod {adres} odpowiada, ale nie ma żadnego modelu. Wczytaj model i spróbuj jeszcze raz.",
                    "The server at {adres} answers but has no model. Load a model and try again."),
    "instalacja_trwa": ("Trwa instalacja modelu na tym komputerze. Serwer uruchomi się sam, gdy się skończy.",
                        "A model is being installed on this computer. The server starts by itself when it finishes."),
    "brak_instalacji": ("Ta instalacja nie ma kodu Jarva do zapisu ustawień modelu (testy albo brak instalacji).",
                        "This installation has no Jarvo code to save model settings (container or tests)."),
}
# wynik restartu bramy po podpięciu (jarvo/telefon.restart_bramy_gdy_wolno) → zdanie dla właściciela
RESTART = {
    "zrestartowana": ("Brama Jarva wstała na nowo z tym serwerem: modele działają od następnej wiadomości.",
                      "Jarvo's gateway restarted with this server: the models work from the next message."),
    "bez_zmian": ("Ten serwer był już podłączony.", "This server was already connected."),
    "nie_dziala": ("Brama Jarva teraz nie działa: modele zadziałają, gdy wstanie.",
                   "Jarvo's gateway is not running: the models work once it starts."),
    "bez_nadzorcy": ("Brama Jarva działa bez nadzorcy: modele zadziałają po jej restarcie.",
                     "Jarvo's gateway runs without the supervisor: the models work after it restarts."),
    "karty": ("Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym "
              "restarcie.", "Agents are working ({opis}), so the gateway is not restarted. The models work after "
                            "its next restart."),
    "praca": ("Agenci teraz pracują ({opis}), więc brama zostaje bez restartu. Modele zadziałają po jej następnym "
              "restarcie.", "Agents are working ({opis}), so the gateway is not restarted. The models work after "
                            "its next restart."),
    "nie_sprawdze": ("Nie sprawdziłem pracy agentów, więc brama zostaje bez restartu. Modele zadziałają po jej "
                     "następnym restarcie.", "I could not check the agents' work, so the gateway is not restarted. "
                                             "The models work after its next restart."),
    "blad": ("Restart bramy się nie udał ({opis}). Modele zadziałają po jej następnym restarcie.",
             "The gateway restart failed ({opis}). The models work after its next restart."),
}


class BladLokalnego(Exception):
    """kod z BLEDY; komunikat po polsku i angielsku z adresem."""

    def __init__(self, kod: str, adres: str = ""):
        pl, en = BLEDY[kod]
        super().__init__(pl.format(adres=adres))
        self.kod, self.komunikat, self.komunikat_en = kod, pl.format(adres=adres), en.format(adres=adres)


PREFILL_METRYKI_MIN = 2000      # tokenów promptu w licznikach serwera, zanim średnia coś znaczy
_GEN_TOKENY_SUFIKSY = (
    "tokens_predicted_total", "predicted_tokens_total", "generation_tokens_total",
    "completion_tokens_total", "output_tokens_total", "decode_tokens_total",
)
_GEN_SEKUNDY_SUFIKSY = (
    "tokens_predicted_seconds_total", "predicted_tokens_seconds_total", "generation_seconds_total",
    "completion_seconds_total", "output_seconds_total", "decode_seconds_total",
)
_GEN_TEMPO_SUFIKSY = (
    "predicted_tokens_seconds", "generation_tokens_per_second", "decode_tokens_per_second",
)


def _pierwsza_metryka(wartosci: Mapping[str, float], sufiksy: tuple[str, ...]) -> float | None:
    for suf in sufiksy:
        for k, v in wartosci.items():
            if k.endswith(suf):
                return v
    return None


def _prywatny(ip: str) -> bool:
    a = ipaddress.ip_address(ip.split("%", 1)[0])
    if isinstance(a, ipaddress.IPv6Address) and a.ipv4_mapped:
        a = a.ipv4_mapped
    return a.is_loopback or any(a.version == n.version and a in n for n in SIECI_PRYWATNE)


def _host_lokalny(host: str, rozwiaz: Callable) -> bool:
    if host.lower() == "localhost":
        return True
    try:
        return _prywatny(host)
    except ValueError:
        pass
    try:
        adresy = {x[4][0] for x in rozwiaz(host, None)}
    except OSError:
        return False
    return bool(adresy) and all(_prywatny(str(a)) for a in adresy)


def adres_serwera(tekst: str, *, rozwiaz: Callable = socket.getaddrinfo) -> str:
    """Adres API do zapisu (`schemat://host[:port]/ścieżka`, pusta ścieżka = /v1) albo BladLokalnego `zly_adres` /
    `adres_zewnetrzny`."""
    t = (tekst or "").strip()
    if not t or len(t) > 300 or any(c.isspace() for c in t):
        raise BladLokalnego("zly_adres")
    if "://" not in t:
        t = "http://" + t
    try:
        p = urllib.parse.urlsplit(t)
        p.port                                          # noqa: B018  zły port = ValueError
    except ValueError:
        raise BladLokalnego("zly_adres") from None
    if p.scheme not in ("http", "https") or not p.hostname or p.username or p.password or p.query or p.fragment:
        raise BladLokalnego("zly_adres")
    if p.scheme == "http" and not _host_lokalny(p.hostname, rozwiaz):
        raise BladLokalnego("adres_zewnetrzny")
    return urllib.parse.urlunsplit((p.scheme, p.netloc, p.path.rstrip("/") or "/v1", "", ""))


def _okno_z_katalogu_mlx(model_id: str) -> int:
    """Jeśli `model_id` z `/v1/models` serwera MLX to ścieżka lokalnego katalogu z `config.json`, odczytuje
    `max_position_embeddings` (albo 0, gdy to nie katalog modelu)."""
    if not model_id or ("\n" in model_id) or ("\0" in model_id):
        return 0
    if not (model_id.startswith("/") or (len(model_id) > 2 and model_id[1] == ":")):
        return 0
    cfg_p = Path(model_id) / "config.json"
    if not cfg_p.is_file():
        return 0
    try:
        cfg = json.loads(cfg_p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0
    if not isinstance(cfg, dict):
        return 0
    txt = cfg.get("text_config") if isinstance(cfg.get("text_config"), dict) else cfg
    for zrodlo in (txt, cfg):
        n = zrodlo.get("max_position_embeddings") or zrodlo.get("max_sequence_length")
        if isinstance(n, int) and not isinstance(n, bool) and n > 0:
            return n
    return 0


def sprawdz(adres: str, klucz: str = "", czas: float = CZAS_SPRAWDZENIA_S) -> dict[str, dict]:
    """Modele serwera z `GET <adres>/models` (kształt jarvo/local_ai.modele: {id: {"context_length": n}}) albo
    BladLokalnego `brak_serwera` / `klucz` / `nie_openai` / `brak_modeli`. Bez przekierowań (adres sprawdzony
    wyżej nie może prowadzić gdzie indziej)."""
    prosba = urllib.request.Request(adres.rstrip("/") + "/models",
                                    headers={"Accept": "application/json",
                                             **({"Authorization": f"Bearer {klucz}"} if klucz else {})})
    otwieracz = urllib.request.build_opener(_BezPrzekierowan)
    try:
        with otwieracz.open(prosba, timeout=czas) as r:
            surowe = r.read(ODPOWIEDZ_MAKS + 1)
    except urllib.error.HTTPError as e:
        raise BladLokalnego("klucz" if e.code in (401, 403) else "nie_openai", adres) from None
    except (OSError, ValueError):
        raise BladLokalnego("brak_serwera", adres) from None
    try:
        dane = json.loads(surowe[:ODPOWIEDZ_MAKS].decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise BladLokalnego("nie_openai", adres) from None
    if not isinstance(dane, dict) or not isinstance(dane.get("data"), list):
        raise BladLokalnego("nie_openai", adres)
    out: dict[str, dict] = {}
    for m in dane["data"][:MODELE_MAKS]:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str) or not m["id"].strip():
            continue
        meta = m.get("meta") if isinstance(m.get("meta"), dict) else {}
        n = m.get("context_length") or m.get("context_window") or meta.get("n_ctx") or meta.get("n_ctx_train")
        if not (isinstance(n, int) and n > 0):
            n = _okno_z_katalogu_mlx(m["id"])
        out[m["id"]] = {"context_length": int(n)} if isinstance(n, int) and n > 0 else {}
        if m.get("owned_by") == "llamacpp":
            out[m["id"]]["owned_by"] = "llamacpp"
    if not out:
        raise BladLokalnego("brak_modeli", adres)
    return out


_MOE_NAZWA_RE = re.compile(r"(?<![a-z0-9])(\d+(?:[.,]\d+)?)\s*b[-_ ]+a(\d+(?:[.,]\d+)?)\s*b(?![a-z0-9])", re.I)
_MOE_AKTYWNE_RE = re.compile(r"(?<![a-z0-9])a(\d+(?:[.,]\d+)?)\s*b(?![a-z0-9])", re.I)
_MOE_RAZY_RE = re.compile(r"(?<![a-z0-9])(\d+)\s*x\s*(\d+(?:[.,]\d+)?)\s*b(?![a-z0-9])", re.I)
_MYSLNIK_B_RE = re.compile(r"(?<![a-z0-9.,])(\d+)-(\d+)\s*b(?![a-z0-9])", re.I)
_ROZMIAR_B_RE = re.compile(r"(?<![a-z0-9])(\d+(?:[.,]\d+)?)\s*b(?![a-z0-9])", re.I)
_ROZMIAR_M_RE = re.compile(r"(?<![a-z0-9])(\d+(?:[.,]\d+)?)\s*m(?![a-z0-9])", re.I)


def _liczba_mld(tekst: str) -> float | None:
    try:
        v = float(str(tekst).replace(",", "."))
    except ValueError:
        return None
    return v if 0.05 <= v <= 10000.0 else None


def parsuj_parametry_z_nazwy(tekst: str) -> tuple[float | None, float | None]:
    """(parametry_mld, aktywne_mld) z nazwy modelu albo `general.size_label` (np. `15B-A2.5B`, `qwen3-1-7b`, `8x7B`)."""
    s = str(tekst or "").strip()
    if not s:
        return None, None
    m = _MOE_NAZWA_RE.search(s)
    if m:
        c, a = _liczba_mld(m.group(1)), _liczba_mld(m.group(2))
        if c is not None and a is not None and a <= c:
            return c, a
    m = _MOE_RAZY_RE.search(s)
    if m:
        ile, szt = int(m.group(1)), _liczba_mld(m.group(2))
        if ile >= 2 and szt is not None:
            cal = round(ile * szt, 2)
            akt = round(min(cal, 2.0 * szt), 2)
            return cal, akt
    cal = None
    m = _MYSLNIK_B_RE.search(s)
    if m:
        cal = _liczba_mld(f"{m.group(1)}.{m.group(2)}")
    if cal is None:
        m = _ROZMIAR_B_RE.search(s)
        if m:
            cal = _liczba_mld(m.group(1))
    if cal is None:
        m = _ROZMIAR_M_RE.search(s)
        if m:
            v = _liczba_mld(m.group(1))
            if v is not None and v >= 50:
                cal = round(v / 1000.0, 3)
    if cal is None:
        return None, None
    ma = _MOE_AKTYWNE_RE.search(s)
    if ma:
        akt = _liczba_mld(ma.group(1))
        if akt is not None and akt <= cal:
            return cal, akt
    return cal, cal


def _parametry_z_architektury(warstwy: int, wymiar: int, glowy: int, glowy_kv: int,
                              wymiar_glowy: int, ffn: int, *, vocab: int = 128_000,
                              eksperci: int = 0, eksperci_aktywni: int = 0,
                              ffn_eksperta: int = 0, ffn_wspolny: int = 0,
                              tied: bool = False) -> tuple[float | None, float | None]:
    """Szacunek (parametry_mld, aktywne_mld) ze struktury warstw transformera (GGUF / MLX config.json)."""
    if warstwy <= 0 or wymiar <= 0:
        return None, None
    hd = wymiar_glowy if wymiar_glowy > 0 else (wymiar // glowy if glowy > 0 else 0)
    nh = glowy if glowy > 0 else (wymiar // hd if hd > 0 else 1)
    nkv = glowy_kv if glowy_kv > 0 else nh
    attn = wymiar * (nh * hd + 2 * nkv * hd + nh * hd) if hd > 0 else 4 * wymiar * wymiar
    if eksperci > 1 and eksperci_aktywni > 0:
        ef = ffn_eksperta or ffn
        if ef <= 0:
            return None, None
        mlp_all = eksperci * 3 * wymiar * ef + (3 * wymiar * ffn_wspolny if ffn_wspolny > 0 else 0)
        mlp_act = min(eksperci, eksperci_aktywni) * 3 * wymiar * ef + (
            3 * wymiar * ffn_wspolny if ffn_wspolny > 0 else 0)
    else:
        if ffn <= 0:
            return None, None
        mlp_all = mlp_act = 3 * wymiar * ffn
    emb = (1 if tied else 2) * max(32_000, vocab) * wymiar
    cal = (warstwy * (attn + mlp_all) + emb) / 1e9
    akt = (warstwy * (attn + mlp_act) + emb) / 1e9
    return round(cal, 2), round(akt, 2)


def _parametry_z_configu_mlx(katalog: Path | str) -> dict[str, Any]:
    """Rozmiar modelu i okno z `config.json` katalogu MLX: {parametry_mld, aktywne_mld, okno_treningowe, zrodlo}."""
    cfg_p = Path(katalog) / "config.json"
    if not cfg_p.is_file():
        return {}
    try:
        cfg = json.loads(cfg_p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    if not isinstance(cfg, dict):
        return {}
    txt = cfg.get("text_config") if isinstance(cfg.get("text_config"), dict) else cfg
    out: dict[str, Any] = {}
    for zrodlo in (txt, cfg):
        n = zrodlo.get("max_position_embeddings") or zrodlo.get("max_sequence_length")
        if isinstance(n, int) and not isinstance(n, bool) and n > 0:
            out["okno_treningowe"] = n
            break
    warstwy = int(txt.get("num_hidden_layers") or cfg.get("num_hidden_layers") or 0)
    wymiar = int(txt.get("hidden_size") or cfg.get("hidden_size") or 0)
    glowy = int(txt.get("num_attention_heads") or cfg.get("num_attention_heads") or 0)
    glowy_kv = int(txt.get("num_key_value_heads") or cfg.get("num_key_value_heads") or glowy)
    hd = int(txt.get("head_dim") or cfg.get("head_dim") or 0)
    ffn = int(txt.get("intermediate_size") or cfg.get("intermediate_size") or 0)
    eksperci = int(txt.get("num_experts") or txt.get("num_local_experts") or cfg.get("num_experts")
                   or cfg.get("num_local_experts") or 0)
    akt_e = int(txt.get("num_experts_per_tok") or cfg.get("num_experts_per_tok") or 0)
    ffn_e = int(txt.get("moe_intermediate_size") or cfg.get("moe_intermediate_size") or 0)
    ffn_w = int(txt.get("shared_expert_intermediate_size") or cfg.get("shared_expert_intermediate_size") or 0)
    vocab = int(txt.get("vocab_size") or cfg.get("vocab_size") or 128_000)
    tied = bool(txt.get("tie_word_embeddings", cfg.get("tie_word_embeddings", False)))
    cal, akt = _parametry_z_architektury(warstwy, wymiar, glowy, glowy_kv, hd, ffn, vocab=vocab,
                                         eksperci=eksperci, eksperci_aktywni=akt_e,
                                         ffn_eksperta=ffn_e, ffn_wspolny=ffn_w, tied=tied)
    if cal is not None:
        out.update(parametry_mld=cal, aktywne_mld=akt, zrodlo="mlx", szacunek=False)
    return out


def _parametry_z_gguf(sciezka: Path | str, metadane_fn: Callable[[Path | str], dict] | None = None) -> dict[str, Any]:
    """Rozmiar modelu i okno treningowe z nagłówka GGUF (`lokalny_instalator.metadane_gguf`)."""
    p = Path(sciezka)
    if not p.is_file():
        return {}
    if metadane_fn is None:
        try:
            from jarvo import lokalny_instalator
            metadane_fn = lokalny_instalator.metadane_gguf
        except Exception:
            return {}
    meta = metadane_fn(p) or {}
    if not isinstance(meta, dict) or not meta:
        return {}
    out: dict[str, Any] = {}
    if isinstance(meta.get("okno_treningu"), int) and meta["okno_treningu"] > 0:
        out["okno_treningowe"] = int(meta["okno_treningu"])
    eksperci = int(meta.get("eksperci") or 0)
    akt_e = int(meta.get("eksperci_aktywni") or 0)
    cal = akt = None
    if meta.get("rozmiar_etykieta"):
        cal, akt = parsuj_parametry_z_nazwy(str(meta["rozmiar_etykieta"]))
    if cal is None:
        cal, akt = _parametry_z_architektury(
            int(meta.get("warstwy") or 0), int(meta.get("wymiar") or 0), int(meta.get("glowy") or 0),
            int(meta.get("glowy_kv") or 0), int(meta.get("wymiar_klucza") or 0), int(meta.get("ffn") or 0),
            eksperci=eksperci, eksperci_aktywni=akt_e,
            ffn_eksperta=int(meta.get("ffn_eksperta") or 0), ffn_wspolny=int(meta.get("ffn_wspolny") or 0))
    elif eksperci > 1 and akt_e > 0 and akt == cal:
        udzial = min(1.0, 0.12 + 0.88 * (akt_e / eksperci))
        akt = round(cal * udzial, 2)
    if cal is not None:
        out.update(parametry_mld=cal, aktywne_mld=akt, zrodlo="gguf", szacunek=False)
    return out


def _sciezka_modelu_ze_stanu(stan: Mapping | None) -> str:
    if not isinstance(stan, Mapping):
        return ""
    if stan.get("model_plik"):
        return str(stan["model_plik"])
    argv = stan.get("argv")
    if isinstance(argv, list):
        for flaga in ("--model", "-m"):
            if flaga in argv[:-1]:
                return str(argv[argv.index(flaga) + 1])
    return ""


def _alias_ze_stanu(stan: Mapping | None) -> str:
    if not isinstance(stan, Mapping):
        return ""
    argv = stan.get("argv")
    if isinstance(argv, list) and "--alias" in argv[:-1]:
        return str(argv[argv.index("--alias") + 1])
    return str(stan.get("model_api_id") or stan.get("model_id") or "")


def _int_dodatni(v: Any) -> int | None:
    return int(v) if isinstance(v, int) and not isinstance(v, bool) and v > 0 else None


def rozmiary(adres: str, klucz: str = "", *, czas: float = CZAS_SPRAWDZENIA_S,
             stan_uslugi: Mapping[str, Any] | None = None,
             metadane_gguf_fn: Callable[[Path | str], dict] | None = None) -> dict[str, dict[str, Any]]:
    """Szczegóły rozmiarów modeli z `GET <adres>/models` z osobnym oknem uruchomionym i treningowym oraz liczbą
    parametrów (kolejność: metadane serwera → nagłówek GGUF / `config.json` MLX → nazwa modelu z `szacunek: True`)."""
    prosba = urllib.request.Request(adres.rstrip("/") + "/models",
                                    headers={"Accept": "application/json",
                                             **({"Authorization": f"Bearer {klucz}"} if klucz else {})})
    otwieracz = urllib.request.build_opener(_BezPrzekierowan)
    try:
        with otwieracz.open(prosba, timeout=czas) as r:
            surowe = r.read(ODPOWIEDZ_MAKS + 1)
    except urllib.error.HTTPError as e:
        raise BladLokalnego("klucz" if e.code in (401, 403) else "nie_openai", adres) from None
    except (OSError, ValueError):
        raise BladLokalnego("brak_serwera", adres) from None
    try:
        dane = json.loads(surowe[:ODPOWIEDZ_MAKS].decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise BladLokalnego("nie_openai", adres) from None
    if not isinstance(dane, dict) or not isinstance(dane.get("data"), list):
        raise BladLokalnego("nie_openai", adres)
    sciezka_stanu = _sciezka_modelu_ze_stanu(stan_uslugi)
    alias_stanu = _alias_ze_stanu(stan_uslugi)
    okno_stanu = _int_dodatni((stan_uslugi or {}).get("kontekst"))
    out: dict[str, dict[str, Any]] = {}
    for m in dane["data"][:MODELE_MAKS]:
        if not isinstance(m, dict) or not isinstance(m.get("id"), str) or not m["id"].strip():
            continue
        mid = m["id"]
        meta = m.get("meta") if isinstance(m.get("meta"), dict) else {}
        okno_ur = _int_dodatni(m.get("context_length")) or _int_dodatni(m.get("context_window")) \
            or _int_dodatni(meta.get("n_ctx"))
        okno_tr = _int_dodatni(meta.get("n_ctx_train"))
        pasuje_stan = bool(stan_uslugi) and (
            mid in (alias_stanu, sciezka_stanu) or (len(dane["data"]) == 1 and bool(sciezka_stanu)))
        if okno_ur is None and pasuje_stan and okno_stanu:
            okno_ur = okno_stanu
        param: float | None = None
        akt: float | None = None
        zrodlo = "nieznane"
        szacunek = False
        n_params = meta.get("n_params") or m.get("n_params") or m.get("parameters")
        if isinstance(n_params, (int, float)) and not isinstance(n_params, bool) and n_params > 1e6:
            param = round(float(n_params) / 1e9, 2)
            akt = param
            zrodlo = "serwer"
        # 2. GGUF / MLX na dysku (ścieżka z id albo ze stanu lokalnego serwera)
        kandydaci = [mid] + ([sciezka_stanu] if pasuje_stan and sciezka_stanu and sciezka_stanu != mid else [])
        for k in kandydaci:
            if not k or "\n" in k or "\0" in k:
                continue
            kp = Path(k)
            if kp.is_file() and kp.suffix.lower() == ".gguf":
                inf = _parametry_z_gguf(kp, metadane_gguf_fn)
            elif kp.is_dir() and (kp / "config.json").is_file():
                inf = _parametry_z_configu_mlx(kp)
            else:
                inf = {}
            if not inf:
                continue
            if okno_tr is None and inf.get("okno_treningowe"):
                okno_tr = int(inf["okno_treningowe"])
            if inf.get("parametry_mld") is not None:
                # GGUF/MLX wygrywa z gołym n_params, bo rozróżnia MoE (aktywne vs całkowite)
                if param is None or (inf.get("aktywne_mld") != inf.get("parametry_mld")):
                    param = float(inf["parametry_mld"])
                    akt = float(inf["aktywne_mld"])
                    zrodlo = str(inf["zrodlo"])
                    szacunek = False
            break
        # 3. Nazwa modelu: ostatnia deska (szacunek) albo doprecyzowanie aktywnych parametrów MoE (np. -A2.5B)
        naz_cal, naz_akt = parsuj_parametry_z_nazwy(mid)
        if naz_cal is None and isinstance(m.get("name"), str):
            # 12.12: id „qwen4-sc117” bez rozmiaru, a llama-swap podaje nazwę „Qwen4 35B-A3B SC117 …”
            naz_cal, naz_akt = parsuj_parametry_z_nazwy(m["name"])
        if naz_cal is None and pasuje_stan and sciezka_stanu:
            naz_cal, naz_akt = parsuj_parametry_z_nazwy(Path(sciezka_stanu).name)
        if param is None and naz_cal is not None:
            param, akt, zrodlo, szacunek = naz_cal, naz_akt, "szacunek", True
        elif param is not None and akt == param and naz_akt is not None and naz_cal is not None and naz_akt < naz_cal:
            akt = naz_akt
        out[mid] = {
            "okno_uruchomione": okno_ur,
            "okno_treningowe": okno_tr,
            "parametry_mld": param,
            "aktywne_mld": akt if akt is not None else param,
            "zrodlo": zrodlo,
            "szacunek": szacunek,
        }
    return out


def _fmt_mld(v: float, *, pl: bool = True) -> str:
    s = f"{v:.1f}".rstrip("0").rstrip(".")
    return f"{s.replace('.', ',')} mld" if pl else f"{s}B"


def _fmt_okno(n: int, *, pl: bool = True) -> str:
    return f"{int(n):,}".replace(",", " " if pl else ",")


def _etykieta_rozmiaru(param: float | None, akt: float | None, szacunek: bool, *, pl: bool = True) -> str:
    if param is None:
        return ""
    if akt is not None and akt < param - 0.05:
        baza = (f"model {_fmt_mld(param, pl=True)}, {_fmt_mld(akt, pl=True)} aktywnych" if pl
                else f"{_fmt_mld(param, pl=False)} model, {_fmt_mld(akt, pl=False)} active")
    else:
        baza = f"model {_fmt_mld(param, pl=True)}" if pl else f"{_fmt_mld(param, pl=False)} model"
    if szacunek:
        return f"{baza}, szacunek" if pl else f"{baza}, estimate"
    return baza


def tryb_dla(model: str, dostawca: str, wybor: str = "", info: Mapping[str, Any] | None = None) -> dict[str, Any]:
    """Decyzja trybu rozmowy z Jarvem (`lekki` albo `pelny`) z powodem PL/EN.

    Reguła:
    1. Dostawca inny niż `local-ai` -> zawsze `pelny` (wybór trybu dotyczy tylko modelu lokalnego).
    2. Ręczny wybór w wątku (`wybor` = `lekki` | `pelny`) wygrywa.
    3. Za małe okno uruchomionego serwera blokuje oba tryby. Sam rozmiar treningowy nie jest pomiarem serwera.
    4. Zmierzone czytanie promptu (`info["prefill_ts"]`, t/s): od PROG_PREFILL_PELNY -> `pelny`, poniżej -> `lekki`.
    5. Bez pomiaru: model poniżej 8 mld parametrów (dla MoE: aktywnych) -> `lekki`.
    6. Rozmiar nieznany -> `pelny` z flagą `nieznany_rozmiar: True`."""
    dost = str(dostawca or "").strip().lower().removeprefix("custom:")
    wyb = str(wybor or "").strip().lower()
    if wyb not in ("lekki", "pelny") or dost != DOSTAWCA:
        wyb = ""
    inf = dict(info) if isinstance(info, Mapping) else {}
    param = inf.get("parametry_mld")
    akt = inf.get("aktywne_mld")
    if param is None and dost == DOSTAWCA and model:
        c, a = parsuj_parametry_z_nazwy(model)
        if c is not None:
            param, akt, inf["szacunek"], inf["zrodlo"] = c, a, True, "szacunek"
    szac = bool(inf.get("szacunek"))
    okno_ur = _int_dodatni(inf.get("okno_uruchomione"))
    okno_tr = _int_dodatni(inf.get("okno_treningowe"))
    okno = okno_ur or okno_tr
    efektywne = float(akt) if akt is not None else (float(param) if param is not None else None)
    try:
        prefill = float(inf.get("prefill_ts") or 0) or None
    except (TypeError, ValueError):
        prefill = None
    rozm_pl = _etykieta_rozmiaru(param, akt, szac, pl=True)
    rozm_en = _etykieta_rozmiaru(param, akt, szac, pl=False)

    nieznany = False
    if dost != DOSTAWCA:
        auto_tryb, auto_kod = "pelny", "chmura"
        auto_pl, auto_en = "Pełny Jarvo", "Full Jarvo"
    elif okno_ur is None and okno_tr is not None and okno_tr < MIN_OKNO_HERMESA:
        o = okno_tr
        auto_tryb, auto_kod = "lekki", "male_okno_treningu"
        auto_pl = f"Tryb lekki: okno {_fmt_okno(o, pl=True)} tokenów (poniżej 64 000)"
        auto_en = f"Light mode: window {_fmt_okno(o, pl=False)} tokens (below 64,000)"
    elif prefill is not None and prefill >= PROG_PREFILL_PELNY:
        auto_tryb, auto_kod = "pelny", "szybki_prefill"
        auto_pl = f"Pełny Jarvo: model czyta {prefill:.0f} tokenów na sekundę"
        auto_en = f"Full Jarvo: the model reads {prefill:.0f} tokens per second"
    elif prefill is not None:
        auto_tryb, auto_kod = "lekki", "wolny_prefill"
        auto_pl = (f"Tryb lekki: model czyta {prefill:.0f} tokenów na sekundę, pełna instrukcja "
                   f"(ok. 47 tys.) zajęłaby ok. {47000 / prefill / 60:.0f} min")
        auto_en = (f"Light mode: the model reads {prefill:.0f} tokens per second, the full prompt "
                   f"(about 47k) would take about {47000 / prefill / 60:.0f} min")
    elif efektywne is not None and efektywne < PROG_PARAMETROW_MLD:
        auto_tryb, auto_kod = "lekki", "maly_model"
        auto_pl = f"Tryb lekki: krótka instrukcja, bez narzędzi floty ({rozm_pl})"
        auto_en = f"Light mode: short prompt, no fleet tools ({rozm_en})"
    elif efektywne is None:
        auto_tryb, auto_kod, nieznany = "pelny", "nieznany_rozmiar", True
        auto_pl = "Nie znam rozmiaru modelu lokalnego, więc używam trybu pełnego. Możesz przełączyć przez /tryb lekki."
        auto_en = "Local model size is unknown, so full mode is used. You can switch with /tryb lekki."
    else:
        auto_tryb, auto_kod = "pelny", "duzy_model"
        auto_pl = f"Pełny Jarvo ({rozm_pl})" if rozm_pl else "Pełny Jarvo"
        auto_en = f"Full Jarvo ({rozm_en})" if rozm_en else "Full Jarvo"

    if wyb == "lekki":
        tryb, zrodlo, kod = "lekki", "reczny", "reczny_lekki"
        pl = f"Tryb lekki (wybrany ręcznie{': ' + rozm_pl if rozm_pl else ''})"
        en = f"Light mode (manual{': ' + rozm_en if rozm_en else ''})"
        nieznany = False
    elif wyb == "pelny":
        tryb, zrodlo, kod = "pelny", "reczny", "reczny_pelny"
        pl = f"Pełny Jarvo (wybrany ręcznie{': ' + rozm_pl if rozm_pl else ''})"
        en = f"Full Jarvo (manual{': ' + rozm_en if rozm_en else ''})"
        nieznany = False
    else:
        tryb, zrodlo, kod, pl, en = auto_tryb, "auto", auto_kod, auto_pl, auto_en

    if dost == DOSTAWCA and okno_ur is not None and okno_ur < MIN_OKNO_HERMESA:
        kod = "lokalny_okno"
        pl = (f"Serwer ma okno {_fmt_okno(okno_ur)} tokenów. Oba tryby wymagają co najmniej "
              f"{_fmt_okno(MIN_OKNO_HERMESA)}. Zwiększ okno serwera lub wybierz inny model.")
        en = (f"The server has a {_fmt_okno(okno_ur, pl=False)} token window. Both modes require at least "
              f"{_fmt_okno(MIN_OKNO_HERMESA, pl=False)}. Increase the server context or select another model.")
    return {
        "tryb": tryb,
        "wybor": wyb or "auto",
        "zrodlo": zrodlo,
        "powod_kod": kod,
        "powod": pl,
        "powod_en": en,
        "parametry_mld": param,
        "aktywne_mld": akt if akt is not None else param,
        "okno": okno,
        "okno_uruchomione": okno_ur,
        "okno_treningowe": okno_tr,
        "szacunek": szac,
        "nieznany_rozmiar": nieznany,
        "zrodlo_rozmiaru": str(inf.get("zrodlo") or "nieznane"),
        "prefill_ts": prefill,
        "lokalny": dost == DOSTAWCA,
    }


def _po_angielsku(pl: str) -> str:
    """Powód błędu instalacji bez własnej wersji angielskiej (jarvo/angielski.py z kodu instalacji)."""
    try:
        from jarvo import angielski
    except ImportError:
        return pl
    return angielski.opis(pl)


class _BezPrzekierowan(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_a, **_k):
        return None


class Lokalne:
    """Wykrywanie serwerów na tym komputerze i podpięcie (jarvo/local_ai.py aktywnej wersji: JARVO_ROOT i JARVO_REPO
    w otoczeniu panelu). `modul`: () → (moduł local_ai, Uklad) zamiast kodu z JARVO_REPO (testy). `zapisz_klucz`:
    klucz serwera do głównego .env i profili (plugin_api). Wołać przez asyncio.to_thread."""

    Blad = BladLokalnego

    def __init__(self, env: dict | None = None, *, porty=PORTY, host: str = "127.0.0.1",
                 czas: float = CZAS_WYKRYCIA_S, pamiec_s: float = PAMIEC_S,
                 modul: Callable[[], tuple[Any, Any]] | None = None,
                 zapisz_klucz: Callable[[str], None] | None = None,
                 instalator: Callable[[], tuple[Any, Any, Path]] | None = None):
        self.env = dict(os.environ if env is None else env)
        root, app = self.env.get("JARVO_ROOT"), self.env.get("JARVO_REPO")
        self.app = Path(app) if root and app and (Path(app) / "jarvo" / "local_ai.py").is_file() else None
        self.porty, self.host, self.czas, self.pamiec_s = tuple(porty), host, czas, pamiec_s
        self._modul_z, self.zapisz_klucz, self._instalator_z = modul, zapisz_klucz, instalator
        self._zamek = threading.Lock()
        self._wynik: list[dict] | None = None
        self._t = 0.0
        self._rozmiary_cache: dict[str, dict[str, Any]] | None = None
        self._rozmiary_t = 0.0
        self._plan_cache: dict | None = None
        self._plan_t = 0.0
        self._inst_zamek = threading.Lock()
        self._praca = threading.Lock()                  # jedna zmiana serwera naraz: podlacz, uruchom, samonapraw
        self._naprawa_trwa = False
        self._inst_ruch = 0.0                           # kiedy przybyło bajtów (time.monotonic)
        # zmierzone czytanie promptu (REACTOR) dla (model, adres serwera), t/s; None, gdy pomiar jest innego modelu
        self.prefill_fn: Callable[[str, str], float | None] | None = None
        self._instalacja: dict[str, Any] = {"trwa": False, "etap": "", "opis": "", "opis_en": "",
                                            "procent": 0, "pobrano": 0, "razem": 0,
                                            "predkosc_bps": 0, "eta_s": None,
                                            "blad": "", "blad_en": "", "kod_bledu": "", "wynik": None}

    @property
    def dostepne(self) -> bool:
        return self._modul_z is not None or self._instalator_z is not None or self.app is not None

    def _modul_instalatora(self):
        if self._instalator_z is not None:
            return self._instalator_z()
        if self.app is None:
            raise BladLokalnego("brak_instalacji")
        if str(self.app) not in sys.path:
            sys.path.append(str(self.app))
        from jarvo import lokalny_instalator, przy_uzyciu
        return lokalny_instalator, przy_uzyciu.uklad(self.env), self.app

    def _modul(self):
        if self._modul_z is not None:
            return self._modul_z()
        if self.app is None:
            raise BladLokalnego("brak_instalacji")
        if str(self.app) not in sys.path:
            sys.path.append(str(self.app))            # na końcu: moduły Hermesa wygrywają z katalogami repo Jarva
        from jarvo import local_ai, przy_uzyciu
        return local_ai, przy_uzyciu.uklad(self.env)

    def klucz(self, adres: str, d: dict | None = None) -> str:
        """Zapisany klucz serwera pod `adres` (jarvo/local_ai.klucz_serwera); pusty, gdy właściciel podał go dla innego
        serwera albo wcale."""
        d = self.ustawienie() if d is None else d
        if not d.get("z_kluczem"):
            return ""
        try:
            local_ai, u = self._modul()
            return local_ai.klucz_serwera(u, d, adres)
        except Exception:
            return ""

    def sprawdz_adres(self, adres: str, czas: float = CZAS_SPRAWDZENIA_S) -> dict[str, dict]:
        """`sprawdz` z zapisanym kluczem podpiętego serwera."""
        return sprawdz(adres, self.klucz(adres), czas)

    # ------------------------------------------------------------------------------------------- wykrywanie
    def _port(self, wpis: tuple[int, str], ust: dict) -> dict | None:
        port, nazwa = wpis
        adres = f"http://{self.host}:{port}/v1"
        try:
            lista = sprawdz(adres, self.klucz(adres, ust), self.czas)
        except BladLokalnego:
            return None
        return {"adres": adres, "nazwa": nazwa, "port": port, "modele": list(lista),
                "okna": {k: v["context_length"] for k, v in lista.items() if v.get("context_length")}}

    def _porty_skanowania(self) -> list[tuple[int, str]]:
        lista = list(self.porty)
        if not self.dostepne:
            return lista
        try:
            mod, u, _app = self._modul_instalatora()
            stan = mod.wczytaj_stan_uslugi(u)
        except Exception:
            return lista
        port_s = int(stan.get("port") or 0)
        if port_s <= 0:
            return lista
        et = "MLX" if stan.get("silnik") == "mlx" else "llama-server"
        for i, (p, _n) in enumerate(lista):
            if p == port_s:
                if stan.get("silnik") == "mlx":
                    lista[i] = (p, et)
                return lista
        lista.insert(0, (port_s, et))
        return lista

    def serwery(self, *, odswiez: bool = False) -> list[dict]:
        """Serwery odpowiadające teraz: [{adres, nazwa, port, modele, okna}], w kolejności PORTY (oraz port
        zapisanej usługi z `<stan>/llama-server.json`, np. MLX na dynamicznym wolnym porcie). Jedno skanowanie
        naraz; kolejne pytania w ciągu PAMIEC_S dostają ten sam wynik."""
        with self._zamek:
            if not odswiez and self._wynik is not None and time.monotonic() - self._t < self.pamiec_s:
                return self._wynik
            porty, ust = self._porty_skanowania(), self.ustawienie()
            with ThreadPoolExecutor(max_workers=max(1, len(porty)), thread_name_prefix="jarvo-lokalne") as ex:
                self._wynik = [s for s in ex.map(lambda w: self._port(w, ust), porty) if s]
            self._t = time.monotonic()
            return self._wynik

    def ustawienie(self) -> dict:
        """`<stan>/local-ai.json` ({wlaczony, nazwa, adres}) albo {} (bez instalacji, bez ustawienia)."""
        if not self.dostepne:
            return {}
        try:
            local_ai, u = self._modul()
            d = local_ai.ustawienie(u)
        except Exception:
            return {}
        return d if isinstance(d, dict) else {}

    def domyslny(self) -> bool:
        """Czy flota ma jako mózg model z tego serwera (`jarvo update` wpisuje go wtedy wszystkim agentom)."""
        return bool(self.ustawienie().get("domyslny"))

    def zdejmij_domyslny(self) -> None:
        """Flota przechodzi do chmury (mozg.py). Bez instalacji nic: domyślny katalog może należeć do innego Jarva."""
        if self.dostepne:
            local_ai, u = self._modul()
            local_ai.zdejmij_domyslny(u)

    def stan(self) -> dict:
        """`GET /app/lokalne`: wykryte serwery, podpięty adres i to, czy instalacja umie zapisać ustawienie."""
        d = self.ustawienie()
        return {"serwery": self.serwery(), "dostepne": self.dostepne,
                "podlaczony": str(d.get("adres") or "") if d.get("wlaczony") else ""}

    def sprawdz_podlaczony(self) -> dict[str, dict]:
        """Modele odpowiadającego podpiętego serwera `local-ai` (`<stan>/local-ai.json`), albo {} gdy wyłączony/nie odpowiada."""
        d = self.ustawienie()
        if not d.get("wlaczony"):
            return {}
        adres = str(d.get("adres") or "").strip()
        if not adres:
            return {}
        try:
            return sprawdz(adres, self.klucz(adres, d), 1.5)
        except Exception:
            return {}

    def _stan_uslugi(self) -> dict[str, Any]:
        if not self.dostepne:
            return {}
        try:
            mod, u, _app = self._modul_instalatora()
            stan = mod.wczytaj_stan_uslugi(u)
            return stan if isinstance(stan, dict) else {}
        except Exception:
            return {}

    def rozmiary_podlaczonego(self, *, odswiez: bool = False) -> dict[str, dict[str, Any]]:
        """Rozmiary modeli podpiętego serwera `local-ai` (pamięć `pamiec_s`, domyślnie 45 s)."""
        with self._zamek:
            if not odswiez and self._rozmiary_cache is not None and time.monotonic() - self._rozmiary_t < self.pamiec_s:
                return dict(self._rozmiary_cache)
        d = self.ustawienie()
        adres = str(d.get("adres") or "").strip() if d.get("wlaczony") else ""
        stan = self._stan_uslugi()
        if not adres and stan.get("port"):
            adres = f"http://{self.host}:{int(stan['port'])}/v1"
        wynik: dict[str, dict[str, Any]] = {}
        if adres:
            try:
                metadane_fn = None
                if self.dostepne:
                    try:
                        mod, _u, _app = self._modul_instalatora()
                        metadane_fn = getattr(mod, "metadane_gguf", None)
                    except Exception:
                        metadane_fn = None
                wynik = rozmiary(adres, self.klucz(adres, d), czas=1.5, stan_uslugi=stan,
                                 metadane_gguf_fn=metadane_fn)
            except Exception:
                wynik = {}
        with self._zamek:
            self._rozmiary_cache = wynik
            self._rozmiary_t = time.monotonic()
        return dict(wynik)

    def tryb_dla(self, model: str, dostawca: str, wybor: str = "") -> dict[str, Any]:
        """Decyzja trybu (lekki/pelny) z pamięci rozmiarów lokalnego serwera (bez blokowania dla modeli chmurowych)."""
        dost = str(dostawca or "").strip().lower().removeprefix("custom:")
        info: dict[str, Any] | None = None
        if dost == DOSTAWCA:
            mapa = self.rozmiary_podlaczonego()
            info = mapa.get(model)
            if info is None and len(mapa) == 1:
                info = next(iter(mapa.values()))
            pp = None
            if self.prefill_fn is not None:
                try:
                    pp = self.prefill_fn(model, str(self.ustawienie().get("adres") or ""))
                except Exception:
                    pp = None
            if not pp:
                pp = self.prefill_z_metryk(model)
            if pp:
                info = {**(info or {}), "prefill_ts": pp}
        return tryb_dla(model, dostawca, wybor, info)

    def _iter_metryki(self, model: str = ""):
        """Liczniki Prometheusa z `/upstream/<model>/metrics` (llama-swap) i `/metrics` podpiętego serwera `local-ai`."""
        d = self.ustawienie()
        adres = str(d.get("adres") or "").strip().rstrip("/") if d.get("wlaczony") else ""
        if not adres:
            return
        klucz = self.klucz(adres, d)
        baza = adres[:-3] if adres.endswith("/v1") else adres
        sciezki = ([f"/upstream/{urllib.parse.quote(model, safe='')}/metrics"] if model else []) + ["/metrics"]
        otwieracz = urllib.request.build_opener(_BezPrzekierowan)
        if klucz:
            otwieracz.addheaders.append(("Authorization", f"Bearer {klucz}"))
        for sciezka in sciezki:
            try:
                with otwieracz.open(baza + sciezka, timeout=1.0) as r:
                    tekst = r.read(ODPOWIEDZ_MAKS).decode("utf-8", "replace")
            except Exception:
                continue
            wartosci: dict[str, float] = {}
            for linia in tekst.splitlines():
                if linia.startswith("#") or " " not in linia:
                    continue
                nazwa, _, liczba = linia.rpartition(" ")
                try:
                    wartosci[nazwa.split("{")[0].split(":")[-1]] = float(liczba)
                except ValueError:
                    continue
            if wartosci:
                yield wartosci

    def prefill_z_metryk(self, model: str) -> float | None:
        """Czytanie promptu z liczników serwera (Prometheus `/metrics`: `*prompt_tokens_total` i
        `*prompt_seconds_total`, tak samo w llama-server i silniku Kernela; za llama-swap pod `/upstream/<model>`).
        12.12: Qwen4 SC117 czytał ok. 3 700 t/s, a panel bez pomiaru pisał „nie znam rozmiaru” albo dawał tryb lekki."""
        if not model:
            return None
        for wartosci in self._iter_metryki(model):
            tokeny = next((v for k, v in wartosci.items() if k.endswith("prompt_tokens_total")), 0.0)
            sekundy = next((v for k, v in wartosci.items() if k.endswith("prompt_seconds_total")), 0.0)
            if tokeny >= PREFILL_METRYKI_MIN and sekundy > 0:
                return round(tokeny / sekundy, 1)
        return None

    def metryki_generowania(self, model: str = "") -> dict[str, float | None] | None:
        """Liczniki generowania serwera z Prometheus `/metrics`: `{tokeny, sekundy, tempo}` albo None.
        Czyta kumulatywne `*tokens_predicted_total` / `*generation_tokens_total` oraz czas/tempo (llama-server,
        silnik Kernela, vLLM; za llama-swap pod `/upstream/<model>/metrics`)."""
        for wartosci in self._iter_metryki(model):
            tokeny = _pierwsza_metryka(wartosci, _GEN_TOKENY_SUFIKSY)
            sekundy = _pierwsza_metryka(wartosci, _GEN_SEKUNDY_SUFIKSY)
            tempo = _pierwsza_metryka(wartosci, _GEN_TEMPO_SUFIKSY)
            if tokeny is not None or tempo is not None:
                return {"tokeny": tokeny, "sekundy": sekundy, "tempo": tempo}
        return None

    def uruchom(self) -> dict[str, Any]:
        """Uruchamia zainstalowany lokalny serwer `llama-server` zapisany w `<stan>/llama-server.json`. W trakcie
        instalacji modelu BladLokalnego `instalacja_trwa`: instalator sam uruchomi serwer."""
        mod, u, _app = self._modul_instalatora()
        with self._praca:
            if self.stan_instalacji().get("trwa"):
                raise BladLokalnego("instalacja_trwa")
            wynik = mod.uruchom_zainstalowany(u)
        with self._zamek:
            self._wynik = None
            self._rozmiary_cache = None
        with self._inst_zamek:
            self._plan_cache = None
        return wynik

    def samonapraw(self, powod: str = "") -> dict[str, Any] | None:
        """Jednorazowa samonaprawa lokalnego serwera (obniża kandydata w `<stan>/llama-server.json` i restartuje;
        limit raz na 10 min w `lokalny_instalator.samonapraw_serwer`)."""
        if not self.dostepne:
            return None
        mod, u, _app = self._modul_instalatora()
        with self._praca:
            if self.stan_instalacji().get("trwa"):
                return None
            wynik = mod.samonapraw_serwer(u, powod=powod)
        if wynik is not None:
            with self._zamek:
                self._wynik = None
                self._rozmiary_cache = None
            with self._inst_zamek:
                self._plan_cache = None
        return wynik

    def przerwij_czytanie_w_tle(self) -> None:
        """Po Stopie tury na modelu lokalnym: restart serwera MLX, który dalej czyta prompt
        (`lokalny_instalator.przerwij_czytanie_mlx`), w tle, bez blokowania pętli silnika."""
        if not self.dostepne:
            return

        def praca() -> None:
            try:
                mod, u, _app = self._modul_instalatora()
                mod.przerwij_czytanie_mlx(u)
            except Exception:
                pass

        threading.Thread(target=praca, name="jarvo-lokalne-przerwij", daemon=True).start()

    def samonapraw_w_tle(self, powod: str = "") -> bool:
        """Uruchamia `samonapraw` w tle bez blokowania pętli silnika (najwyżej jedno zadanie naraz)."""
        if not self.dostepne:
            return False
        with self._inst_zamek:
            if self._naprawa_trwa:
                return False
            self._naprawa_trwa = True

        def praca() -> None:
            try:
                self.samonapraw(powod)
            except Exception:
                pass
            finally:
                with self._inst_zamek:
                    self._naprawa_trwa = False

        threading.Thread(target=praca, name="jarvo-lokalne-naprawa", daemon=True).start()
        return True

    # ------------------------------------------------------------------------------------------- podpięcie
    def podlacz(self, adres: str, klucz: str = "", *, domyslny: bool = False) -> dict:
        """Sprawdzenie (jedno GET /models) i podpięcie serwera we wszystkich profilach: {adres, modele, restart,
        uwaga, uwaga_en}. Błędy: BladLokalnego."""
        adres = adres_serwera(adres)
        with self._praca:
            if self.stan_instalacji().get("trwa"):
                raise BladLokalnego("instalacja_trwa")
            klucz = (klucz or "").strip() or self.klucz(adres)
            lista = sprawdz(adres, klucz)
            local_ai, u = self._modul()
            if klucz and self.zapisz_klucz is not None:
                self.zapisz_klucz(klucz)
            w = local_ai.wlacz(u, adres, lista=lista, z_kluczem=bool(klucz), domyslny=domyslny)
        wynik, opis = w.get("restart") or ("bez_zmian", "")
        pl, en = RESTART.get(wynik, RESTART["blad"])
        with self._zamek:
            self._wynik = None
            self._rozmiary_cache = None                         # następne okno MODEL pyta porty na nowo
        return {"adres": adres, "modele": list(lista), "restart": wynik,
                "uwaga": pl.format(opis=opis), "uwaga_en": en.format(opis=w.get("szczegol_en") or opis)}

    # ------------------------------------------------------------------------------------------- instalacja jednym kliknięciem
    def stan_instalacji(self) -> dict[str, Any]:
        with self._inst_zamek:
            s = dict(self._instalacja)
            stoi = time.monotonic() - self._inst_ruch >= STOI_S
        # łącze stoi: instalator milczy (do minuty), więc ostatnia prędkość i czas do końca już nie są prawdą
        return {**s, "predkosc_bps": 0, "eta_s": None} if s["trwa"] and stoi else s

    def plan(self, *, odswiez: bool = False) -> dict[str, Any]:
        """`GET /app/lokalne/plan`: dobrany model do sprzętu, rozmiar, jedno zdanie i bieżący postęp instalacji."""
        inst_stan = self.stan_instalacji()
        teraz = time.monotonic()
        with self._inst_zamek:
            bufor = self._plan_cache if (not odswiez and self._plan_cache and teraz - self._plan_t < 60.0) else None
        if bufor is None:
            if not self.dostepne:
                bufor = {
                    "mozliwy": False, "dostepne": False, "sprzet": None, "model": None,
                    "pobranie_bajty": 0, "pobranie_tekst": "", "pobranie_tekst_en": "",
                    "zdanie": BLEDY["brak_instalacji"][0], "zdanie_en": BLEDY["brak_instalacji"][1],
                    "powod": BLEDY["brak_instalacji"][0], "powod_en": BLEDY["brak_instalacji"][1],
                    "zainstalowany": False,
                }
            else:
                try:
                    mod, u, app = self._modul_instalatora()
                    p = mod.plan_instalacji(app, u=u)
                    bufor = {
                        "mozliwy": bool(p.get("mozliwy")), "dostepne": True,
                        "sprzet": p.get("sprzet"), "backend": p.get("backend", ""),
                        "model": p.get("model"), "pobranie_bajty": int(p.get("pobranie_bajty") or 0),
                        "pobranie_tekst": p.get("pobranie_tekst", ""), "pobranie_tekst_en": p.get("pobranie_tekst_en", ""),
                        "zdanie": p.get("zdanie", ""), "zdanie_en": p.get("zdanie_en", ""),
                        "powod": p.get("powod", ""), "powod_en": p.get("powod_en", ""),
                        "port": int(p.get("port") or 8080), "adres": p.get("adres", "http://127.0.0.1:8080/v1"),
                        "zainstalowany": bool(p.get("zainstalowany")),
                    }
                except Exception as e:
                    bufor = {
                        "mozliwy": False, "dostepne": False, "sprzet": None, "model": None,
                        "pobranie_bajty": 0, "pobranie_tekst": "", "pobranie_tekst_en": "",
                        "zdanie": f"Nie sprawdziłem sprzętu ({type(e).__name__}).",
                        "zdanie_en": f"Could not inspect hardware ({type(e).__name__}).",
                        "powod": f"Nie sprawdziłem sprzętu ({type(e).__name__}).",
                        "powod_en": f"Could not inspect hardware ({type(e).__name__}).",
                        "zainstalowany": False,
                    }
            with self._inst_zamek:
                self._plan_cache = bufor
                self._plan_t = teraz
        zmiana = self._praca.locked() and not inst_stan["trwa"]
        zajety = zmiana or inst_stan["trwa"]
        serwery = [] if zajety else self.serwery()
        ust = {} if zajety else self.ustawienie()
        return {**bufor, "dziala": bool(serwery), "serwery": serwery, "zmiana_trwa": zmiana,
                "podlaczony": str(ust.get("adres") or "") if ust.get("wlaczony") else "",
                "instalacja": inst_stan}

    def sprawdz_hf(self, link: str) -> dict[str, Any]:
        """`GET /app/lokalne/hf`: sprawdza repo albo plik GGUF na Hugging Face (jedno zapytanie do API HF)
        i ocenia kwantyzacje pod pamięć tego komputera."""
        mod, _u, _app = self._modul_instalatora()
        info = mod.sprawdz_hf(link)
        kwanty = [
            {
                "id": k["id"], "kwantyzacja": k["kwantyzacja"],
                "rozmiar": int(k["rozmiar"]), "rozmiar_tekst": k["rozmiar_tekst"],
                "rozmiar_tekst_en": k["rozmiar_tekst_en"], "czesci": int(k["czesci"]),
                "ma_wizje": bool(k["ma_wizje"]), "miesci_sie": bool(k["miesci_sie"]),
                "z_zapasem": bool(k["z_zapasem"]), "tryb": k["tryb"],
                "pamiec_tekst": k["pamiec_tekst"], "pamiec_tekst_en": k["pamiec_tekst_en"],
                "polecana": bool(k["polecana"]), "glowny_plik": k["glowny_plik"],
                "mmproj_plik": k.get("mmproj_plik", ""),
            }
            for k in info["kwantyzacje"]
        ]
        return {
            "repo_id": info["repo_id"], "org": info["org"], "repo": info["repo"],
            "rewizja": info["rewizja"],
            "format": str(info.get("format") or "gguf"),
            "format_etykieta": str(info.get("format_etykieta") or "GGUF"),
            "obslugiwany": bool(info.get("obslugiwany", True)),
            "powod": str(info.get("powod") or ""),
            "powod_en": str(info.get("powod_en") or ""),
            "podpowiedz_gguf": str(info.get("podpowiedz_gguf") or ""),
            "ma_wizje": bool(info["ma_wizje"]),
            "moe": bool(info["moe"]), "sprzet": info["sprzet"],
            "sprzet_etykieta": info["sprzet_etykieta"],
            "kwantyzacje": kwanty, "domyslna": info["domyslna"],
            "wybrana": info["wybrana"], "wymuszona": bool(info["wymuszona"]),
        }

    def zacznij_instalacje(self, *, domyslny: bool = False, model_id: str = "",
                           hf: str = "", kwantyzacja: str = "",
                           po_sukcesie: Callable[[dict], None] | None = None) -> dict[str, Any]:
        """`POST /app/lokalne/zainstaluj`: uruchamia instalację w wątku w tle (jedna naraz) i zwraca jej stan."""
        mod, u, app = self._modul_instalatora()
        hf_czysty = (hf or "").strip()
        kwant_czysty = (kwantyzacja or "").strip()
        if hf_czysty:
            mod.parsuj_link_hf(hf_czysty)
        with self._inst_zamek:
            if self._instalacja.get("trwa"):
                return dict(self._instalacja)
            self._instalacja = {
                "trwa": True, "etap": "start",
                "opis": "Przygotowuję instalację…", "opis_en": "Preparing installation…",
                "procent": 0, "pobrano": 0, "razem": 0,
                "predkosc_bps": 0, "eta_s": None,
                "blad": "", "blad_en": "", "kod_bledu": "", "wynik": None,
            }
            stan_pocz = dict(self._instalacja)

        tempo = {"t": time.monotonic(), "b": 0, "v": 0.0}

        def _postep(dane: dict[str, Any]) -> None:
            etap = str(dane.get("etap") or "")
            pob = int(dane.get("pobrano") or 0)
            raz = int(dane.get("razem") or 0)
            teraz = time.monotonic()
            dt = teraz - tempo["t"]
            # mniej niż przedtem: duży model nie zmieścił się w pamięci i mniejszy pobiera się od zera
            if etap in ("uruchamianie", "podpinanie", "gotowe") or pob < tempo["b"]:
                tempo.update(t=teraz, b=pob, v=0.0)
            elif dane.get("start"):                        # tyle pliku było już na dysku: to nie prędkość łącza
                tempo.update(t=teraz, b=pob)
            elif pob > tempo["b"] and dt >= 0.4:
                chwilowa = (pob - tempo["b"]) / dt
                tempo.update(t=teraz, b=pob, v=0.35 * chwilowa + 0.65 * tempo["v"] if tempo["v"] > 0 else chwilowa)
            predkosc = int(round(tempo["v"]) if dane.get("predkosc_bps") is None else dane["predkosc_bps"])
            eta_s = dane.get("eta_s")
            if eta_s is None and predkosc > 1000 and raz > pob:
                eta_s = max(1, int(round((raz - pob) / predkosc)))
            with self._inst_zamek:
                if pob != self._instalacja["pobrano"]:
                    self._inst_ruch = teraz
                self._instalacja.update({
                    "trwa": True, "etap": etap,
                    "opis": dane.get("opis", ""), "opis_en": dane.get("opis_en", ""),
                    "procent": int(dane.get("procent") or 0),
                    "pobrano": pob, "razem": raz,
                    "predkosc_bps": predkosc, "eta_s": eta_s,
                })

        def _praca() -> None:
            try:
                with self._praca:                  # zaczęte uruchamianie albo podpinanie najpierw się kończy
                    pass
                if hf_czysty:
                    wynik = mod.zainstaluj(u, app, hf=hf_czysty, kwantyzacja=kwant_czysty,
                                           domyslny=domyslny, pasek=False, postep=_postep)
                else:
                    wynik = mod.zainstaluj(u, app, model_id=model_id, domyslny=domyslny,
                                           pasek=False, postep=_postep)
                with self._zamek:
                    self._wynik = None
                    self._rozmiary_cache = None
                if po_sukcesie is not None:
                    try:
                        po_sukcesie(wynik)
                    except Exception:
                        pass
                with self._inst_zamek:
                    self._plan_cache = None
                    self._instalacja.update({
                        "trwa": False, "etap": "gotowe", "procent": 100,
                        "predkosc_bps": 0, "eta_s": None,
                        "opis": f"Gotowe: {wynik.get('model', 'model lokalny')} działa.",
                        "opis_en": f"Ready: {wynik.get('model', 'local model')} is running.",
                        "blad": "", "blad_en": "", "kod_bledu": "", "wynik": wynik,
                    })
            except BaseException as e:          # nic nie może zostawić instalacji „w toku”: następna by nie ruszyła
                kod = getattr(e, "kod", "blad_instalacji")
                pl = getattr(e, "komunikat", "") or str(e) or type(e).__name__
                en = getattr(e, "komunikat_en", "") or _po_angielsku(pl)
                with self._inst_zamek:
                    self._instalacja.update({
                        "trwa": False, "etap": "blad", "predkosc_bps": 0, "eta_s": None,
                        "blad": pl, "blad_en": en, "kod_bledu": kod,
                    })

        threading.Thread(target=_praca, name="jarvo-lokalny-instalator", daemon=True).start()
        return stan_pocz
