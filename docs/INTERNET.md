# Droga do Internetu na prawdziwym laptopie

Stan na 2026-12-28, wersja 0.10. Cel: KairOS uruchomiony na ASUS Zenbook Pro
Duo (UX582ZW) ma połączenie z Internetem i działa w nim czat z modelem.

W emulatorze ten cel jest osiągnięty od wersji 0.6: QEMU udaje przewodową
kartę sieciową i wypuszcza system do Internetu przez Windowsa. Na laptopie
nie ma gniazda Ethernet, jest tylko UEFI i Wi-Fi Intela, więc droga jest
dłuższa. Kroki są ułożone tak, żeby każdy dało się sprawdzić w emulatorze
przed próbą na sprzęcie — poza ostatnim.

| Krok | Co | Po co | Da się sprawdzić w emulatorze | Stan |
|---|---|---|---|---|
| 1 | Start przez UEFI z pendrive'a: program startowy, obraz ekranu z GOP, własna czcionka, pliki systemu w pamięci | laptop nie ma BIOS-u; bez tego nie rusza nic | tak (OVMF) | **zrobione (0.9)** |
| 2 | Urządzenia i ekran powyżej 4 GB (stronicowanie PAE), obraz do 3840×2400 ze skalowaniem, zegar zapasowy w procesorze, praca bez starego kontrolera przerwań | na tym laptopie obraz i kontroler USB najpewniej leżą powyżej 4 GB, ekran ma 3840×2160, a stary zegar bywa wyłączony | tak | **zrobione (0.10)** |
| 3 | USB: kontroler xHCI, huby, klawiatury i myszy, podłączanie w trakcie pracy | mysz Arc; klawiatura na zapas; warunek kroku 4 | tak | **zrobione (0.10)** |
| 4 | Karta sieciowa na USB: telefon na kablu (RNDIS, NCM) albo przejściówka Ethernet (ECM, NCM) | Internet bez sterownika Wi-Fi; telefon sam łączy się z Wi-Fi lub LTE | tak (karta QEMU i udawany telefon) | **zrobione (0.10)** |
| 5 | Próba na laptopie: start z pendrive'a, sieć przez telefon, czat | pierwsze spotkanie z prawdziwym sprzętem; tu wyjdą różnice względem emulatora | nie | **teraz** — instrukcja: `docs/PROBA-NA-LAPTOPIE.md` |
| 6 | Pendrive jako dysk | żeby ustawienia (klucz API) i pliki zostawały po wyłączeniu | tak | **zrobione (0.10)** |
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

## Kroki 2, 3, 4 i 6 — co dokładnie działa

- **PAE:** tablice stron w dwóch formatach, wybieranych przy starcie. Na
  procesorach od Pentium Pro urządzenia i obraz mogą leżeć powyżej 4 GB;
  Pentium i starsze zostają przy formacie klasycznym.
- **Obraz:** do 3840×2400; gęsty ekran jest powiększany całkowitą liczbą
  razy (4K → 2 razy, czyli pulpit 1920×1080). Zapis do pamięci obrazu
  w trybie łączenia zapisów (PAT), żeby 4K nie było ospałe.
- **Zegar:** jeśli stary układ nie tyka, system otwiera mu drogę przez
  lokalny kontroler APIC, a gdy to nie pomaga, używa zegara w procesorze.
  Bez starego kontrolera przerwań klawiatura idzie przez I/O APIC.
- **USB:** kilka kontrolerów xHCI naraz (laptop ma ich co najmniej dwa),
  przejęcie od firmware'u, huby kaskadowo, wkładanie i wyjmowanie w trakcie
  pracy. Klawiatury i myszy w prostym protokole („boot”).
- **Sieć przez USB:** RNDIS, ECM i NCM. Wymuszenie sposobu: `usb net …`.
- **Pendrive:** druga partycja obrazu to zwykły system plików KFS. Wyjęty
  i włożony z powrotem wraca do pracy sam. Kopia w pamięci zostaje na
  wypadek, gdyby kontroler USB nie ruszył.

Próba generalna w emulatorze (ostatni scenariusz USB w `tools/check.sh`):
UEFI, ekran 3840×2160, wyłączony stary zegar, stary kontroler przerwań
i PS/2, pliki na pendrivie, sieć z udawanego telefonu, restart i rozmowa
w oknie czatu przez TLS z serwerem testowym.

## Czego się spodziewać przy kroku 5

Rzeczy, których emulator nie pokaże, a laptop może:

- **Secure Boot** trzeba wyłączyć — program startowy nie jest podpisany.
- **Klawiatura wbudowana** zadziała, jeśli laptop udostępnia ją jak PS/2
  (w laptopach ASUS zwykle tak). Jeśli nie, potrzebna jest klawiatura USB.
- **Ochrona DMA** (VT-d): jeśli firmware zostawia ją włączoną, kontrolery
  USB nie dosięgną pamięci i nie wystartują. System tego jeszcze nie
  obsługuje; w ustawieniach UEFI da się ją zwykle wyłączyć.
- **Obudowane kontrolery Thunderbolt** mogą wymagać innego gniazda USB.
- **Prawdziwe telefony i pendrive'y** miewają własne dziwactwa; udawany
  telefon zna tylko te opisane w dokumentacji.
- **Drugi ekran** pozostanie nieobsłużony.

Trzeba liczyć się z kilkoma rundami „próba — zdjęcie ekranu — poprawka”.
