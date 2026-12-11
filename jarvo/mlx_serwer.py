"""Uruchamiacz serwera MLX z szybkim czytaniem promptu przy skwantowanej pamięci KV (q4/q8).

Uruchamiany Pythonem ze wspólnego venvu `mlx-lm` po ścieżce (`python -u <app>/jarvo/mlx_serwer.py --model ...`),
bez importów z pakietu `jarvo` (w venvie MLX go nie ma).

Przyczyna: w `mlx-lm` `mlx_lm.models.base.scaled_dot_product_attention` przy skwantowanym cache'u KV
(`hasattr(cache, "bits")`) woła `quantized_scaled_dot_product_attention`, które materializuje całą macierz wyników
`(B, n_kv_heads, n_repeats, L_q, L_k)` przez `mx.quantized_matmul` i `mx.softmax`. Przy długim prompcie
(`L_q = 2048`, `L_k = 38 000`) daje to kilkanaście GB naraz i zrzuca Maca w swap.

Naprawa: dla `L_q > 1` (czytanie promptu) dekwantyzujemy klucze i wartości bieżącej warstwy do typu `queries`
(`mx.dequantize`) i wołamy jądro fused `mx.fast.scaled_dot_product_attention` z tą samą maską (`"causal"` albo
tablica). Pamięć dodatkowa to jedna warstwa K/V w f16/bf16 naraz, bez macierzy wyników. Dla `L_q == 1` (pisanie)
zostaje oryginalna ścieżka (macierz wyników ma jeden wiersz). Następnie startuje `mlx_lm.server.main()` z tymi
samymi argumentami z `sys.argv`.
"""
from __future__ import annotations

import sys
from typing import Any, Callable


def zbuduj_szybkie_qsdpa(oryginalna: Callable[..., Any], mx_mod: Any) -> Callable[..., Any]:
    """Zwraca zamiennik `quantized_scaled_dot_product_attention`: szybki fused SDPA przy `L_q > 1`, oryginał przy
    `L_q == 1`."""

    def szybkie_qsdpa(
        queries: Any,
        q_keys: Any,
        q_values: Any,
        scale: float,
        mask: Any,
        group_size: int = 64,
        bits: int = 8,
        **kwargs: Any,
    ) -> Any:
        # Standardowe wywołanie (ew. z `mode`); nieznane argumenty przyszłych wersji oddajemy oryginałowi.
        if (not kwargs or set(kwargs) <= {"mode"}) and len(queries.shape) >= 3 and queries.shape[-2] > 1:
            deq_kw: dict[str, Any] = {
                "group_size": group_size,
                "bits": bits,
                "dtype": queries.dtype,
            }
            if "mode" in kwargs:
                deq_kw["mode"] = kwargs["mode"]
            klucze = mx_mod.dequantize(*q_keys, **deq_kw)
            wartosci = mx_mod.dequantize(*q_values, **deq_kw)
            return mx_mod.fast.scaled_dot_product_attention(
                queries, klucze, wartosci, scale=scale, mask=mask,
            )
        return oryginalna(
            queries, q_keys, q_values, scale=scale, mask=mask,
            group_size=group_size, bits=bits, **kwargs,
        )

    szybkie_qsdpa._jarvo_szybkie_qsdpa = True  # type: ignore[attr-defined]
    szybkie_qsdpa._oryginalna = oryginalna     # type: ignore[attr-defined]
    return szybkie_qsdpa


def podmien_uwage_mlx(base_mod: Any = None, mx_mod: Any = None) -> Callable[..., Any]:
    """Podmienia `mlx_lm.models.base.quantized_scaled_dot_product_attention` (idempotentnie) oraz ewentualne już
    zaimportowane referencje w `mlx_lm.models.*`."""
    if mx_mod is None:
        import mlx.core as mx_mod  # type: ignore[import-not-found]
    if base_mod is None:
        import mlx_lm.models.base as base_mod  # type: ignore[import-not-found]

    obecna = base_mod.quantized_scaled_dot_product_attention
    if getattr(obecna, "_jarvo_szybkie_qsdpa", False):
        return obecna

    szybkie = zbuduj_szybkie_qsdpa(obecna, mx_mod)
    base_mod.quantized_scaled_dot_product_attention = szybkie
    # Jeśli jakiś moduł modelu w `mlx_lm.models.*` zdążył zaimportować funkcję po nazwie, też ją podmień.
    for nazwa, mod in list(sys.modules.items()):
        if nazwa.startswith("mlx_lm.models.") and mod is not None:
            if getattr(mod, "quantized_scaled_dot_product_attention", None) is obecna:
                setattr(mod, "quantized_scaled_dot_product_attention", szybkie)
    return szybkie


# Krok czytania promptu: `mlx_lm server` melduje postęp („Prompt processing progress: a/b”) po każdym kroku, a REACTOR
# i pasek w rozmowie pokazują tylko te meldunki. 11.12 na M1 (Nanbeige 4.3 3B, 4096 tokenów): 91,4 t/s przy kroku 2048
# i 512, 90,5 przy 256, więc 256 daje meldunek co ok. 3 s zamiast co 25 s bez straty tempa (i mniej pamięci szczytowej).
KROK_PREFILLU = 256


def argv_z_krokiem(argv: list[str]) -> list[str]:
    """`argv` serwera z domyślnym krokiem czytania; jawny `--prefill-step-size` (samonaprawa) wygrywa."""
    ma_krok = any(a == "--prefill-step-size" or a.startswith("--prefill-step-size=") for a in argv)
    return argv if ma_krok else [*argv, "--prefill-step-size", str(KROK_PREFILLU)]


def main() -> None:
    """Podmienia skwantowaną uwagę na ścieżkę fused przy prefillu i uruchamia `mlx_lm.server.main()`."""
    podmien_uwage_mlx()
    sys.argv = argv_z_krokiem(sys.argv)
    import mlx_lm.server  # type: ignore[import-not-found]

    mlx_lm.server.main()


if __name__ == "__main__":
    main()
