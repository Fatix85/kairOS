# Dwadzieścia funkcji, które KairOS ma mieć wbudowane

Stan na 2026-11-10, wersja 0.8. Lista funkcji, których w popularnych
systemach albo nie ma w standardzie, albo są w droższych wydaniach, albo
wymagają dokupienia osobnego programu. Dziesięć pierwszych jest napisanych
i sprawdzonych w emulatorze; dziesięć kolejnych to projekt.

Kolumna „gdzie indziej” jest ogólną orientacją, nie porównaniem cenników.

## Zrobione w wersji 0.8

| Nr | Funkcja | Jak się jej używa | Gdzie indziej |
|---|---|---|---|
| 1 | **Migawki całego dysku.** Zatrzymanie stanu wszystkich plików w ułamku sekundy i bez kopiowania; powrót do niego jednym poleceniem. Przed powrotem bieżący stan też jest zatrzymywany, więc powrót da się cofnąć. | `snapshot`, `snapshot list`, `snapshot restore 1`, `snapshot drop 1` | w systemach plików dla serwerów; w domowych zwykle osobny program do kopii |
| 2 | **Stare wersje plików pod ręką.** Każda migawka jest zwykłym katalogiem tylko do odczytu: starą wersję pliku można obejrzeć albo skopiować. | `cat /.snapshots/1/home/list.txt` | zależnie od systemu; zwykle wymaga włączenia i drugiego dysku |
| 3 | **Zamrożenie.** Od tej chwili nic, co zostanie zapisane, nie przetrwa restartu — do wypróbowania nieznanego programu albo oddania komputera komuś na chwilę. `thaw` zatrzymuje zmiany, restart je kasuje. | `freeze`, `thaw` | osobne płatne programy |
| 4 | **Suma kontrolna każdego bloku i przegląd dysku.** System sam wykrywa, że dane na dysku się zepsuły, i mówi, który plik. | `scrub` | systemy plików dla serwerów |
| 5 | **Szyfrowanie pliku hasłem.** Nowoczesny szyfr z kontrolą nienaruszalności; hasło celowo kosztowne do zgadywania. | `seal plik`, `unseal plik.sealed` | zwykle osobny program albo droższe wydanie systemu |
| 6 | **Sejf na hasła z generatorem.** Jeden zaszyfrowany plik, jedno hasło główne; generator mocnych haseł bez znaków łatwych do pomylenia. | `vault`, `vault new poczta`, `vault add bank`, `vault show bank` | menedżery haseł, często w abonamencie |
| 7 | **Dziennik połączeń.** Każde żądanie wysłane do sieci jest zapisane: kiedy, przez kogo, dokąd, ile danych, z jakim wynikiem. | `net log` | osobne zapory sieciowe |
| 8 | **Wyłącznik sieci.** Jedno polecenie i nic nie wychodzi ani nie wchodzi, niezależnie od programów. | `net off`, `net on` | tryb samolotowy wyłącza radio, ale nie kabel |
| 9 | **Tylko zatwierdzone programy.** Program spoza systemu ruszy dopiero po zatwierdzeniu i tylko dopóki jego zawartość się nie zmieni. Podmieniony program systemowy nie ruszy — uruchamiana jest kopia wbudowana w jądro. Programy nie mogą zmieniać `/bin`, listy zatwierdzonych ani zaufanych urzędów. | `approve plik` | wydania dla firm |
| 10 | **Odciski i duplikaty.** Odcisk SHA-256 dowolnego pliku; wyszukanie plików o identycznej zawartości z podaniem, ile miejsca zajmują kopie. | `hash plik`, `dupes [katalog]` | odcisk: polecenie dla wtajemniczonych; duplikaty: osobne programy |

### Co trzeba o nich wiedzieć

- Migawek może być najwyżej 15. Migawka trzyma miejsce po skasowanych
  i zmienionych plikach, dopóki się jej nie usunie.
- Migawka nie jest kopią zapasową: leży na tym samym dysku. Chroni przed
  pomyłką i złym programem, nie przed awarią dysku.
- Zamrożenie trwa do restartu albo `thaw`; trybu „zamrożony na stałe”
  jeszcze nie ma (pozycja 15).
- Po `seal` oryginał zostaje na dysku, a po jego skasowaniu stare bloki
  nie są zamazywane (pozycja 19).
- Hasła do sejfu i do zapieczętowanych plików nie da się odzyskać.
- Dziennik połączeń obejmuje wszystko, co przechodzi przez klienta HTTP
  systemu (czyli dziś wszystko, co robią programy), trzyma 64 ostatnie
  wpisy i znika po restarcie. Ping i zapytania o nazwy nie są w nim.
- Zatwierdzanie programów pilnuje, *co* się uruchamia. Tego, co
  zatwierdzony program robi z Twoimi plikami, jeszcze nic nie ogranicza —
  to pozycja 11.
- Wszystko sprawdzone w emulatorze; szyfrowanie na wektorach testowych
  i w pełnym obiegu (plik zapieczętowany, otwarty, suma zgodna).

## Zaprojektowane, do napisania

| Nr | Funkcja | Na czym się oprze | Uwagi |
|---|---|---|---|
| 11 | **Pozwolenia programów:** sieć, pliki poza własnym katalogiem, dźwięk — każde z osobna, z pytaniem przy pierwszym użyciu. Program bez zgody na sieć nie wyśle niczego. | pozycje 7 i 9, wywołania systemowe | wymaga kont użytkowników (0.10) |
| 12 | **Szyfrowanie katalogu domowego i całego dysku** kluczem z hasła logowania. | szyfr z pozycji 5, na poziomie bloków KFS | razem z logowaniem |
| 13 | **Migawki samoczynne i oś czasu pliku:** co godzinę i przed każdą instalacją; w menedżerze plików suwak „pokaż ten katalog z wczoraj”. | pozycje 1 i 2 | wymaga zniesienia limitu 15 migawek |
| 14 | **Model z narzędziami:** asystent, który za zgodą czyta i zapisuje pliki, uruchamia programy i pisze nowe — zawsze po uprzedniej migawce, więc każde jego działanie da się cofnąć. | czat (0.6), pozycje 1, 9, 11 | cel całego projektu |
| 15 | **Tryb gościa / kiosk:** zamrożenie na stałe, zdejmowane hasłem administratora. | pozycja 3 | drobna rozbudowa |
| 16 | **Kopia zapasowa różnicowa:** wysyłanie na drugi dysk albo serwer tylko tego, co zmieniło się między dwiema migawkami, zaszyfrowane po stronie wysyłającego. | pozycje 1 i 5, sieć | serwer nie musi być zaufany |
| 17 | **Kody jednorazowe do logowania dwuetapowego** przechowywane w sejfie. | pozycja 6 | wymaga SHA-1 i czasu UTC (strefy czasowe) |
| 18 | **Wbudowany VPN (WireGuard).** | X25519 i ChaCha20-Poly1305 już są w jądrze; brakuje jednej funkcji skrótu i gniazd UDP dla tunelu | |
| 19 | **Kasowanie nie do odzyskania:** każdy plik szyfrowany własnym kluczem, skasowanie pliku to zniszczenie klucza. | pozycja 12 | jedyny uczciwy sposób na dyskach SSD |
| 20 | **System w kieszeni:** cały KairOS z danymi na zaszyfrowanym pendrivie, startujący na dowolnym komputerze i niezostawiający na nim śladu. | start z USB (0.9), pozycje 3 i 12 | |

## Przesunięcie numerów wersji

Wersja 0.8 miała być startem przez UEFI; dostała numer narzędzi opisanych
wyżej, a dalsze etapy przesuwają się o jeden: 0.9 — UEFI i jądro
64-bitowe, 0.10 — USB, 0.11 — użytkownicy i logowanie, i tak dalej
(`docs/PROJEKT-1.0.md`).
