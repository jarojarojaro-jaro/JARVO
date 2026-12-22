---
name: przepisy-montazu
description: "Przepisy montażu: gadająca głowa, podcast, tutorial, short."
version: 1.0.0
author: "Jarvo (przepisy za Forward-Future/scarlet skills, MIT; wzory ruchu za iart-ai/motion-skills i Moh4696/cinematic-skill, MIT)"
license: MIT
metadata:
  hermes:
    tags: [video, editing, talking-head, podcast, multicam, tutorial, screen-recording, shorts, recipe, motion]
    related_skills: [przejscie-dialogowe, nagranie, clipmaker, typografia-edit, dwa-ekrany, kolor, napisy, lektor-i-dzwiek, formaty-wideo, kontrola-wideo, film-z-kodu, hooki]
  jarvo:
    agent: jarvo-wideo
    autonomy: A1
    reviewed: "2026-12-13"
---

# Przepisy montażu

Gotowa kolejność przejść dla czterech rodzajów nagrania mowy, zawsze naszymi narzędziami (`jarvo skrypt ciecie`, `jarvo skrypt montaz`,
`jarvo skrypt projekt`, `jarvo skrypt napisy`, `jarvo skrypt kolor`, `jarvo skrypt qa_wideo`). Skill `nagranie` opisuje każde narzędzie krok po kroku, a przepis
mówi, co w danym rodzaju robisz inaczej: tempo, kadr, zbliżenia, przebitki, dźwięk i kontrolę. Czytasz tylko plik
swojego przepisu, a przy grafice w ruchu także [`references/wzory-ruchu.md`](references/wzory-ruchu.md).

## Kiedy użyć
- Surowe nagranie osoby mówiącej do zmontowania w całości: rozmowa do kamery, podcast albo wywiad, nagranie ekranu z komentarzem, pion na social.
- Prośba nazywa rodzaj („zmontuj podcast”, „tutorial z nagrania ekranu”, „zrób shorta z tego nagrania”) albo pyta o zbliżenia, J/L, przyspieszanie czekania, zoom na okno.

## Kiedy NIE używać
- Kilka rolek z długiego nagrania → `clipmaker` (kryteria wyboru 15…90 s są w jego `master-prompt.md`).
- Film z tematu bez nagrania → `krotki-film`, demo strony nagrywane przez nas → `demo-strony`.
- Samo pierwsze cięcie mowy bez reszty montażu → `przejscie-dialogowe`.

## Przepisy
| Nagranie | Przepis | Najważniejsze różnice |
|---|---|---|
| jedna osoba do kamery, explainer, komentarz | [`references/gadajaca-glowa.md`](references/gadajaca-glowa.md) | zbliżenia na jump cutach, osoba, nakładka albo przykrycie |
| podcast, wywiad, kilka kamer i mikrofonów | [`references/podcast.md`](references/podcast.md) | synchronizacja, rytm rozmowy, kamera za myślą, J/L, belki z nazwiskiem |
| nagranie ekranu, lekcja, kodowanie | [`references/tutorial.md`](references/tutorial.md) | przyspieszone czekanie, kadr na aktywne okno, wynik ma czas wybrzmieć |
| pion 9:16 z nagrania (surowe albo z długiego filmu) | [`references/short.md`](references/short.md) | hook w 2 s, ciasne tempo, zmiana co 2…3 s, napisy poza strefami |

## Wspólny łańcuch (kolejność się nie zmienia)
1. **Przegląd:** `jarvo skrypt qa_wideo <nagranie>` i `jarvo skrypt kadry arkusz <nagranie> --klatek 6` → `vision_analyze`: rodzaj nagrania, ile osób i kamer, ekran, jakość.
2. **Przejście dialogowe:** skill `przejscie-dialogowe` z tempem z przepisu, potem `jarvo skrypt ciecie zloz` i `jarvo skrypt ciecie sprawdz`.
3. **Dźwięk:** `jarvo skrypt montaz glos` z poziomem z tła, muzyka 12…15 dB pod mową (`jarvo skrypt projekt sciszanie`), na końcu `jarvo skrypt montaz glosnosc --lufs -14`.
4. **Kadr i zbliżenia:** z przepisu (`jarvo skrypt montaz kadr`, `jarvo skrypt projekt kadr`, `jarvo skrypt projekt tnij`).
5. **Wsparcie obrazu:** przebitki, nakładki i grafika tylko tam, gdzie wyjaśniają zdanie (`typografia-edit`, `film-z-kodu` silnik motion-broll, `dobor-ujec`).
6. **Przejścia:** zwykłe cięcia w rozmowie i na zbliżeniach, przejście (`jarvo skrypt projekt przejscie`) tylko na prawdziwej zmianie rozdziału, miejsca albo czasu.
7. **Kolor:** skill `kolor` po cięciu i przed napisami, dopasowanie kamer (`jarvo skrypt kolor dopasuj`) przy kilku kamerach.
8. **Napisy:** skill `napisy` na końcu łańcucha, w pionie nad strefą platformy (`--platforma`).
9. **Projekt i kontrola:** projekt edytora obok filmu (`jarvo skrypt ciecie projekt`), potem `kontrola-wideo` i `jarvo skrypt qa_wideo <plik> --nagranie --platforma <platforma> --ciecia <lista>`.

Prośba o jedno przejście („tylko dźwięk”, „tylko zbliżenia”) robi tylko to przejście na istniejącym projekcie,
bez ruszania reszty montażu i synchronizacji.

## Zasady wspólne
- Każda zmiana projektu ma `--powod`, bo właściciel ocenia ją w recenzji edytora HQ.
- Na ekranie stoją tylko słowa mówcy albo liczby i nazwy z nagrania i materiałów właściciela, nigdy wymyślone.
- Liczba z transkrypcji, która nie zgadza się z resztą wypowiedzi, nie trafia na ekran, a w RAPORT stoi pytanie o nią.
- Hook na początek (zimne otwarcie) to propozycja: kopia chwili z dalszej części na początku, oryginał zostaje na miejscu, a w RAPORT stoi druga kandydatka.
- Brakujący materiał (zdjęcie, zrzut, klip, o którym mówi mówca) wpisujesz do RAPORT jako prośbę z czasem i słowami mówcy.

## Wyjścia
- Film i projekt edytora jak w `nagranie`, w RAPORT przepis, który wybrałeś, decyzje inne niż w przepisie i sekcja „Do decyzji”.

## Definition of Done
- [ ] przepis dobrany do rodzaju nagrania i przeczytany, wspólny łańcuch w kolejności,
- [ ] punkty „Przed oddaniem” z pliku przepisu sprawdzone na gotowym filmie,
- [ ] `jarvo skrypt ciecie sprawdz` i `jarvo skrypt qa_wideo` bez błędów, `kontrola-wideo` ≥ 85, projekt edytora obok filmu.
