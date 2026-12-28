# KairOS — założenia

Spisane 2026-11-09 na podstawie rozmowy, od której projekt się zaczął.

## Cel

Hobbystyczny, w pełni własny system operacyjny na komputery PC:

- napisany od zera — nie dystrybucja Linuksa i nie klon istniejącego systemu,
- mały i oszczędny, działający także na starym sprzęcie (PC po 2000 r.),
- docelowo z graficznym interfejsem użytkownika,
- prywatny i bezpieczny z konstrukcji,
- z modelem językowym jako częścią systemu: rozmowa z modelem przez API
  i możliwość tworzenia przez niego aplikacji bezpośrednio w działającym systemie,
- nieznany nikomu z zewnątrz: kod źródłowy zostaje wyłącznie na dysku właściciela.

## Nazwa

- **KairOS** — nazwa systemu (gr. *kairos*, „właściwy moment”).
- **Frania** — nazwa kodowa wersji 0.1, po pralce wirnikowej: prosta,
  niezniszczalna, bez zbędnej elektroniki.

## Decyzje podjęte

| Temat | Decyzja |
|---|---|
| Przeglądarka | Bez Chromium i bez przeglądarki w ogóle. Do rozmowy z modelem wystarczy natywny klient API. |
| Modele językowe | Głównie małe modele przez API (Hugging Face lub inny dostawca, protokół zgodny z OpenAI). Bez lokalnego silnika w pierwszych wersjach. |
| Architektura | Jedna baza kodu, dwie kompilacje: 32-bitowa (stary sprzęt, od Pentium) i 64-bitowa (nowe maszyny z samym UEFI). Zaczynamy od 32 bitów. |
| Język | Rust plus niezbędne minimum asemblera. |
| Sprzęt docelowy | Nieokreślony — kod pisany pod architekturę, nie pod konkretną maszynę. Jedyne twarde kryterium przy wyborze komputera testowego: przewodowa karta sieciowa Intela lub Realteka. |
| Język systemu | Wyłącznie angielski: polecenia, komunikaty, nazwy programów, komentarze w kodzie. Typografia w systemie też angielska (cudzysłowy, kropka dziesiętna). Polskie litery są jednym z kilku układów klawiatury (`keys us|de|pl`, domyślnie `us`) i częścią szerszego zestawu znaków europejskich. Dokumentacja projektu zostaje po polsku. |
| Obsługa bez myszy | Jak w ekranach UEFI: wszystko da się zrobić samą klawiaturą (klawisze funkcyjne, strzałki, Enter, Esc), legenda klawiszy jest stale widoczna na dole ekranu, a F12 zamienia strzałki we wskaźnik ze spacją jako przyciskiem. Mysz działa równolegle. |
| Jawność kodu | Od grudnia 2026 r. kod jest publiczny (github.com/Fatix85/kairOS, licencja MIT). Własne formaty zostają: protokół startu, format programów, system plików, wywołania systemowe. |

## Architektura docelowa

- **Jądro:** mikrojądro, sterowniki poza jądrem. (Wersja 0.1 to jeszcze małe
  jądro monolityczne — podział nastąpi wraz z przestrzenią użytkownika.)
- **Uprawnienia zamiast kont:** brak roota; każda aplikacja dostaje tylko te
  uprawnienia, które jej nadano. Aplikacja bez uprawnienia do sieci nie ma
  jak wysłać danych.
- **Aplikacje:** moduły WebAssembly; na pokładzie mały kompilator prostego
  języka, żeby model mógł pisać i uruchamiać programy na miejscu.
- **Dysk:** system plików z migawkami i sumami kontrolnymi, szyfrowanie
  całości (ChaCha20), rdzeń systemu tylko do odczytu.
- **Sieć:** domyślnie wyłączona, zero nasłuchujących portów, lista
  dozwolonych adresów per aplikacja, widoczny wskaźnik ruchu i dziennik połączeń.
- **Interfejs:** rysowany programowo na buforze ramki (bez sterowników GPU),
  paleta poleceń przyjmująca także język naturalny.
- **Model jako usługa systemowa:** każda aplikacja może poprosić o model;
  agent działa w transakcjach, każdą jego akcję da się cofnąć.
- **Szyfrowanie połączeń:** pierwotnie planowana gotowa biblioteka TLS
  (BearSSL); ostatecznie, od wersji 0.6, własna implementacja TLS 1.3
  i własna kryptografia.

## Cele liczbowe

- jądro poniżej 1 MB, cały system bez modelu poniżej 32 MB,
- start do pulpitu w 3 sekundy,
- praca na 64 MB RAM.

## Poza zakresem (świadomie)

WiFi, akceleracja GPU, usypianie, zgodność z programami innych systemów.
Dźwięk — później.

## Granice bezpieczeństwa

- Nieznajomość kodu podnosi koszt ataku, ale go nie wyklucza; właściwa
  ochrona ma wynikać z konstrukcji.
- Pod systemem zostaje firmware płyty głównej (i Intel ME), poza kontrolą.
- Wszystko, co trafia do modelu przez API, opuszcza maszynę. Pełna
  prywatność wymaga własnego serwera z modelem.
- Agent z dostępem do plików i uruchamiania kodu to największy wektor
  ryzyka — klient dostanie ograniczenia i zatwierdzanie akcji.

## Plan wersji

| Wersja | Zakres | Stan |
|---|---|---|
| 0.1 „Frania” | bootloader, jądro, konsola, przerwania, klawiatura, pamięć, powłoka | gotowe |
| 0.2 | stronicowanie, wątki i planista, programy w pierścieniu 3, wywołania systemowe, pierwszy pulpit | gotowe |
| 0.3 | pulpit obsługiwany myszą i klawiaturą, menu, pasek zadań, okna programów użytkownika, cztery aplikacje okienkowe | gotowe |
| 0.4 | dysk ATA, system plików KFS, programy z dysku, edytor tekstu, menedżer plików, zapamiętywane ustawienia; 0.4.1: pliki do ok. 500 GB, odczyt i zapis fragmentami, `disk grow` | gotowe |
| 0.5 | sieć: PCI, karty Intel e1000 i Realtek RTL8139, ARP, IPv4, ICMP, UDP, DHCP, DNS, TCP, HTTP | gotowe |
| 0.6 | własna kryptografia, TLS 1.3 ze sprawdzaniem certyfikatów, HTTPS, wywołanie sieciowe dla programów, czat z modelem w okienku | gotowe |
| 0.7 | dźwięk: sterownik Intel HD Audio, odtwarzanie WAV | gotowe |
| 0.8 | migawki, zamrożenie, przegląd dysku, szyfrowanie plików, sejf na hasła, dziennik połączeń, zatwierdzanie programów | gotowe |
| 0.9 | start przez UEFI: własny program startowy, czcionka w jądrze, system plików w pamięci | gotowe |
| 0.10 | PAE, obraz 4K, zegar w procesorze; USB: klawiatury, myszy, huby, pendrive'y, sieć przez telefon | gotowe |
| 0.11 | terminal z historią, okna o zmiennym rozmiarze, ustawienia czatu, aktualizacja w miejscu | gotowe |
| 0.12 | pełniejsza czcionka i emoji, polskie litery z klawiatury od razu, zapisywane rozmowy | gotowe |

Dalszy plan, przestawiony pod docelowy laptop, jest w `docs/PROJEKT-1.0.md`
(kolejność wersji) i `docs/SPRZET-UX582ZW.md` (sprzęt).

Kamień milowy: po wersji 0.6 w systemie jest rozmowa z modelem, po 1.0 system
zaczyna być rozwijany od środka.

## Decyzje otwarte

1. Maszyna testowa: ASUS Zenbook Pro Duo UX582ZW (decyzja z 2026-11-10).
   Do potwierdzenia szczegóły z `sprzet.txt` (kodek dźwięku, klawiatura).
2. Klucz API do modelu: rozmowa przez API jest rozliczana osobno od
   abonamentu aplikacji Claude i wymaga klucza z konsoli dewelopera.
3. Gdzie klucz będzie przechowywany (plik w KFS; docelowo zaszyfrowany).
