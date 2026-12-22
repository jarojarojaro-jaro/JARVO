"""Polecenia oferowane agentom muszą działać z dostarczonym programem."""
import re
from pathlib import Path

from skrypty_cli import REPO, skrypt


def teksty():
    yield REPO / 'README.md'
    for katalog in ('profiles', 'shared', 'docs'):
        for p in (REPO / katalog).rglob('*'):
            if 'jarvo-wideo' in p.parts or 'evals' in p.parts:
                continue
            if p.suffix in ('.md', '.yaml', '.yml', '.sh') and p.is_file():
                yield p


def teksty_agentow():
    """Profile, skille, toolboxy i rutyny: teksty, które czyta agent."""
    for katalog in ('profiles', 'shared'):
        for p in (REPO / katalog).rglob('*'):
            if not p.is_file() or p.suffix not in ('.md', '.yaml', '.yml', '.sh'):
                continue
            if 'jarvo-wideo' in p.parts or 'evals' in p.parts:
                continue
            if p.name in ('CHANGELOG.md', 'README.md', 'MAPA.md', 'config.yaml', 'distribution.yaml'):
                continue
            yield p


def test_polecenia_w_tekstach_floty():
    dostepne = set(re.findall(r'^  ([\w-]+)$', skrypt('--help'), re.M))
    assert dostepne
    stare = re.compile(r'(?:@@PY@@|python(?:3(?:\.\d+)?)?)[ \t]+(?:-\w+\s+)*["\']?(?:[^\s`"\']*/)?([\w-]+)\.py\b')
    nowe = re.compile(r'\bjarvo\s+skrypt[ \t]+([\w][\w.-]*)')
    bledy = []
    for p in teksty():
        for nr, linia in enumerate(p.read_text(encoding='utf-8').splitlines(), 1):
            for nazwa in stare.findall(linia):
                if nazwa in dostepne:
                    bledy.append(f'{p.relative_to(REPO)}:{nr}: stary sposób uruchomienia {nazwa}')
            for nazwa in nowe.findall(linia):
                if nazwa.rstrip('.') not in dostepne:
                    bledy.append(f'{p.relative_to(REPO)}:{nr}: nieznany skrypt {nazwa}')
    assert not bledy, '\n'.join(bledy)


def test_teksty_agentow_bez_starego_py_i_znane_skrypty():
    dostepne = set(re.findall(r'^  ([\w-]+)$', skrypt('--help'), re.M))
    assert dostepne
    stary = re.compile(r'(?<![\w-])([a-z0-9_]+)\.py\b')
    nowe = re.compile(r'\bjarvo\s+skrypt[ \t]+([\w][\w.-]*)')
    bledy = []
    for p in teksty_agentow():
        for nr, linia in enumerate(p.read_text(encoding='utf-8').splitlines(), 1):
            if p.suffix in ('.yaml', '.yml'):
                if linia.lstrip().startswith('#') or re.match(r'\s*script\s*:', linia):
                    continue
            for nazwa in stary.findall(linia):
                if nazwa in dostepne or nazwa.replace('_', '-') in dostepne:
                    bledy.append(f'{p.relative_to(REPO)}:{nr}: stary plik .py zamiast jarvo skrypt {nazwa}')
            for nazwa in nowe.findall(linia):
                if nazwa.rstrip('.') not in dostepne:
                    bledy.append(f'{p.relative_to(REPO)}:{nr}: nieznany skrypt {nazwa}')
    assert not bledy, '\n'.join(bledy)
