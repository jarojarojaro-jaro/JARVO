"""jarvo-stt --json --wyrownaj: czasy słów polskiej mowy z wymuszonego dopasowania CTC zamiast spóźnionych czasów
Parakeeta. Bez modelu i bez sieci: zamiast wav2vec2 atrapa sesji ONNX, która słyszy literę tam, gdzie gra ton."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import math
import struct
import sys
import types
import wave
from pathlib import Path

import pytest

from conftest import REPO

FS = 16000
LITERY = "abcdefghijklmnoprstuvwxyzóąćęłńśźż"
SLOWNIK = {"<pad>": 0, "<s>": 1, "</s>": 2, "<unk>": 3, "|": 4, "-": 5, **{c: 6 + i for i, c in enumerate(LITERY)}}


def _jarvo_stt():
    loader = importlib.machinery.SourceFileLoader("jarvo_stt_wyrownanie_test", str(REPO / "infra" / "bin" / "jarvo-stt"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


def _odcinek(start: float, end: float, slowa: list[tuple[float, str]]):
    """Odcinek VAD z Parakeeta: tokeny z wiodącą spacją, czasy względem początku odcinka."""
    return types.SimpleNamespace(start=start, end=end, text=" ".join(t for _, t in slowa),
                                 tokens=[" " + t for _, t in slowa], timestamps=[a - start for a, _ in slowa])


def _transkrypcja(stt, monkeypatch, tmp_path, odcinki, tony=()):
    """Atrapy Parakeeta i dekodowania: `tony` = [(od, do)] tonu 440 Hz w 2 s ciszy (16 kHz mono)."""
    def wav(src, tmp, *a):
        x = [0.0] * (2 * FS)
        for od, do in tony:
            for i in range(int(od * FS), int(do * FS)):
                x[i] = 0.5 * math.sin(2 * math.pi * 440 * i / FS)
        out = Path(tmp) / "audio.wav"
        with wave.open(str(out), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(FS)
            w.writeframes(struct.pack(f"<{len(x)}h", *(int(v * 32767) for v in x)))
        return out

    monkeypatch.setattr(stt, "LOCK", tmp_path / "stt.lock")
    monkeypatch.setattr(stt, "MODELS_DIR", tmp_path / "models")
    monkeypatch.setattr(stt, "to_wav", wav)
    monkeypatch.setattr(stt, "load", lambda *a: types.SimpleNamespace(recognize=lambda path: list(odcinki)))
    (tmp_path / "nagranie.wav").write_bytes(b"x")
    return tmp_path / "nagranie.wav"


def _atrapa_onnx(np):
    """onnxruntime z sesją „litera tam, gdzie gra ton”: ramka 20 ms z polem 400 próbek jak w wav2vec2; ramka z tonem
    = każda litera równie pewna, ramka cicha = blank (separator słów trochę mniej pewny)."""
    class Sesja:
        def __init__(self, plik, sess_options=None, providers=None):
            assert Path(plik).name == "model_int8.onnx"

        def get_inputs(self):
            return [types.SimpleNamespace(name="input_values")]

        def run(self, _wyjscia, wejscia):
            x = wejscia["input_values"][0]
            ramki = (len(x) - 400) // 320 + 1
            war = np.array([x[320 * i:320 * i + 400].var() for i in range(ramki)])
            ton = war > 0.3 * war.max()
            logity = np.full((1, ramki, len(SLOWNIK)), -10.0)
            logity[0, :, 6:] = np.where(ton, 6.0, 0.0)[:, None]
            logity[0, :, 0] = np.where(ton, 0.0, 6.0)
            logity[0, :, 4] = np.where(ton, 0.0, 4.0)
            return [logity.astype(np.float32)]

    return types.SimpleNamespace(SessionOptions=lambda: types.SimpleNamespace(), InferenceSession=Sesja)


def test_polska_mowa_dostaje_czasy_z_dopasowania(tmp_path, monkeypatch, capsys):
    """Parakeet spóźnia się o 80 ms; po wyrównaniu słowo zaczyna się 20 ms przed pierwszą ramką z dźwiękiem i kończy
    z ostatnią, w JSON jest "wyrownanie"."""
    np = pytest.importorskip("numpy")
    stt = _jarvo_stt()
    kat = tmp_path / "wav2vec2-pl"
    kat.mkdir()
    (kat / "vocab.json").write_text(json.dumps(SLOWNIK, ensure_ascii=False), encoding="utf-8")
    monkeypatch.setattr(stt, "katalog_wyrownania", lambda: kat)
    monkeypatch.setitem(sys.modules, "onnxruntime", _atrapa_onnx(np))
    src = _transkrypcja(stt, monkeypatch, tmp_path, [_odcinek(0.2, 1.3, [(0.38, "Ala"), (0.68, "nie"), (0.88, "śpi.")])],
                        tony=[(0.30, 0.50), (0.60, 0.70), (0.80, 1.10)])
    assert stt.main([str(src), "--json", str(tmp_path / "s.json"), "--wyrownaj"]) == 0
    d = json.loads((tmp_path / "s.json").read_text(encoding="utf-8"))
    assert d["wyrownanie"] == "wav2vec2-pl"
    assert d["words"] == [[0.28, 0.5, "Ala"], [0.58, 0.7, "nie"], [0.78, 1.1, "śpi."]]
    assert "nowy czas ma 3 z 3 słów" in capsys.readouterr().err


def test_liczba_i_rozrzucone_litery(monkeypatch):
    """Liczba („20”) bez liter w słowniku zajmuje całą swoją mowę i trwa do następnego słowa; słowo, którego litery
    wypadły dalej niż 0,5 s od siebie, zostaje z czasem Parakeeta (przyciętym do sąsiada)."""
    np = pytest.importorskip("numpy")
    stt = _jarvo_stt()
    plan = ["-"] * 70
    for k, (od, do) in enumerate([(5, 6), (7, 8), (9, 10)]):        # „mam”: m a m
        plan[od:do + 1] = ["mam"[k]] * (do - od + 1)
    plan[12:26] = list("dwadzieścia") + ["a"] * 3                   # „20” czytane słowami
    plan[27:29], plan[29:31], plan[31:33] = ["l"] * 2, ["a"] * 2, ["t"] * 2   # „lat”
    plan[34], plan[64], plan[65] = "t", "a", "k"                    # „tak”: litery 0,6 s od siebie
    lp = np.full((70, len(SLOWNIK)), 0.0)
    for t, c in enumerate(plan):
        lp[t, SLOWNIK["<pad>"] if c == "-" else SLOWNIK[c]] = 6.0
        if c == "-":
            lp[t, SLOWNIK["|"]] = 4.0
    lp -= np.log(np.exp(lp).sum(-1, keepdims=True))
    lp = np.concatenate([lp, lp[:, 6:].max(-1, keepdims=True)], axis=1)
    slowa = [[0.15, 0.25, "mam"], [0.3, 0.5, "20"], [0.6, 0.7, "lat"], [0.8, 1.0, "tak"]]
    out = stt.ctc_odcinek(lp, 0.0, slowa, SLOWNIK)
    assert out[0] == [0.08, 0.22, "mam"]
    assert out[1] == [0.22, 0.52, "20"]
    assert out[2] == [0.52, 0.66, "lat"]
    assert out[3] == [0.8, 1.0, "tak"]


def test_bez_wyrownania_inny_jezyk_i_brak_modelu(tmp_path, monkeypatch, capsys):
    """Angielska mowa i model, który się nie pobrał: czasy z Parakeeta, bez "wyrownanie", uwaga na stderr, kod 0."""
    stt = _jarvo_stt()
    po_angielsku = [_odcinek(0.0, 1.0, [(0.1, "this"), (0.3, "is"), (0.5, "fine")])]
    src = _transkrypcja(stt, monkeypatch, tmp_path, po_angielsku)
    monkeypatch.setattr(stt, "katalog_wyrownania", lambda: pytest.fail("bez polskiej mowy model nie jest potrzebny"))
    assert stt.main([str(src), "--json", str(tmp_path / "a.json"), "--wyrownaj"]) == 0
    d = json.loads((tmp_path / "a.json").read_text(encoding="utf-8"))
    assert "wyrownanie" not in d and d["words"] == [list(w) for w in stt.spoken(po_angielsku[0])]
    assert "dla polskiej mowy" in capsys.readouterr().err

    po_polsku = [_odcinek(0.0, 1.0, [(0.1, "nie"), (0.3, "ma"), (0.5, "się")])]
    src = _transkrypcja(stt, monkeypatch, tmp_path, po_polsku)

    def brak():
        raise stt.BrakModelu("model wav2vec2-pl się nie pobrał: brak sieci")
    monkeypatch.setattr(stt, "katalog_wyrownania", brak)
    assert stt.main([str(src), "--json", str(tmp_path / "p.json"), "--wyrownaj"]) == 0
    d = json.loads((tmp_path / "p.json").read_text(encoding="utf-8"))
    assert "wyrownanie" not in d and d["words"] == [list(w) for w in stt.spoken(po_polsku[0])]
    assert "bez wyrównania słów" in capsys.readouterr().err
