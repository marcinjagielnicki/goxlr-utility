# Skróty klawiatury i myszy: projekt

Status: zaakceptowany 2026-12-27

## Cel

Użytkownik GoXLR na Windows chce szybko wyciszyć mikrofon, np. gdy kaszle, bez sięgania do urządzenia. Trzyma klawisz lub przycisk myszy: mikrofon milczy. Puszcza: mikrofon wraca. Działa także, gdy aktywne jest inne okno, w tym gra.

## Zakres

- Windows, skróty globalne: klawisz lub przycisk myszy, opcjonalnie z Ctrl/Alt/Shift/Win.
- Akcje: Cough oraz mute faderów A, B, C, D.
- Strona konfiguracji `/hotkeys` serwowana przez daemona.

Poza zakresem: nasłuch na macOS i Linuksie, zmiany w głównym UI, inne akcje (efekty, sample, profile), blokowanie klawisza przed dotarciem do aktywnej aplikacji.

Porażką byłoby: mikrofon zostaje wyciszony po puszczeniu klawisza, opóźnienia wejścia w grach, zapisywanie naciśnięć klawiszy.

## Podejścia

1. AutoHotkey i istniejące API. Bez zmian w kodzie, ale wymaga dodatkowego programu, skryptu i trybu Toggle.
2. **Wybrane:** nasłuch w daemonie i mała strona konfiguracji. Jeden program, zmiana w jednym repo. Koszt: utrzymywanie własnej wersji Utility.
3. Nasłuch w daemonie i ekran w głównym UI. Najlepsza integracja, ale wymaga forka drugiego repo.

Użytkownik wybrał 2: konfiguracja bez skryptów, bez drugiego repo.

## Działanie

### Wirtualne przyciski
`Device` przechowuje zbiór przycisków wciśniętych skrótem. `monitor_inputs` porównuje z `last_buttons` sumę przycisków fizycznych i wirtualnych. Zmiana skrótu wywołuje to samo przetwarzanie.

Skutki:
- Hold/Toggle, Mute to X, długie przytrzymanie, TTS i podświetlenie działają jak przy fizycznym przycisku.
- Gdy przycisk fizyczny i skrót są wciśnięte razem, puszczenie jednego nie kończy akcji.
- Skrót działa na wszystkich podłączonych GoXLR.

### Nasłuch na Windows
- Raw Input z `RIDEV_INPUTSINK` w osobnym wątku z ukrytym oknem. Nie wpina się w łańcuch wejścia, więc nie opóźnia gier. `RegisterHotKey` odpada: nie obsługuje myszy ani zdarzenia puszczenia.
- Powtórzenia klawisza są ignorowane.
- Dodatkowe modyfikatory nie blokują skrótu: Mysz 4 działa też przy trzymanym Shift.
- Akcja kończy się po puszczeniu głównego klawisza, niezależnie od kolejności puszczania modyfikatorów.
- Zabezpieczenie przed zawieszonym wyciszeniem: blokada ekranu, uśpienie, zmiana lub usunięcie skrótu zwalniają wirtualne przyciski. Podczas trzymania stan klawisza jest też okresowo sprawdzany w systemie.

### Ustawienia i API
- Skróty są globalne, w pliku ustawień daemona. Brak pola w starym pliku oznacza brak skrótów.
- Jedna akcja ma najwyżej jeden skrót. Ten sam skrót dla dwóch akcji jest odrzucany z czytelnym błędem.
- Nowe `DaemonCommand` do ustawienia i usunięcia skrótu; aktualne skróty i informacja o wsparciu systemu w `DaemonStatus`.

### Strona `/hotkeys`

    Skróty GoXLR
    Akcja               Skrót
    Cough (mikrofon)    [ Mysz 4 ]   [Zmień] [Usuń]
      Tryb: (•) Trzymanie  ( ) Przełączanie
    Mute fader A        [ brak   ]   [Zmień]
    ...

- "Zmień" uruchamia przechwytywanie po stronie daemona: "Naciśnij klawisz lub przycisk myszy". Esc anuluje, limit 10 s.
- Sam lewy lub prawy przycisk myszy jest odrzucany.
- Tryb Cough jest częścią profilu. Strona używa `SaveCoughIsHold`, które od razu zapisuje w pliku profilu tylko ten wybór, bez innych niezapisanych zmian.
- Na macOS i Linuksie strona informuje, że skróty nie są obsługiwane.

### Prywatność
Daemon nie loguje i nie zapisuje naciśnięć. Przechwytywanie i zmiana skrótów działają tylko dla żądań z tego samego komputera i z własnej strony daemona, także przy włączonym dostępie z sieci. Inaczej obca strona mogłaby przypisywać litery i podglądać pisanie po stanie wyciszenia.

## Ograniczenia

- Klawisz trafia też do aktywnej aplikacji.
- Gdy aktywne okno działa jako administrator, a Utility nie, Windows ukrywa przed nim wejście.
- `AI_POLICY.md` upstreamu wyklucza PR z tym kodem. Zmiana jest do użytku we własnej wersji.

## Weryfikacja

- Testy jednostkowe: dopasowanie skrótów, powtórzenia, modyfikatory, konflikty, zwalnianie, odczyt starych ustawień, łączenie przycisków fizycznych i wirtualnych.
- Kompilacja i clippy dla Windows.
- Test ręczny na Windows z GoXLR: Cough w Hold i Toggle, gra na pełnym ekranie, boczny przycisk myszy, blokada ekranu podczas trzymania.

## Decyzje wykonawcy

Nazwy typów i pól, podział na moduły, wygląd strony, częstotliwość sprawdzania stanu klawisza.
