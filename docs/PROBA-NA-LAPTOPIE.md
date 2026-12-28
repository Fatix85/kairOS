# Pierwsza próba na laptopie

Dla komputera z UEFI, np. ASUS Zenbook Pro Duo (UX582ZW). System nie był
dotąd uruchamiany na żadnym prawdziwym komputerze, więc każdy wynik jest
cenny — także czarny ekran.

## Co jest potrzebne

- pendrive (dowolny, od 128 MB; **zostanie w całości nadpisany**),
- telefon z Androidem i kabel USB do przesyłu danych — jako Internet.
  iPhone nie zadziała: używa własnego protokołu, którego KairOS nie zna.
  Zamiast telefonu może być przejściówka Ethernet na USB,
- drugi telefon albo aparat do zdjęć ekranu.

## Co system robi z dyskiem laptopa

Nic. Nie ma sterownika dysków NVMe, więc wewnętrznego dysku nie widzi.
Pisze wyłącznie na partycji typu KairOS na pendrivie; innych pendrive'ów
i dysków USB nie zmienia (sprawdzane w `tools/check.sh`).

## Przygotowanie

1. Wgraj `obrazy/kairos-0.11-frania-uefi.img` na pendrive programem
   balenaEtcher albo Rufus (tryb „obraz DD”).
2. W ustawieniach UEFI laptopa (F2 przy starcie) wyłącz **Secure Boot**.
   Jeśli dysk Windowsa jest szyfrowany BitLockerem, najpierw zapisz jego
   klucz odzyskiwania: po tej zmianie Windows może o niego zapytać.
3. Włóż pendrive, włącz laptopa i wybierz pendrive z menu startowego
   (w laptopach ASUS zwykle Esc przy starcie).

## Co powinno być widać

1. Kilka wierszy programu startowego: rozmiar jądra, plików i ekranu,
   na końcu `Starting the kernel.`
2. Lista `[ ok ]` kolejnych części systemu.
3. Pulpit z oknem terminala.

Potem w terminalu, po kolei:

| Polecenie | Co mówi |
|---|---|
| `system` | procesor, ekran, który zegar działa |
| `usb` | kontrolery i urządzenia USB |
| `pci` | wszystkie urządzenia na płycie |
| `disk` | gdzie są pliki: ma być `on a USB stick` |
| `test` | autotest; ma być `Result: 27/27` |

## Internet i czat

1. Podłącz telefon kablem i włącz w nim udostępnianie Internetu przez USB
   (Ustawienia → Sieć → Hotspot i tethering → Tethering przez USB).
2. Po kilku sekundach `net` powinno pokazać adres, a
   `fetch https://example.org/` — pobrać stronę.
3. Klucz API i czat: patrz README, rozdział „Czat z modelem”. Klucz zostaje
   na pendrivie, otwartym tekstem — kto ma pendrive, ten ma klucz. Dobrze
   założyć na tę próbę osobny klucz z niskim limitem.

Gdy telefon jest na liście `usb`, a sieci nie ma: `usb net rndis`,
`usb net ncm` lub `usb net ecm` zmienia sposób rozmowy z nim.

## Gdy coś nie działa

| Objaw | Co to najpewniej znaczy |
|---|---|
| Laptop nie pokazuje pendrive'a w menu | Secure Boot dalej włączony albo pendrive wgrany nie jako obraz dysku |
| `KairOS cannot start: …` | program startowy sam mówi, czego brakuje |
| Zostaje na `Starting the kernel.` albo czarny ekran | jądro nie ruszyło albo nie ma obrazu |
| Lista `[ ok ]` staje w miejscu | ostatni wiersz mówi, która część zawiodła |
| Pulpit jest, klawiatura milczy | wbudowana klawiatura nie jest widoczna jak PS/2; podłącz klawiaturę USB |
| `Clock: nothing ticks` | żaden zegar nie działa |
| Czerwony ekran | awaria jądra; liczby na nim wskazują miejsce |

Najbardziej przydatne jest zdjęcie całego ekranu w chwili, gdy system stoi.
Wyłączenie: przytrzymany przycisk zasilania.
