# KairOS na ASUS Zenbook Pro Duo 15 OLED (UX582ZW)

Stan na 2026-11-10. Dane o sprzęcie pochodzą ze zrzutu ekranu z Windowsa
(procesor, grafika, Wi-Fi, dysk, pamięć) i z publicznych opisów tego modelu.
Pozycje oznaczone „do potwierdzenia” wymagają listy urządzeń z tego
konkretnego egzemplarza — tworzy ją `sprawdz-sprzet.bat` (plik `sprzet.txt`).

## Co jest w tym komputerze i czego wymaga

| Element | Co to jest | Czego potrzebuje KairOS | Da się sprawdzić w emulatorze | Stan |
|---|---|---|---|---|
| Start | UEFI, bez trybu Legacy/CSM (12. generacja Intela) | program startowy UEFI (64-bitowy), obraz ekranu z GOP zamiast VBE, mapa pamięci z UEFI, własna czcionka w obrazie | tak (OVMF) | jest od 0.9, sprawdzone w emulatorze; na laptopie jeszcze nie |
| Procesor | Core i9-12900H, 14 rdzeni | działa w trybie 32-bitowym na jednym rdzeniu; reszta rdzeni wymaga APIC/SMP | tak | jeden rdzeń: jest |
| Pamięć | 32 GB | jądro używa dziś do 1 GB | tak | częściowo |
| Dysk | Micron 3400, NVMe, 953 GB | sterownik NVMe; start z pendrive'a, żeby nie dotykać Windowsa | tak | brak |
| Ekran główny | 15,6" OLED, wg specyfikacji 3840×2160, przez Intel Iris Xe | obraz ustawiony przez UEFI (GOP) wystarczy; własna zmiana rozdzielczości wymaga sterownika Iris Xe | GOP: tak | brak (zależy od startu UEFI) |
| Drugi ekran (ScreenPad Plus) | 14", wg specyfikacji 3840×1100, także przez Iris Xe | sterownik grafiki Intela, który sam włącza drugie wyjście; UEFI zwykle daje tylko jeden obraz | **nie** | brak; najtrudniejsza pozycja po Wi-Fi |
| Grafika NVIDIA RTX 3070 Ti | osobny układ | nic — ekrany obsługuje układ Intela; RTX zostaje wyłączony | — | niepotrzebna |
| Klawiatura | wbudowana; w laptopach ASUS zwykle widziana jak PS/2 | obecny sterownik PS/2, jeśli tak jest; inaczej I2C-HID | PS/2: tak | do potwierdzenia |
| Płytka dotykowa | zwykle I2C-HID (ELAN/ASUS) | ACPI + sterownik I2C Intela + HID | nie | brak |
| Mysz Arc z odbiornikiem | urządzenie USB HID | kontroler xHCI + HID | tak | jest od 0.10, na laptopie nie sprawdzone |
| Dźwięk | Intel HD Audio z kodekiem Realtek (wg opisów ALC294) | sterownik HD Audio (jest); głośniki wbudowane mogą wymagać osobnego włączenia wzmacniacza, specyficznego dla modelu | kontroler: tak; ten kodek: nie | sterownik ogólny: jest; głośniki: do potwierdzenia |
| Wi-Fi | Intel AX211 | sterownik z firmware'em Intela, WPA2/WPA3 | nie | brak; zamiast tego telefon albo przejściówka Ethernet po USB (jest od 0.10) |
| Bluetooth | część AX211 | USB + stos Bluetooth | nie | brak |
| Ethernet | brak gniazda | — | — | — |
| USB | xHCI, dwa porty Thunderbolt 4, jeden USB-A | sterownik xHCI | tak | jest od 0.10, na laptopie nie sprawdzone |
| Bateria, klawisze funkcyjne, jasność | sterownik wbudowany (EC) przez ACPI | interpreter ACPI | częściowo | brak |
| Kamera, czytnik kart | — | — | — | poza planem |

## Rozdzielczość

- **Ekran główny:** KairOS dostanie obraz w takiej rozdzielczości, jaką
  ustawi UEFI — zwykle natywnej, czyli 3840×2160. Samodzielnie zmienić jej
  nie umie (do tego trzeba sterownika Iris Xe).
- **Czytelność:** dzisiejsza czcionka ma 8×16 punktów. Na 15,6" w 4K litera
  miałaby ok. 0,7 mm szerokości. Potrzebne jest skalowanie interfejsu:
  ×2 daje obszar roboczy jak 1920×1080, ×3 jak 1280×720.
- **Pamięć i szybkość:** obraz 4K to 33 MB na jedną klatkę; jądro rysuje
  programowo, bez akceleracji. Przy 32 GB pamięci i tym procesorze to nie
  jest przeszkoda, ale bufor ekranu wymaga zmian w jądrze (dziś okno na
  obraz i pula pamięci są obliczone na 1024×768).
- **Drugi ekran:** 3840×1100, ale dopiero ze sterownikiem Iris Xe. UEFI daje
  jeden obraz; co w tym czasie pokaże ScreenPad (nic, kopię, fragment) —
  nie wiadomo, okaże się przy pierwszej próbie.
- Rozdzielczości pochodzą ze specyfikacji producenta; rzeczywiste wartości
  tego egzemplarza pokażą ustawienia ekranu w Windowsie.

## Jądro 64-bitowe

Na tym laptopie rejestry części urządzeń (bardzo możliwe, że także karty
dźwiękowej) leżą powyżej 4 GB, czyli poza zasięgiem jądra 32-bitowego;
UEFI przekazuje też sterowanie w trybie 64-bitowym, a z 32 GB pamięci
jądro 32-bitowe widzi ułamek. Wniosek: dla tej maszyny potrzebna jest
kompilacja 64-bitowa jądra, obok dotychczasowej 32-bitowej dla starych
komputerów. Większość kodu jest wspólna; osobne są: wejście z programu
startowego, obsługa przerwań, przełączanie wątków, stronicowanie
i wywołania systemowe.

Zmiana planu (2026-12-28): na początek krótsza droga. Program startowy
UEFI (wersja 0.9) przełącza procesor z powrotem w tryb 32-bitowy i uruchamia
dotychczasowe jądro, a urządzenia powyżej 4 GB ma udostępnić rozszerzone
stronicowanie (PAE) — to dużo mniej przeróbek niż pełne jądro 64-bitowe,
a do Internetu i czatu wystarcza. Jądro 64-bitowe zostaje na później
(więcej niż 1 GB pamięci, wiele rdzeni).

## Kolejność prac dla tej maszyny

1. Start przez UEFI z pendrive'a, jądro 64-bitowe, skalowanie obrazu,
   system plików w pamięci (bez dotykania dysku). Po tym kroku KairOS pokaże pulpit na głównym ekranie;
   klawiatura zadziała, jeśli jest widziana jak PS/2.
2. xHCI + urządzenia HID: mysz Arc, klawiatura USB na zapas.
3. Pendrive jako dysk (pliki zostają po wyłączeniu).
4. Sieć przez telefon na kablu USB albo przejściówkę Ethernet → działa czat.
5. Dźwięk na tym kodeku: najpierw gniazdo słuchawkowe, potem głośniki.
6. NVMe — dopiero gdy będzie osobna partycja dla KairOS-a i instalator.
7. Drugi ekran (sterownik Iris Xe), płytka dotykowa (I2C), bateria (ACPI).
8. Wi-Fi AX211.

Pozycje 1–4 i NVMe można napisać i sprawdzić w emulatorze przed pierwszą
próbą na laptopie. Pozycje 5, 7 i 8 da się dokończyć tylko na samym
laptopie, metodą: próba, wynik (`pci`, `sound nodes`), poprawka.

## Bezpieczeństwo prób na prawdziwym sprzęcie

- KairOS startuje z pendrive'a i nie ma sterownika NVMe, więc do dysku
  z Windowsem fizycznie nie ma jak sięgnąć. Sterownik NVMe, gdy powstanie,
  będzie domyślnie tylko czytał i pisał wyłącznie na partycję oznaczoną dla
  KairOS-a.
- Jądro nie zapisuje ustawień UEFI ani pamięci układów (firmware).
- Głośność jest ograniczana programowo (domyślnie 30%), a pierwsze próby
  dźwięku na laptopie robimy na słuchawkach, nie na głośnikach.
- Przed pierwszą próbą: kopia ważnych danych. Na komputerze z włączonym
  BitLockerem zmiana kolejności startu potrafi zapytać o klucz odzyskiwania.
