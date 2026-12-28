# Droga do Internetu na prawdziwym laptopie

Stan na 2026-12-28, wersja 0.9. Cel: KairOS uruchomiony na ASUS Zenbook Pro
Duo (UX582ZW) ma połączenie z Internetem i działa w nim czat z modelem.

W emulatorze ten cel jest osiągnięty od wersji 0.6: QEMU udaje przewodową
kartę sieciową i wypuszcza system do Internetu przez Windowsa. Na laptopie
nie ma gniazda Ethernet, jest tylko UEFI i Wi-Fi Intela, więc droga jest
dłuższa. Kroki są ułożone tak, żeby każdy dało się sprawdzić w emulatorze
przed próbą na sprzęcie — poza ostatnim.

| Krok | Co | Po co | Da się sprawdzić w emulatorze | Stan |
|---|---|---|---|---|
| 1 | Start przez UEFI z pendrive'a: program startowy, obraz ekranu z GOP, własna czcionka, pliki systemu w pamięci | laptop nie ma BIOS-u; bez tego nie rusza nic | tak (OVMF) | **zrobione (0.9)** |
| 2 | Urządzenia i ekran powyżej 4 GB (stronicowanie PAE), obraz większy niż 1920×1200 ze skalowaniem, zegar systemowy bez układu PIT | na tym laptopie obraz i kontroler USB najpewniej leżą powyżej 4 GB, ekran ma 3840×2160, a stary zegar bywa wyłączony | częściowo | następne |
| 3 | USB: kontroler xHCI, klawiatury i myszy | mysz Arc; klawiatura na zapas; warunek kroku 4 | tak | — |
| 4 | Karta sieciowa na USB: telefon na kablu (udostępnianie Internetu) albo przejściówka Ethernet | Internet bez sterownika Wi-Fi; telefon sam łączy się z Wi-Fi lub LTE | tak (emulowana karta USB) | — |
| 5 | Próba na laptopie: start z pendrive'a, sieć przez telefon, czat | pierwsze spotkanie z prawdziwym sprzętem; tu wyjdą różnice względem emulatora | nie | — |
| 6 | Pendrive jako dysk | żeby ustawienia (klucz API) i pliki zostawały po wyłączeniu | tak | — |
| 7 | Wi-Fi, część niezależna od karty: sieci 802.11, logowanie WPA2, szyfrowanie ramek | wspólne dla każdej karty | tylko na wektorach testowych | — |
| 8 | Wi-Fi, sterownik karty Intel AX211 z jej firmware'em | prawdziwe Wi-Fi bez telefonu | **nie** — tylko na laptopie | — |

## Krok 1 — co dokładnie działa

- `uefi/` — program startowy UEFI (64-bitowy, bez żadnej biblioteki):
  czyta jądro i obraz systemu plików z partycji FAT, wybiera tryb obrazu
  (największy do 1920×1200), pobiera mapę pamięci, przejmuje komputer od
  firmware'u, wraca do trybu 32-bitowego i skacze do jądra.
- Jądro dostaje tę samą strukturę startową co z BIOS-u, dłuższą o kilka pól.
- Czcionka wbudowana w jądro (`tools/font.py`), bo UEFI nie ma czcionki
  BIOS-u do skopiowania.
- System plików w pamięci: obraz KFS wczytany przez program startowy.
  Wszystko działa jak na dysku (także migawki), ale zmiany znikają po
  wyłączeniu — do kroku 6.
- `tools/build.py` buduje dodatkowo `kairos-uefi.img` (32 MB) do wgrania na
  pendrive; `tools/test.py --uefi` uruchamia go pod firmware'em OVMF.

Sprawdzone w QEMU z OVMF (procesor 64-bitowy, płyta q35, obraz na pendrivie
USB): pulpit 1920×1200, autotest 25/25, sieć, programy okienkowe, migawki.

## Czego się spodziewać przy kroku 5

Rzeczy, których emulator nie pokaże, a laptop może:

- **Secure Boot** trzeba wyłączyć w ustawieniach UEFI — program startowy
  nie jest podpisany.
- **Klawiatura wbudowana** zadziała, jeśli laptop udostępnia ją jak PS/2
  (w laptopach ASUS zwykle tak). Jeśli nie — dopiero po kroku 3,
  z klawiaturą USB.
- **Zegar PIT** bywa na nowych płytach Intela wyłączony; wtedy system
  stanie zaraz po starcie. Dlatego krok 2 daje drugi zegar.
- **Obraz**: jeśli firmware ma tylko tryb 3840×2160 albo trzyma obraz
  powyżej 4 GB, ekran zostanie czarny — też krok 2.
- **Drugi ekran** pozostanie nieobsłużony.

Kroki 2–4 mają sprawić, żeby pierwsza próba na laptopie miała realną
szansę; mimo to trzeba liczyć się z kilkoma rundami „próba — zdjęcie
ekranu — poprawka”.
