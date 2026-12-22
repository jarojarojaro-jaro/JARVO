"""Przypadki zachowania skryptów konfiguracji floty: merge_env, merge_host_config, profile_model,
enable_plugin, install_themes i share_keys.

Każdy przypadek to (nazwa skryptu, argv bez nazwy programu, pliki w bieżącym katalogu, stdin).
Bez usług zewnętrznych i bez sieci: tylko pliki lokalne, ścieżki względne i błędy walidacji
(przypadki z tests/test_deploy_helpers.py, tests/test_profile_model.py, tests/test_share_keys.py,
tests/test_fosfor_theme.py, tests/test_lean_stack.py, tests/test_model_provider.py,
tests/test_strumien_na_zywo.py i tests/test_mozg.py).
"""

from __future__ import annotations

import hashlib
import json


def _b(tekst: str) -> bytes:
    return tekst.encode("utf-8")


def _json(wartosc) -> bytes:
    return json.dumps(wartosc, ensure_ascii=False).encode("utf-8")


def _digest(wartosc: str) -> str:
    return hashlib.sha256(wartosc.encode("utf-8")).hexdigest()[:16]


# ---------------------------------------------------------------- merge_env.py

def _merge_env_cases():
    yield (
        "merge_env: aktualizuje_chroni",
        ["src.env", "profile/.env"],
        {
            "src.env": _b(
                'OPENROUTER_API_KEY=nowy\n'
                'PUSTY_W_ZRODLE=\n'
                'NOWY="x y"\n'
                'export EXPORTED=1\n'
                '# KOMENTARZ=nie\n'
            ),
            "profile/.env": _b(
                "# komentarz Hermesa\n"
                "OPENROUTER_API_KEY=stary\n"
                "WLASNY=zostaje\n"
                "PUSTY_W_ZRODLE=istniejacy\n"
            ),
        },
        b"",
    )
    yield (
        "merge_env: brak_zrodla",
        ["brak.env", ".env"],
        {".env": _b("A=1\n")},
        b"",
    )
    yield (
        "merge_env: tylko_klucz",
        ["konto.env", ".env", "--klucz", "NUMES_API_KEY"],
        {
            "konto.env": _b("NUMES_API_KEY=numes-test\nNUMES_EMAIL=a@b.c\nNUMES_HASLO=test\n"),
            ".env": _b("A=1\n"),
        },
        b"",
    )
    yield (
        "merge_env: klucz_na_koncu",
        ["src.env", "dst.env", "--klucz"],
        {
            "src.env": _b("A=1\nB=2\n"),
            "dst.env": _b("C=3\n"),
        },
        b"",
    )
    yield (
        "merge_env: panel_profili",
        ["src.env", "dane/profiles/jarvo/.env"],
        {
            "src.env": _b("OPENROUTER_API_KEY=nowy\nBRAK=zrodlo\n"),
            "dane/.env": _b(
                "# jarvo:panel OPENROUTER_API_KEY\n"
                "OPENROUTER_API_KEY=stary\n"
                "# jarvo:panel BRAK\n"
            ),
            "dane/profiles/jarvo/.env": _b("OPENROUTER_API_KEY=agent-stary\nINNY=1\n"),
        },
        b"",
    )
    yield (
        "merge_env: panel_puste_znika",
        ["src.env", "dane/profiles/jarvo/.env"],
        {
            "src.env": _b("OPENROUTER_API_KEY=nowy\n"),
            "dane/.env": _b(
                "# jarvo:panel OPENROUTER_API_KEY\n"
                "OPENROUTER_API_KEY=\n"
            ),
            "dane/profiles/jarvo/.env": _b("OPENROUTER_API_KEY=stary\n"),
        },
        b"",
    )
    yield (
        "merge_env: unicode_wartosci",
        ["src.env", "dst.env"],
        {
            "src.env": _b("POLSKI=zażółć gęślą jaźń\nEMOJI=😀\nKLUCZ=1\n"),
            "dst.env": _b("A=1\n"),
        },
        b"",
    )
    yield (
        "merge_env: zle_utf8",
        ["src.env", "dst.env"],
        {
            "src.env": b"OPENROUTER_API_KEY=\xff\n",
            "dst.env": b"A=1\n",
        },
        b"",
    )
    yield ("merge_env: za_malo_arg", [], {}, b"")
    yield ("merge_env: jeden_arg", ["src.env"], {"src.env": b"A=1\n"}, b"")


# ---------------------------------------------------------- merge_host_config.py

def _merge_host_config_cases():
    fleet = _b(
        "model:\n"
        "  default: anthropic/claude-haiku-4.5\n"
        "  provider: openrouter\n"
        "timezone: Europe/Warsaw\n"
        "platform_toolsets:\n"
        "  telegram:\n"
        "    - kanban\n"
        "gateway:\n"
        "  multiplex_profiles: true\n"
        "  profile_routes:\n"
        "    - name: owner-dm\n"
        "      chat_id: '1'\n"
        "kanban:\n"
        "  dispatch_in_gateway: true\n"
        "platforms:\n"
        "  telegram:\n"
        "    require_mention: true\n"
        "tts:\n"
        "  provider: matcha\n"
        "  providers:\n"
        "    matcha:\n"
        "      type: command\n"
        "      voice: pl-PL-Matcha-Meski\n"
    )
    target = _b(
        "model:\n"
        "  default: wybrany/w-setupie\n"
        "custom:\n"
        "  zostaje: true\n"
        "platform_toolsets:\n"
        "  telegram:\n"
        "    - terminal\n"
        "  discord:\n"
        "    - web\n"
        "gateway:\n"
        "  profile_routes:\n"
        "    - name: stara\n"
        "  port: 8080\n"
        "platforms:\n"
        "  telegram:\n"
        "    token_env: TELEGRAM_BOT_TOKEN\n"
        "tts:\n"
        "  provider: edge\n"
        "  edge:\n"
        "    voice: en-US-AriaNeural\n"
    )
    yield (
        "merge_host_config: scala",
        ["flota.yaml", "config.yaml"],
        {"flota.yaml": fleet, "config.yaml": target},
        b"",
    )
    yield (
        "merge_host_config: model_brak",
        ["flota.yaml", "config.yaml"],
        {"flota.yaml": _b("model:\n  default: anthropic/claude-haiku-4.5\n")},
        b"",
    )
    yield (
        "merge_host_config: force_model",
        ["flota.yaml", "config.yaml", "--force-model"],
        {
            "flota.yaml": _b(
                "model:\n"
                "  default: anthropic/claude-haiku-4.5\n"
                "  provider: openrouter\n"
            ),
            "config.yaml": _b(
                "model:\n"
                "  default: przyklad/z-obrazu\n"
                "  provider: auto\n"
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: force_model_na_poczatku",
        ["--force-model", "flota.yaml", "config.yaml", "--force-model", "extra"],
        {
            "flota.yaml": _b(
                "model:\n"
                "  default: anthropic/claude-haiku-4.5\n"
                "  provider: openrouter\n"
            ),
            "config.yaml": _b(
                "model:\n"
                "  default: przyklad/z-obrazu\n"
                "  provider: auto\n"
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: model_nietkniety_marker",
        ["flota.yaml", "config.yaml"],
        {
            "flota.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: deepseek/deepseek-v4-flash\n"
            ),
            "config.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: deepseek/deepseek-v4-pro\n"
            ),
            ".jarvo-host-model.json": _json(
                {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: model_reczny_zostaje",
        ["flota.yaml", "config.yaml"],
        {
            "flota.yaml": _b(
                "model:\n"
                "  provider: openrouter\n"
                "  default: anthropic/claude-haiku-4.5\n"
            ),
            "config.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: claude-opus-5-5\n"
            ),
            ".jarvo-host-model.json": _json(
                {"provider": "openrouter", "default": "anthropic/claude-haiku-4.5"}
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: stream_reasoning",
        ["host.yaml", "cel.yaml"],
        {
            "host.yaml": _b(
                "plugins:\n"
                "  stream_reasoning_deltas: true\n"
                "  enabled:\n"
                "    - jarvo-sesje\n"
            ),
            "cel.yaml": _b(
                "plugins:\n"
                "  enabled:\n"
                "    - jarvo-hq\n"
                "    - jarvo-wiedza\n"
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: stt_i_kanban",
        ["flota.yaml", "config.yaml"],
        {
            "flota.yaml": _b(
                "kanban:\n"
                "  max_in_progress: 3\n"
                "  max_in_progress_per_profile: 2\n"
                "stt:\n"
                "  provider: local_command\n"
                "  language: pl\n"
            ),
            "config.yaml": _b(
                "kanban:\n"
                "  dispatch_in_gateway: true\n"
                "stt:\n"
                "  enabled: true\n"
                "  provider: local\n"
                "  local:\n"
                "    model: base\n"
            ),
        },
        b"",
    )
    yield (
        "merge_host_config: bez_plikow",
        ["brak.yaml", "config.yaml"],
        {},
        b"",
    )
    yield (
        "merge_host_config: unicode_wartosci",
        ["flota.yaml", "config.yaml"],
        {
            "flota.yaml": _b(
                "timezone: Europe/Warsaw\n"
                "memory:\n"
                "  opis: Zażółć G\u0301 jaźń\n"
            ),
        },
        b"",
    )
    yield ("merge_host_config: tylko_force", ["--force-model"], {}, b"")
    yield ("merge_host_config: jeden_arg", ["flota.yaml"], {"flota.yaml": b"{}\n"}, b"")


# ------------------------------------------------------------ profile_model.py

def _profile_model_cases():
    soul = _b(
        "# Web\n"
        "\n"
        "protokół\n"
        "\n"
        "<!-- Jarvo:CALIBRATION wykonawca -->\n"
        "stara kalibracja\n"
        "<!-- /JARVO:CALIBRATION -->\n"
        "\n"
        "## Język\n"
    )
    yield (
        "profile_model: snapshot",
        ["snapshot", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: openrouter\n"
                "  default: anthropic/claude-sonnet-5\n"
                "x: 1\n"
            ),
        },
        b"",
    )
    yield (
        "profile_model: snapshot_brak_config",
        ["snapshot", "prof"],
        {"prof/keep": b"x\n"},
        b"",
    )
    yield (
        "profile_model: snapshot_unicode",
        ["snapshot", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: deepseek\n"
                "  default: deepseek/żółć😀\n"
            ),
        },
        b"",
    )
    yield (
        "profile_model: restore_untouched",
        ["restore", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: deepseek/deepseek-v4-flash\n"
            ),
            "prof/.jarvo-model-before.json": _json(
                {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}
            ),
            "prof/.jarvo-fleet-model.json": _json(
                {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}
            ),
        },
        b"",
    )
    yield (
        "profile_model: restore_panel_choice",
        ["restore", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: deepseek/deepseek-v4-pro\n"
                "  temperature: 0.2\n"
            ),
            "prof/.jarvo-model-before.json": _json(
                {"provider": "commandcode", "default": "zai-org/GLM-5.1"}
            ),
            "prof/.jarvo-fleet-model.json": _json(
                {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}
            ),
        },
        b"",
    )
    yield (
        "profile_model: restore_panel_choice_soul",
        ["restore", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: openai-codex\n"
                "  default: gpt-6-luna\n"
            ),
            "prof/SOUL.md": soul,
            "prof/.jarvo-model-before.json": _json(
                {"provider": "openrouter", "default": "anthropic/claude-sonnet-5"}
            ),
            "prof/.jarvo-fleet-model.json": _json(
                {"provider": "openai-codex", "default": "gpt-6-luna"}
            ),
        },
        b"",
    )
    yield (
        "profile_model: restore_zly_json",
        ["restore", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: openrouter\n"
                "  default: anthropic/claude-haiku-4.5\n"
            ),
            "prof/.jarvo-model-before.json": b"{",
            "prof/.jarvo-fleet-model.json": b"nie-json",
        },
        b"",
    )
    yield (
        "profile_model: restore_null_snap",
        ["restore", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: openrouter\n"
                "  default: anthropic/claude-haiku-4.5\n"
            ),
            "prof/.jarvo-model-before.json": b"null",
            "prof/.jarvo-fleet-model.json": _json(
                {"provider": "openrouter", "default": "stary/model"}
            ),
        },
        b"",
    )
    yield (
        "profile_model: restore_brak_config",
        ["restore", "prof"],
        {"prof/keep": b"x\n"},
        b"",
    )
    yield (
        "profile_model: akcja_inna",
        ["cokolwiek", "prof"],
        {
            "prof/config.yaml": _b(
                "model:\n"
                "  provider: commandcode\n"
                "  default: deepseek/deepseek-v4-pro\n"
            ),
            "prof/.jarvo-model-before.json": _json(
                {"provider": "commandcode", "default": "zai-org/GLM-5.1"}
            ),
            "prof/.jarvo-fleet-model.json": _json(
                {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}
            ),
        },
        b"",
    )
    yield ("profile_model: za_malo_arg", [], {}, b"")
    yield ("profile_model: jeden_arg", ["restore"], {}, b"")


# ------------------------------------------------------------- enable_plugin.py

def _enable_plugin_cases():
    yield (
        "enable_plugin: komentarze_i_disabled",
        ["config.yaml", "jarvo-hq"],
        {
            "config.yaml": _b(
                "# konfiguracja hosta\n"
                "plugins:\n"
                "  enabled: [inny]\n"
                "  disabled: [jarvo-hq, stary]\n"
                "model: x  # zostaje\n"
            ),
        },
        b"",
    )
    yield (
        "enable_plugin: drugi_raz",
        ["config.yaml", "jarvo-hq"],
        {
            "config.yaml": _b(
                "plugins:\n"
                "  enabled:\n"
                "    - inny\n"
                "    - jarvo-hq\n"
                "  disabled:\n"
                "    - stary\n"
                "model: x\n"
            ),
        },
        b"",
    )
    yield (
        "enable_plugin: brak_konfiguracji",
        ["config.yaml", "jarvo-hq"],
        {},
        b"",
    )
    yield (
        "enable_plugin: plugins_nie_mapa",
        ["config.yaml", "jarvo-hq"],
        {"config.yaml": _b("plugins: x\nmodel: y\n")},
        b"",
    )
    yield (
        "enable_plugin: disabled_string",
        ["config.yaml", "a"],
        {
            "config.yaml": _b(
                "plugins:\n"
                "  enabled:\n"
                "    - inny\n"
                "  disabled: abc\n"
                "model: y\n"
            ),
        },
        b"",
    )
    yield (
        "enable_plugin: puste_yaml",
        ["config.yaml", "jarvo-hq"],
        {"config.yaml": b""},
        b"",
    )
    yield (
        "enable_plugin: unicode_nazwa",
        ["config.yaml", "jarvo-żółć"],
        {"config.yaml": _b("plugins:\n  enabled:\n    - inny\n")},
        b"",
    )
    yield ("enable_plugin: za_malo_arg", [], {}, b"")
    yield ("enable_plugin: jeden_arg", ["config.yaml"], {}, b"")


# ------------------------------------------------------------ install_themes.py

PALETTES = _b(
    "default: jarvo\n"
    "themes:\n"
    '  - {name: jarvo, label: "Jarvo · biało-czerwony", color: "#F2F1E8", frame: "#D4213D", '
    'fill: "#D4213D", bg: "#10131C", muted: "#A3A8B6", line: "#5C1A27", accent: "#FF4D63", '
    'description: "Jarvo: biel i czerwień, neonowe ramki"}\n'
    '  - {name: fosfor, label: "Fosfor · błękit", color: "#89cff0"}\n'
    '  - {name: fosfor-bursztyn, color: "#ffb000"}\n'
    '  - {name: fosfor-zielen, color: "#41ff7a"}\n'
    '  - {name: fosfor-biel, color: "#eef3ff"}\n'
)
THEME_CSS = _b("/* test */\n  body { color: var(--fos); }\n")
ICONS = _b("# komentarz\n= /jarvo\n..##..\n.####.\n= default\n......\n")


def _branding(palety: bytes = PALETTES, css: bytes = THEME_CSS, icons: bytes | None = ICONS):
    pliki = {
        "repo/branding/fosfor/palettes.yaml": palety,
        "repo/branding/fosfor/theme.css": css,
    }
    if icons is not None:
        pliki["repo/branding/fosfor/icons.txt"] = icons
    return pliki


def _install_themes_cases():
    yield (
        "install_themes: instaluje_domyslny",
        ["repo", "dane"],
        {**_branding(), "dane/config.yaml": _b("dashboard:\n  theme: default\nmodel: x\n")},
        b"",
    )
    yield (
        "install_themes: stary_fosfor",
        ["repo", "dane"],
        {**_branding(), "dane/config.yaml": _b("dashboard:\n  theme: fosfor-biel\n")},
        b"",
    )
    yield (
        "install_themes: wybor_zostaje",
        ["repo", "dane"],
        {
            **_branding(),
            "dane/config.yaml": _b("dashboard:\n  theme: fosfor-bursztyn\n"),
            "dane/dashboard-themes/.jarvo-bialo-czerwony": b"",
        },
        b"",
    )
    yield (
        "install_themes: brak_konfiguracji",
        ["repo", "dane"],
        _branding(),
        b"",
    )
    yield (
        "install_themes: bez_icons",
        ["repo", "dane"],
        _branding(icons=None),
        b"",
    )
    yield (
        "install_themes: zly_kolor_dlugosc",
        ["repo", "dane"],
        _branding(
            palety=_b(
                "default: zly\n"
                "themes:\n"
                '  - {name: zly, color: "#12345"}\n'
            )
        ),
        b"",
    )
    yield (
        "install_themes: zly_kolor_hex",
        ["repo", "dane"],
        _branding(
            palety=_b(
                "default: zly\n"
                "themes:\n"
                '  - {name: zly, color: "#zzz"}\n'
            )
        ),
        b"",
    )
    yield (
        "install_themes: brak_palet",
        ["repo", "dane"],
        {"repo/branding/fosfor/theme.css": THEME_CSS},
        b"",
    )
    yield ("install_themes: za_malo_arg", [], {}, b"")
    yield ("install_themes: jeden_arg", ["repo"], {}, b"")


# ---------------------------------------------------------------- share_keys.py

def _share_keys_cases():
    yield (
        "share_keys: klucze_dostawcow",
        ["hermes"],
        {
            "hermes/.env": _b(
                "COMMANDCODE_API_KEY=cc-1\n"
                "OPENROUTER_API_KEY=or-1\n"
                "TELEGRAM_BOT_TOKEN=123:x\n"
                "API_SERVER_KEY=root\n"
            ),
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo/.env": _b(
                "API_SERVER_KEY=secret-a\n"
                "OPENROUTER_API_KEY=\n"
            ),
            "hermes/profiles/jarvo-web/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo-web/.env": _b(
                "API_SERVER_KEY=secret-b\n"
                "OPENROUTER_API_KEY=or-own\n"
            ),
        },
        b"",
    )
    yield (
        "share_keys: wlasna_wartosc_i_edycja_w_bloku",
        ["hermes"],
        {
            "hermes/.env": _b(
                "COMMANDCODE_API_KEY=cc-2\n"
                "FIREWORKS_API_KEY=root\n"
            ),
            "hermes/profiles/jarvo-web/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo-web/.env": _b(
                "API_SERVER_KEY=secret-a\n"
                "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)\n"
                "COMMANDCODE_API_KEY=cc-web\n"
                "# <<< Jarvo: klucze wspólne\n"
            ),
            "hermes/.jarvo-shared-keys.json": _json(
                {
                    "jarvo-web": {
                        "COMMANDCODE_API_KEY": _digest("cc-1"),
                        "FIREWORKS_API_KEY": _digest("root"),
                    }
                }
            ),
        },
        b"",
    )
    yield (
        "share_keys: nadpisz",
        ["hermes", "--nadpisz", "COMMANDCODE_API_KEY"],
        {
            "hermes/.env": _b(
                "COMMANDCODE_API_KEY=cc-3\n"
                "FIREWORKS_API_KEY=root\n"
            ),
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo/.env": _b(
                "API_SERVER_KEY=secret-a\n"
                "COMMANDCODE_API_KEY=own\n"
            ),
            "hermes/profiles/jarvo-web/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo-web/.env": _b(
                "API_SERVER_KEY=secret-b\n"
                "FIREWORKS_API_KEY=own2\n"
            ),
        },
        b"",
    )
    yield (
        "share_keys: usun_klucz",
        ["hermes"],
        {
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
            "hermes/profiles/jarvo/.env": _b(
                "API_SERVER_KEY=secret-a\n"
                "\n"
                "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)\n"
                "COMMANDCODE_API_KEY=cc-1\n"
                "# <<< Jarvo: klucze wspólne\n"
            ),
            "hermes/.jarvo-shared-keys.json": _json(
                {"jarvo": {"COMMANDCODE_API_KEY": _digest("cc-1")}}
            ),
        },
        b"",
    )
    yield (
        "share_keys: brak_kluczy_tworzy_pusty",
        ["hermes"],
        {
            "hermes/.env": b"",
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
            "hermes/profiles/bez/.env": _b("X=1\n"),
        },
        b"",
    )
    yield (
        "share_keys: zly_json_stanu",
        ["hermes"],
        {
            "hermes/.env": _b("OPENROUTER_API_KEY=or-1\n"),
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
            "hermes/.jarvo-shared-keys.json": b"{",
        },
        b"",
    )
    yield (
        "share_keys: unicode_wartosc",
        ["hermes"],
        {
            "hermes/.env": _b("OPENROUTER_API_KEY=or-żółć😀\n"),
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
        },
        b"",
    )
    yield (
        "share_keys: zle_utf8_env",
        ["hermes"],
        {
            "hermes/.env": b"OPENROUTER_API_KEY=\xff\n",
            "hermes/profiles/jarvo/config.yaml": _b("model: x\n"),
        },
        b"",
    )
    yield (
        "share_keys: home_brak",
        ["nie-ma"],
        {},
        b"",
    )
    yield (
        "share_keys: nadpisz_na_koncu",
        ["hermes", "--nadpisz"],
        {},
        b"",
    )
    yield ("share_keys: za_malo_arg", [], {}, b"")


def przypadki():
    yield from _merge_env_cases()
    yield from _merge_host_config_cases()
    yield from _profile_model_cases()
    yield from _enable_plugin_cases()
    yield from _install_themes_cases()
    yield from _share_keys_cases()
