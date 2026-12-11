"""Testy uruchamiacza `jarvo/mlx_serwer.py` (szybkie czytanie promptu MLX przy skwantowanym KV)."""
from __future__ import annotations

import ast
import importlib
import sys
import types
from pathlib import Path

import pytest

REPO = Path(__file__).resolve().parent.parent
PLIK_SERWERA = REPO / "jarvo" / "mlx_serwer.py"


def _wczytaj_modul():
    sys.path.insert(0, str(REPO / "jarvo"))
    try:
        return importlib.import_module("mlx_serwer")
    finally:
        if str(REPO / "jarvo") in sys.path:
            sys.path.remove(str(REPO / "jarvo"))


def test_mlx_serwer_nie_importuje_pakietu_jarvo():
    """Uruchamiacz startuje w osobnym venvie MLX bez pakietu `jarvo`, więc nie może go importować."""
    drzewo = ast.parse(PLIK_SERWERA.read_text(encoding="utf-8"))
    for wezel in ast.walk(drzewo):
        if isinstance(wezel, ast.Import):
            for alias in wezel.names:
                assert not alias.name.startswith("jarvo")
        elif isinstance(wezel, ast.ImportFrom):
            assert wezel.level == 0
            assert not (wezel.module or "").startswith("jarvo")


def test_podmiana_uwagi_wybor_sciezki_na_atrapie(monkeypatch):
    """Bez pakietu `mlx`: dla `L_q > 1` idzie dekwantyzacja + `mx.fast.scaled_dot_product_attention` z tą samą maską,
    dla `L_q == 1` idzie oryginalna ścieżka; podmiana jest idempotentna i aktualizuje `mlx_lm.models.*`."""
    ms = _wczytaj_modul()
    wywolania_oryg: list[tuple] = []
    wywolania_deq: list[tuple] = []
    wywolania_fast: list[tuple] = []

    class _Tablica:
        def __init__(self, shape, dtype="float16", nazwa="arr"):
            self.shape = shape
            self.dtype = dtype
            self.nazwa = nazwa

    def oryginalna(q, qk, qv, scale, mask, group_size=64, bits=8, **kw):
        wywolania_oryg.append((q.shape, scale, mask, group_size, bits, kw))
        return ("oryg", q.shape)

    def fake_dequantize(*args, **kw):
        wywolania_deq.append((args, kw))
        return ("deq", args[0], kw)

    def fake_fast_sdpa(q, k, v, *, scale, mask):
        wywolania_fast.append((q.shape, k, v, scale, mask))
        return ("fast", q.shape, mask)

    fake_mx = types.SimpleNamespace(
        dequantize=fake_dequantize,
        fast=types.SimpleNamespace(scaled_dot_product_attention=fake_fast_sdpa),
    )
    fake_base = types.SimpleNamespace(quantized_scaled_dot_product_attention=oryginalna)
    fake_model_mod = types.ModuleType("mlx_lm.models.fake_arch")
    fake_model_mod.quantized_scaled_dot_product_attention = oryginalna  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "mlx_lm.models.fake_arch", fake_model_mod)

    szybkie = ms.podmien_uwage_mlx(fake_base, fake_mx)
    assert fake_base.quantized_scaled_dot_product_attention is szybkie
    assert fake_model_mod.quantized_scaled_dot_product_attention is szybkie
    # drugie wywołanie nie owija funkcji po raz drugi
    assert ms.podmien_uwage_mlx(fake_base, fake_mx) is szybkie

    qk = ("k_w", "k_s", "k_b")
    qv = ("v_w", "v_s", "v_b")

    # 1. L_q > 1 z maską "causal": idzie ścieżka fused po dekwantyzacji do typu queries
    q_prefill = _Tablica((1, 48, 8, 128), dtype="bfloat16")
    out_p = szybkie(q_prefill, qk, qv, scale=0.088388, mask="causal", group_size=64, bits=4)
    assert out_p == ("fast", (1, 48, 8, 128), "causal")
    assert wywolania_oryg == []
    assert len(wywolania_deq) == 2
    assert wywolania_deq[0] == (qk, {"group_size": 64, "bits": 4, "dtype": "bfloat16"})
    assert wywolania_deq[1] == (qv, {"group_size": 64, "bits": 4, "dtype": "bfloat16"})
    assert wywolania_fast[-1][3] == 0.088388 and wywolania_fast[-1][4] == "causal"

    # 2. L_q > 1 z maską tablicową: ta sama maska trafia do mx.fast.scaled_dot_product_attention
    maska_tab = _Tablica((1, 1, 8, 16), dtype="bool", nazwa="mask")
    out_m = szybkie(q_prefill, qk, qv, scale=0.088388, mask=maska_tab, group_size=64, bits=4)
    assert out_m == ("fast", (1, 48, 8, 128), maska_tab)
    assert wywolania_oryg == []

    # 3. L_q == 1 (pisanie): zostaje oryginalna ścieżka, bez dekwantyzacji i bez fast SDPA
    deq_przed, fast_przed = len(wywolania_deq), len(wywolania_fast)
    q_decode = _Tablica((1, 48, 1, 128), dtype="bfloat16")
    out_d = szybkie(q_decode, qk, qv, scale=0.088388, mask=None, group_size=64, bits=4)
    assert out_d == ("oryg", (1, 48, 1, 128))
    assert len(wywolania_deq) == deq_przed and len(wywolania_fast) == fast_przed
    assert len(wywolania_oryg) == 1 and wywolania_oryg[0][3:5] == (64, 4)


def test_main_podmienia_uwage_i_wola_mlx_lm_server_main(monkeypatch):
    """`mlx_serwer.main()` najpierw podmienia uwagę, potem woła `mlx_lm.server.main()` z niezmienionym `sys.argv`."""
    ms = _wczytaj_modul()
    kolejnosc: list[str] = []

    fake_mx = types.ModuleType("mlx.core")
    fake_mx.dequantize = lambda *a, **k: a[0]  # type: ignore[attr-defined]
    fake_mx.fast = types.SimpleNamespace(
        scaled_dot_product_attention=lambda *a, **k: a[0],
    )  # type: ignore[attr-defined]
    fake_mlx_pkg = types.ModuleType("mlx")
    fake_mlx_pkg.core = fake_mx  # type: ignore[attr-defined]

    fake_base = types.ModuleType("mlx_lm.models.base")
    oryg = lambda *a, **k: None  # noqa: E731
    fake_base.quantized_scaled_dot_product_attention = oryg  # type: ignore[attr-defined]

    def fake_server_main():
        # w momencie startu serwera uwaga musi już być podmieniona
        qsdpa = fake_base.quantized_scaled_dot_product_attention  # type: ignore[attr-defined]
        assert qsdpa is not oryg and getattr(qsdpa, "_jarvo_szybkie_qsdpa", False)
        kolejnosc.append(f"server:{list(sys.argv)}")

    fake_server = types.ModuleType("mlx_lm.server")
    fake_server.main = fake_server_main  # type: ignore[attr-defined]
    fake_models = types.ModuleType("mlx_lm.models")
    fake_models.base = fake_base  # type: ignore[attr-defined]
    fake_mlx_lm = types.ModuleType("mlx_lm")
    fake_mlx_lm.models = fake_models  # type: ignore[attr-defined]
    fake_mlx_lm.server = fake_server  # type: ignore[attr-defined]

    for nazwa, mod in (
        ("mlx", fake_mlx_pkg),
        ("mlx.core", fake_mx),
        ("mlx_lm", fake_mlx_lm),
        ("mlx_lm.models", fake_models),
        ("mlx_lm.models.base", fake_base),
        ("mlx_lm.server", fake_server),
    ):
        monkeypatch.setitem(sys.modules, nazwa, mod)

    argv_test = [str(PLIK_SERWERA), "--model", "/m", "--host", "127.0.0.1", "--port", "8091", "--kv-bits", "4"]
    monkeypatch.setattr(sys, "argv", argv_test)
    ms.main()
    assert kolejnosc == [f"server:{[*argv_test, '--prefill-step-size', '256']}"]


def _ma_mlx() -> bool:
    try:
        import mlx.core  # type: ignore[import-not-found]  # noqa: F401
        import mlx_lm.models.base  # type: ignore[import-not-found]  # noqa: F401
        return True
    except ImportError:
        return False


@pytest.mark.skipif(not _ma_mlx(), reason="wymaga zainstalowanego mlx i mlx-lm (Apple Silicon)")
def test_szybkie_qsdpa_zgodne_numerycznie_z_oryginalem():
    """Na prawdziwym MLX (Mac Apple Silicon): ścieżka fused przy `L_q > 1` daje ten sam wynik co oryginał dla
    maski `\"causal\"` i maski tablicowej (GQA, KV 4-bit), a przy `L_q == 1` woła oryginał."""
    import mlx.core as mx  # type: ignore[import-not-found]
    import mlx_lm.models.base as base  # type: ignore[import-not-found]

    ms = _wczytaj_modul()
    obecna = base.quantized_scaled_dot_product_attention
    oryg = getattr(obecna, "_oryginalna", obecna)
    szybkie = ms.zbuduj_szybkie_qsdpa(oryg, mx)

    mx.random.seed(42)
    B, n_q, n_kv, L_q, L_k, D = 1, 8, 2, 6, 12, 64
    scale = D ** -0.5
    q = mx.random.normal((B, n_q, L_q, D)).astype(mx.float16)
    k = mx.random.normal((B, n_kv, L_k, D)).astype(mx.float16)
    v = mx.random.normal((B, n_kv, L_k, D)).astype(mx.float16)
    qk = mx.quantize(k, group_size=64, bits=4)
    qv = mx.quantize(v, group_size=64, bits=4)

    # 1. maska "causal"
    ref_c = oryg(q, qk, qv, scale=scale, mask="causal", group_size=64, bits=4)
    out_c = szybkie(q, qk, qv, scale=scale, mask="causal", group_size=64, bits=4)
    mx.eval(ref_c, out_c)
    assert out_c.shape == ref_c.shape and out_c.dtype == ref_c.dtype
    assert bool(mx.allclose(out_c, ref_c, atol=2e-2, rtol=2e-2).item())

    # 2. maska tablicowa bool (np. przesuwne okno)
    qi = mx.arange(L_k - L_q, L_k)[:, None]
    ki = mx.arange(L_k)[None, :]
    maska = (qi >= ki) & ((qi - ki) < 5)
    ref_m = oryg(q, qk, qv, scale=scale, mask=maska, group_size=64, bits=4)
    out_m = szybkie(q, qk, qv, scale=scale, mask=maska, group_size=64, bits=4)
    mx.eval(ref_m, out_m)
    assert bool(mx.allclose(out_m, ref_m, atol=2e-2, rtol=2e-2).item())

    # 3. L_q == 1: dokładna zgodność z oryginałem
    q1 = mx.random.normal((B, n_q, 1, D)).astype(mx.float16)
    ref_1 = oryg(q1, qk, qv, scale=scale, mask=None, group_size=64, bits=4)
    out_1 = szybkie(q1, qk, qv, scale=scale, mask=None, group_size=64, bits=4)
    mx.eval(ref_1, out_1)
    assert bool(mx.array_equal(out_1, ref_1).item())


def test_krok_czytania_domyslnie_256_a_jawny_wygrywa():
    """11.12: meldunek postępu co 256 tokenów (ok. 3 s na M1, to samo tempo co krok 2048); krok z samonaprawy zostaje."""
    m = _wczytaj_modul()
    assert m.argv_z_krokiem(["x.py", "--model", "a"]) == ["x.py", "--model", "a", "--prefill-step-size", "256"]
    jawny = ["x.py", "--prefill-step-size", "1024"]
    assert m.argv_z_krokiem(jawny) == jawny
    jawny_eq = ["x.py", "--prefill-step-size=512"]
    assert m.argv_z_krokiem(jawny_eq) == jawny_eq
