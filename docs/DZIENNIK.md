# KairOS — dziennik prac

## 2026-11-09 — wersja 0.1 „Frania”

### Zrobione

- Założony projekt, spisane założenia (`ZALOZENIA.md`).
- Bootloader, etap 1 (512 B): odczyt LBA, kontrola sygnatury etapu 2,
  tablica partycji i zapas na blok BPB dla wybrednych BIOS-ów.
- Bootloader, etap 2: linia A20 (trzy metody ze sprawdzeniem), mapa pamięci
  E820, wczytanie jądra pod 1 MB w trybie „unreal”, kopia czcionki 8x16
  z ROM-u karty graficznej, wybór trybu VBE (1024x768 → 800x600 → 640x480,
  32 lub 24 bity; Shift = tryb tekstowy), przejście do trybu chronionego.
- Jądro (Rust, cel własny `i586-kairos`, bez SSE): własne GDT i IDT,
  48 wektorów przerwań, przeniesiony PIC, wyjątki z ekranem awarii,
  zegar PIT 100 Hz, klawiatura PS/2 z polskimi znakami, konsola na buforze
  ramki z pamięcią komórek, polskie litery dorabiane z liter bazowych,
  pasek stanu, port szeregowy, CPUID, zegar CMOS, przydział ramek, sterta,
  powłoka z historią poleceń.
- Narzędzia: `build.py`, `test.py` (sterowanie przez port szeregowy
  i klawiaturę, zrzuty ekranu), `regresja.sh`.

### Sprawdzone w QEMU 8.2

Pentium 8 MB · Pentium II 32 MB · Pentium III 64 MB · Athlon 128 MB ·
procesor 64-bitowy 512 MB i 6 GB · start z emulowanego pendrive'a USB ·
klawiatura PS/2 z polskimi znakami · tryb tekstowy · restart ·
ekran wyjątku i paniki. Autotest jądra: 6/6 na każdej konfiguracji.

Na prawdziwym sprzęcie jeszcze nieuruchamiany.

### Błędy znalezione i poprawione po drodze

1. Asembler wbudowany w kompilator zamieniał `push ds` na wersję 16-bitową,
   przez co ramka przerwania była przesunięta i zegar stawał po pierwszym
   tyknięciu. Rejestry segmentowe idą teraz przez EAX.
2. Pozycje składowych koloru w bloku VBE czytane o jeden bajt za daleko
   (cały obraz był zielony).

### Rozmiary

Jądro 43 KB (kod i dane) + 1,2 MB pamięci roboczej (w tym sterta 1 MB).
Obraz dysku 8 MB, z czego zajęte ok. 76 KB.

### Następne kroki (0.2)

1. Stronicowanie i osobne przestrzenie adresowe.
2. Wątki jądra i planista z wywłaszczaniem.
3. Przestrzeń użytkownika (pierścień 3) i pierwsze wywołania systemowe.
4. Równolegle: zapasowe metody wykrywania pamięci (E801) i odczyt CHS dla
   bardzo starych BIOS-ów — do decyzji po wyborze maszyny testowej.

## 2026-11-09/10 — wersja 0.2

### Zrobione

- **Język:** cały system przepisany na angielski (polecenia, komunikaty jądra
  i bootloadera, komentarze, nazwy narzędzi). Układ klawiatury przełączany
  poleceniem `keys` (us, de, pl), czcionka rozszerzona o litery
  zachodnio- i środkowoeuropejskie.
- **Pamięć wirtualna:** stronicowanie 4 KB; pamięć fizyczna odwzorowana 1:1
  do 1 GB (strony 4 MB, gdy procesor je obsługuje); strona zerowa
  niezamapowana (łapie puste wskaźniki); bufor ramki przeniesiony do okna
  urządzeń; CR0.WP i CR0.EM ustawione.
- **Wątki:** planista z wywłaszczaniem (kwant 20 ms), osobny stos jądra na
  wątek ze stroną-strażnikiem, usypianie, oczekiwanie na zdarzenia
  (także z limitem czasu), sprzątanie po zakończonych wątkach.
- **Przestrzeń użytkownika:** pierścień 3, osobna przestrzeń adresowa na
  program, TSS, własny format programów (KXP1), własne wywołania systemowe
  (`int 0x4B`: exit, write, sleep, uptime, id, yield) ze sprawdzaniem
  wskaźników. Siedem programów wbudowanych w obraz jądra.
- **Odporność:** błąd programu kończy tylko ten program; podwójny błąd
  obsługiwany osobnym zadaniem sprzętowym z własnym stosem, więc
  przepełnienie stosu jądra daje czytelny ekran zamiast restartu.
- **Pulpit (pierwszy etap):** sterownik myszy PS/2, bufor pozaekranowy,
  menedżer okien w osobnym wątku, przesuwane okna z fokusem i zamykaniem,
  górny pasek z zegarem i uruchamianiem okien. Okna: Terminal (powłoka),
  System Monitor, Frania, About. Przy braku trybu graficznego albo pamięci
  system zostaje w konsoli.
- Port szeregowy i mysz działają na przerwaniach; Ctrl+C przerywa program.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 18 scenariuszy — Pentium 8 MB, Pentium bez stron 4 MB,
Pentium II/III, Athlon, procesor 64-bitowy z 512 MB i 6 GB, start z USB,
tryb tekstowy, klawiatura z akcentami, programy użytkownika, praca w tle
i `kill`, Ctrl+C, restart, trzy rodzaje awarii jądra, obsługa okien myszą.
Autotest jądra: 12/12 na każdej konfiguracji sprzętowej.

Na prawdziwym sprzęcie nadal nieuruchamiany.

### Rozmiary

Jądro 79 KB (w tym 7 programów użytkownika), ok. 6300 wierszy kodu.

### Znane ograniczenia

- Jądro używa najwyżej 1 GB pamięci.
- Aplikacje okienkowe (poza terminalem) są jeszcze częścią jądra; programy
  użytkownika piszą tylko tekst.
- Klawiatura zawsze trafia do powłoki, niezależnie od aktywnego okna.
- Brak ochrony przed wykonaniem danych (wymaga PAE) — do zrobienia przy
  kompilacji 64-bitowej.

### Następne kroki (0.3)

1. Sterownik dysku ATA/IDE i AHCI.
2. Własny system plików, programy ładowane z dysku zamiast z obrazu jądra.
3. Wywołania systemowe do rysowania, żeby aplikacje okienkowe wyszły z jądra.

## 2026-11-10 — wersja 0.3

### Zrobione

- **Obsługa klawiaturą (jak w UEFI):** F1 menu, F2 następne okno, F4 zamknij,
  Alt+strzałki przesuwają okno, strzałki/Enter/Esc w menu. Na dole ekranu
  stały pasek z legendą klawiszy, zmieniający się zależnie od trybu.
- **Wskaźnik z klawiatury:** F12 włącza tryb, w którym strzałki ruszają
  kursorem (z przyspieszeniem, Shift zwalnia), Spacja i Enter to lewy
  przycisk, F prawy. Sterownik klawiatury przekazuje wciśnięcia i puszczenia,
  więc przytrzymana Spacja pozwala przeciągać i rysować.
- **Fokus klawiatury:** klawisze idą do aktywnego okna. Osobne kolejki dla
  pulpitu i dla powłoki; port szeregowy zawsze trafia do powłoki.
- **Pulpit:** menu startowe, pasek zadań z listą okien, cienie okien,
  podświetlanie elementów pod kursorem, wykres obciążenia procesora
  w monitorze systemu.
- **Okna programów użytkownika:** program prosi o okno wywołaniem systemowym,
  jądro przydziela piksele i mapuje je w przestrzeni adresowej programu;
  program rysuje, pisząc do pamięci, i zgłasza zmieniony obszar. Zdarzenia
  (klawisze, mysz) wracają kolejką. Zamknięcie okna kończy program, koniec
  programu zamyka okno, pamięć wraca.
- **Biblioteka `gui` i cztery aplikacje w pierścieniu 3:** kalkulator
  (arytmetyka stałoprzecinkowa, 6 miejsc), Paint, saper (mysz albo
  klawiatura), zegar analogowy.
- Nowe wywołania systemowe: 7 (zegar), 16 (okno), 17 (odśwież), 18
  (zdarzenie), 19 (czcionka).

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 20 scenariuszy, w tym trzy nowe dla pulpitu (menu
i programy z klawiatury, wskaźnik z klawiatury, przeciąganie i zamykanie
myszą). Autotest jądra: 14/14 z pulpitem, 12/12 w trybie tekstowym.

Na prawdziwym sprzęcie nadal nieuruchamiany.

### Rozmiary

Jądro 114 KB (w tym 11 programów użytkownika), ok. 8300 wierszy kodu.

### Znane ograniczenia

- Jedno okno na program, stały rozmiar; brak zmiany rozmiaru i minimalizacji.
- Terminal, monitor, „Frania” i „About” są nadal rysowane przez jądro.
- Brak schowka, brak zaznaczania tekstu w terminalu.
- Przy 8 MB RAM pulpit startuje, ale większe okna programów mogą się nie zmieścić.

### Następne kroki (0.4)

1. Sterownik dysku ATA/IDE i AHCI.
2. Własny system plików, programy ładowane z dysku zamiast z obrazu jądra.
3. Zapamiętywanie ustawień (układ klawiatury) między uruchomieniami.

## 2026-11-10 — wersja 0.4

### Zrobione

- **Sterownik dysku ATA (IDE):** tryb PIO z odpytywaniem, LBA28, oba kanały,
  wykrywanie dysków, zapis z wymuszeniem zrzutu na nośnik.
- **System plików KFS (własny):** bloki 4 KB, drzewo węzłów. Nic nie jest
  nadpisywane w miejscu: zmiana pliku zapisuje nowe bloki, nowe wersje
  katalogów aż do korzenia i na końcu nowy superblok (dwa sloty, zapisywane
  na zmianę, wygrywa ważny o wyższym numerze generacji). Każdy blok danych
  i każdy węzeł ma sumę CRC-32, sprawdzaną przy odczycie. Mapa wolnych
  bloków nie jest zapisywana: powstaje przy montowaniu z przejścia drzewa.
- **Narzędzie budujące** tworzy system plików w obrazie: `/bin` (programy),
  `/home/welcome.txt`, `/etc/keys`. Obraz ma teraz 16 MB, z czego 14 MB to
  system plików.
- **Powłoka:** `ls`, `cat`, `write`, `mkdir`, `rm`, `disk`.
- **Programy z dysku:** `/bin/<nazwa>.kxp` ma pierwszeństwo przed kopią
  wbudowaną w jądro; programy dostają tekst startowy (np. ścieżkę pliku).
- **Wywołania systemowe:** 20 (znak czcionki), 32–36 (odczyt, zapis, lista,
  usuwanie, katalog), 37 (uruchom program), 38 (tekst startowy), 39 (wolne
  miejsce).
- **Notes:** edytor tekstu z zawijaniem wierszy, polskimi literami, myszą
  i zapisem (F5).
- **Files:** menedżer plików; otwiera pliki tekstowe w Notes, uruchamia
  programy, usuwa, tworzy foldery.
- **Paint** zapisuje obrazek na dysk i wczytuje go przy starcie.
- **Układ klawiatury** jest zapamiętywany w `/etc/keys`.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 25 scenariuszy, w tym pliki i katalogi, przetrwanie
restartu przez plik i przez ustawienia, edycja i zapis w Notes, start bez
dysku. Autotest jądra: 16/16. Osobno: po zmianie jednego bitu w danych
pliku w obrazie odczyt zgłasza błąd sumy kontrolnej zamiast zwrócić zepsute
dane.

Odporność na utratę zasilania wynika z konstrukcji (zmiana staje się ważna
jednym zapisem superbloku), ale nie była testowana przerywaniem zapisu.

Na prawdziwym sprzęcie nadal nieuruchamiany.

### Rozmiary

Jądro 158 KB (w tym 13 programów użytkownika), ok. 10 500 wierszy kodu.

### Znane ograniczenia

- Dysk tylko przez klasyczny kontroler IDE. Po starcie z pendrive'a albo
  z dysku SATA w trybie AHCI system plików jest niedostępny; system działa
  wtedy na programach wbudowanych w jądro i niczego nie zapisuje.
- Plik najwyżej ok. 2 MB; pliki czytane i zapisywane w całości.
- Każdy program ma dostęp do wszystkich plików (uprawnienia per aplikacja
  są w założeniach, jeszcze nie w kodzie).
- Brak szyfrowania dysku.

### Następne kroki (0.5)

1. Sterownik karty sieciowej (Intel e1000, Realtek 8139).
2. Ethernet, ARP, IPv4, UDP, DHCP, DNS, TCP.

## 2026-11-10 — wersja 0.4.1 (duże pliki)

### Zrobione

- **KFS2:** węzeł pliku ma poziom. Poziom 0: 507 wskaźników prosto do
  bloków danych (do 2 MB). Poziom 1 i 2: wskaźniki prowadzą przez bloki
  pośrednie po 512 wskaźników (do ok. 1 GB i ok. 500 GB). Poziom rośnie sam,
  gdy plik przestaje się mieścić. Rozmiar pliku jest 64-bitowy.
- **Sumy kontrolne w drzewie:** każdy wskaźnik niesie CRC-32 bloku, na który
  wskazuje, także bloków pośrednich, więc każdy blok jest sprawdzany przez
  swojego rodzica.
- **Odczyt i zapis fragmentami:** `read_at` / `write_at` (wywołania systemowe
  40–42). Zapis fragmentu wymienia tylko dotknięte bloki danych i bloki
  pośrednie nad nimi; reszta pliku jest współdzielona ze starą wersją.
- **Dziury:** nigdy niezapisane fragmenty pliku nie zajmują miejsca i czytają
  się jako zera.
- **Mapy bloków poza stertą jądra** (własne ramki pamięci), więc rozmiar
  dysku nie zależy od sterty. Zwalnianie przez drugą mapę zamiast listy.
- **`disk grow`:** rozciąga system plików na cały dysk jednym zapisem
  superbloku.
- **Dysk:** sektory przenoszone jedną instrukcją (`rep insw`/`rep outsw`).
- Nowe polecenia: `cp`, `sum`, `mkfile`, `disk grow`. Narzędzie budujące:
  `--size`.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 27 scenariuszy. Autotest jądra: 18/18, w tym plik 3 MB
zapisywany w kawałkach nie po kolei, z dziurą i nadpisaniem w środku.
Osobno: plik 300 MB na dysku 600 MB — suma CRC-32 odczytana przez system
(7bd9be2c) zgadza się z sumą wyliczoną niezależnie w Pythonie; po usunięciu
pliku wróciło całe miejsce. Szybkość w emulatorze: ok. 6 MB/s zapis,
7 MB/s odczyt.

Format dysku zmienił się (KFS1 → KFS2): obrazy 0.4 nie są montowane przez
0.4.1.

### Znane ograniczenia

- Każdy zapis fragmentu jest osobnym zatwierdzeniem (z przepisaniem ścieżki
  katalogów i zrzutem na dysk), stąd umiarkowana szybkość zapisu.
- Brak uchwytów plików: każde wywołanie podaje ścieżkę i jest ona
  przechodzona od korzenia.
- Montowanie czyta wszystkie bloki pośrednie; przy setkach gigabajtów danych
  potrwa zauważalnie.
- Sterownik dysku adresuje do 128 GB (LBA28).
- Odtwarzacza filmów nie ma: brakuje dekodera wideo i dźwięku.


## 0.5 — sieć (2026-11-10)

Cel: system ma wyjść do sieci, bo bez tego nie będzie rozmowy z modelem.

### Zrobione

- **PCI:** wyszukiwanie urządzeń na magistrali, polecenie `pci`.
- **Sterowniki kart:** Intel e1000 (rodzina 8254x; rejestry w pamięci,
  pierścienie deskryptorów) i Realtek RTL8139 (porty we/wy, bufor kołowy).
  Przerwanie karty budzi wątek sieciowy; gdyby linia przerwania nie
  działała, wątek i tak sprawdza kartę co 20 ms.
- **Okno urządzeń w pamięci jądra** (0xF400_0000) na rejestry kart leżące
  powyżej pamięci RAM oraz rejestracja procedur przerwań przez sterowniki.
- **Własny stos IPv4:** Ethernet, ARP z tablicą sąsiadów, ICMP (odpowiada
  na ping i sam pinguje), UDP z gniazdami, TCP po stronie klienta.
- **DHCP:** adres, maska, brama i serwer nazw przydzielane po starcie,
  w tle; odnowienie w połowie dzierżawy. Ręcznie: `net static`.
- **DNS:** zamiana nazwy na adres (rekordy A).
- **TCP:** nawiązanie i zamknięcie połączenia, retransmisja po czasie
  (1 s, podwajany do 8 s), szybka retransmisja po trzech powtórzonych
  potwierdzeniach, składanie segmentów, które przyszły nie po kolei,
  okno odbiorcze 32 KB. Do 8 połączeń naraz.
- **HTTP:** `fetch` (GET, na ekran albo do pliku) i `post` (wysłanie pliku).
- `net loss N` — tryb testowy gubiący co N-tą ramkę w obie strony.
- Narzędzia: `tools/webserver.py` i `tools/fakedns.py` udają świat zewnętrzny
  w testach; `tools/test.py --net e1000|rtl8139`.
- Poprawka: `uruchom-w-qemu.bat` z wersji 0.4.1 miał zepsutą linię poleceń
  (przecinek zamiast spacji przed `-m`) i nie uruchamiał emulatora.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 36 scenariuszy (27 dotychczasowych i 9 sieciowych), na
obu kartach: adres z DHCP, ping, plik 3 MB pobrany po HTTP z sumą CRC-32
zgodną z wyliczoną poza systemem, nazwy przez DNS, pobieranie przy 1% strat
ramek, wysyłanie 2 MB przy 3% strat, odmowa połączenia.

Szybkość w emulatorze: pobieranie ok. 4,5 MB/s (razem z zapisem na dysk),
wysyłanie ok. 3 MB/s. Przy 1% strat pobieranie spada do ok. 200 KB/s,
przy 5% do ok. 30 KB/s — dane dochodzą poprawne, ale wolno.

Poza emulatorem sieć nie była sprawdzana: ani na prawdziwej karcie, ani
w połączeniu z prawdziwym Internetem (środowisko budowania nie ma do niego
dostępu z emulatora; serwery testowe stały na tej samej maszynie).

### Znane ograniczenia

- Bez TLS: tylko `http://`. Bez IPv6. Bez Wi-Fi.
- TCP nie ma okna przeciążenia ani selektywnych potwierdzeń; przy stratach
  jest wolny. Nie przyjmuje połączeń przychodzących.
- Pofragmentowane pakiety IP są odrzucane.
- Sterownik e1000 zna 12 numerów urządzeń ze starszej rodziny 8254x; nowsze
  karty Intela (I217, I219, I225) wymagają dopisania.
- Programy użytkownika nie mają jeszcze wywołań sieciowych; z sieci
  korzysta na razie tylko powłoka jądra.
- Odpowiedzi HTTP z kodowaniem `chunked` nie są rozkładane (żądania idą
  jako HTTP/1.0, więc serwery go nie używają).


## 0.6 — szyfrowanie i czat z modelem (2026-11-10)

Cel: rozmowa z modelem z wnętrza systemu. API modeli działa tylko po HTTPS,
więc najpierw kryptografia i TLS, potem czat.

### Zrobione

- **Kryptografia, w całości własna** (`kernel/src/crypto/`): SHA-256,
  SHA-384, SHA-512, HMAC, HKDF; szyfr ChaCha20-Poly1305; uzgadnianie kluczy
  X25519; sprawdzanie podpisów ECDSA (P-256, P-384) i RSA (PKCS #1 v1.5
  i PSS, klucze 2048–4096 bitów). Arytmetyka na dużych liczbach metodą
  Montgomery'ego, wspólna dla krzywych i RSA.
- **Generator liczb losowych:** zbiera dokładne chwile przerwań sprzętowych
  (licznik cykli procesora), RDRAND tam, gdzie jest, oraz ziarno z pliku
  `/etc/seed` przenoszone między uruchomieniami; wyjście to strumień
  ChaCha20, klucz wymieniany po każdym żądaniu.
- **TLS 1.3** (`kernel/src/tls/`): pełny uścisk dłoni, warstwa rekordów,
  wymiana kluczy w trakcie połączenia (KeyUpdate), uporządkowane zamknięcie.
- **Certyfikaty X.509:** własny parser DER; sprawdzanie nazwy hosta (także
  z gwiazdką), dat ważności i łańcucha podpisów aż do zaufanego urzędu;
  nieznane rozszerzenia krytyczne odrzucają certyfikat.
- **Zaufane urzędy na dysku**, nie w jądrze: `/etc/trust/roots.bundle`
  (116 urzędów z listy Mozilli, odświeżane przez `tools/roots.py`) oraz
  dowolne własne pliki `*.der`. Polecenie `trust`.
- **HTTP/1.1 po TLS**, z rozkładaniem odpowiedzi `chunked`; `fetch` i `post`
  przyjmują `https://`.
- **Wywołanie systemowe 48** — całe żądanie HTTP/HTTPS dla programów
  użytkownika; biblioteka: `kairos::net::http` i `kairos::json`.
- **Program `chat`:** okno rozmowy, historia rozmowy wysyłana przy każdym
  pytaniu, formaty API Anthropic i OpenAI, ustawienia w `/etc/chat.conf`,
  zawijanie tekstu, przewijanie, czytelne komunikaty błędów serwera.
- Polecenie `append`; pozycja „Chat” w menu; stan sieci w monitorze systemu.

### Sprawdzone w QEMU 8.2

Autotest jądra: 24/24, w tym kryptografia na opublikowanych wektorach
(SHA-2, HMAC, ChaCha20-Poly1305 z RFC 8439, X25519 z RFC 7748) i na podpisach
wygenerowanych niezależnie biblioteką OpenSSL (ECDSA, RSA).

`tools/check.sh`: 48 scenariuszy. Nowe: serwer bez zaufanego urzędu
odrzucony; 3 MB pobrane po TLS z poprawną sumą CRC-32; 2 MB wysłane; odpowiedź
`chunked`; serwer z kluczem RSA; zła nazwa hosta, przeterminowany certyfikat
i serwer bez TLS odrzucone; nazwa z gwiazdką przyjęta; pobieranie przy 1%
strat ramek; czat w obu formatach API (serwer testowy potwierdza liczbę
i treść otrzymanych wiadomości).

Szybkość w emulatorze: ok. 3,4 MB/s pobierania po TLS; uścisk dłoni
ok. 0,1 s. Na prawdziwym Pentium będzie to wielokrotnie wolniej — nie mierzone.

Serwerem po drugiej stronie był zawsze OpenSSL 3.0 (przez Pythona) na tej
samej maszynie, z certyfikatami własnego, testowego urzędu. **Żadnego
prawdziwego serwera w Internecie ani prawdziwego API modelu ten kod jeszcze
nie widział** — środowisko budowania nie ma wyjścia do Internetu z emulatora.

### Znane ograniczenia

- Jeden zestaw kryptograficzny (TLS 1.3, X25519, ChaCha20-Poly1305).
  Serwer wymagający AES-GCM, innej krzywej albo TLS 1.2 zostanie odrzucony.
- Brak sprawdzania odwołań certyfikatów (OCSP/CRL) i ograniczeń nazw
  (certyfikat z takim ograniczeniem oznaczonym jako krytyczne jest odrzucany).
- TLS działa w jądrze, nie w osobnym procesie: błąd w nim to błąd jądra.
- Klucz API leży w pliku otwartym tekstem; bez uprawnień do plików każdy
  program może go przeczytać.
- Na procesorze bez RDRAND i zaraz po pierwszym uruchomieniu liczby losowe
  opierają się tylko na pomiarach czasu.
- Czat nie pokazuje odpowiedzi na bieżąco (bez strumieniowania), blokuje
  swoje okno na czas czekania i pamięta ok. 48 KB rozmowy.
- Jedno żądanie HTTP na połączenie; odpowiedź dla programu do 1 MB.


## 0.7 — dźwięk i projekt dalszych prac (2026-11-10)

### Zrobione

- **Sterownik Intel HD Audio** (`kernel/src/audio.rs`): uruchomienie
  kontrolera, kolejki poleceń i odpowiedzi, rozpoznanie kodeków, przejście
  po grafie kodeka od każdego gniazda wyjściowego do przetwornika
  i włączenie tej drogi (zasilanie, przełączniki, wzmacniacze), odtwarzanie
  16-bitowego dźwięku stereo 44,1 i 48 kHz z bufora uzupełnianego na zmianę
  połówkami.
- Polecenia: `sound` (karta i wyjścia), `sound nodes` (opis kodeka podany
  przez sam układ — materiał do obsługi nowych modeli), `sound raw`
  (pojedyncze polecenie do kodeka), `volume`, `beep`, `play <plik.wav>`.
- Głośność regulowana programowo, domyślnie 30%.
- `tools/test.py --sound plik.wav` nagrywa to, co zagrała emulowana karta;
  `tools/wavcheck.py` mierzy nagranie (długość, wysokość, poziom).
- Zegar w emulatorze: `uruchom-w-qemu.bat` podaje czas lokalny.
- Dokumenty: `docs/PROJEKT-1.0.md`, `docs/SPRZET-UX582ZW.md`;
  `sprawdz-sprzet.bat`.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 53 scenariusze. Nowe: ton 1 kHz zmierzony w nagraniu
(częstotliwość, długość, pełny poziom), domyślna głośność 30% daje 30% poziomu,
koniec dźwięku nie jest ucinany, drugi model kontrolera i kodeka,
plik WAV pobrany z sieci i odtworzony z dysku ma w nagraniu 2,0 s, 660 Hz
i poziom zgodny z plikiem.

Emulowany kodek ma jedno wyjście i jeden przetwornik. Na prawdziwym kodeku
(kilkanaście–kilkadziesiąt elementów, kilka dróg) sterownik nie był
sprawdzany.

### Znane ograniczenia

- Tylko odtwarzanie; jedno źródło naraz; programy użytkownika nie mają
  jeszcze dostępu do dźwięku.
- Bez wiedzy o konkretnych kodekach: wzmacniacze głośników podłączone poza
  kodekiem (częste w laptopach) nie zostaną włączone.
- Bez przerwań: pozycja odtwarzania sprawdzana co 10 ms.
- Bez wykrywania włożenia słuchawek; grają wszystkie znalezione wyjścia.

### Przegląd sterownika dźwięku (2026-11-10, po pierwszym wydaniu 0.7)

Znalezione i poprawione:

- **Ucinana końcówka dźwięku.** Strumień był zatrzymywany dokładnie w chwili,
  gdy ostatnia próbka opuszczała bufor; to, co było jeszcze w drodze przez
  kartę, przepadało. Ton 340 ms trwał w nagraniu 311 ms, ton 500 ms — 482 ms.
  Teraz po ostatniej próbce odtwarzane jest ok. 85 ms ciszy. Po poprawce
  dziewięć długości od 50 do 2345 ms zgadza się z dokładnością do 1 ms.
- **Wiadomość od kodeka w złej chwili.** Gdy między polecenie a odpowiedź
  wpadła wiadomość wysłana przez kodek z własnej inicjatywy (np. włożenie
  wtyczki), sterownik wysyłał polecenie drugi raz i odpowiedzi rozjeżdżały
  się z pytaniami. Teraz czeka na właściwą odpowiedź, a zaległe wpisy
  odrzuca przed każdym poleceniem. W emulatorze takich wiadomości nie ma,
  więc poprawka jest sprawdzona tylko przez przeczytanie kodu.
- **Czas startu.** Każde oczekiwanie na kartę trwało co najmniej 10 ms; na
  prawdziwym kodeku (kilkaset poleceń) dałoby to kilka sekund. Teraz
  najpierw krótkie aktywne czekanie. Kodek, który przestał odpowiadać, nie
  jest pytany w nieskończoność.
- **Nowsze układy Intela:** przyjmowana jest też karta zgłaszająca się
  z procesorem sygnałowym (klasa 4.1), ustawiana jest klasa ruchu łącza,
  a na czas resetu wyłączane bramkowanie zegara, bez którego kodeki bywają
  niewykrywane. Nie do sprawdzenia w emulatorze.
- **Karta powyżej 4 GB** jest teraz rozpoznawana i zgłaszana wprost, zamiast
  komunikatu „nie znaleziono karty”.
- Dłuższe przerwy po resecie kontrolera i kodeka (były na granicy normy).
- Domyślna głośność obniżona z 50% do 30%.

Sprawdzone dodatkowo: wszystkie trzy emulowane kodeki na obu emulowanych
kontrolerach; brak skoków w nagraniu tonu 2,3 s (ciągłość na granicach
połówek bufora).

Pozostaje nierozwiązane: programu przerwanego w trakcie odtwarzania nic nie
zatrzyma (dziś gra tylko powłoka jądra, której przerwać się nie da; trzeba
to zamknąć, zanim dźwięk dostaną programy użytkownika); pozycja odtwarzania
czytana z rejestru, który na części prawdziwych kontrolerów bywa zawodny;
brak sprawdzenia, czy przetwornik obsługuje żądany format.


## 0.8 — narzędzia do pilnowania danych (2026-11-10)

Cel: dziesięć pierwszych z dwudziestu funkcji z `docs/FUNKCJE-20.md` —
tych, które dało się zbudować na istniejącym systemie plików, kryptografii
i sieci.

### Zrobione

- **Migawki w KFS.** Lista migawek (do 15) w superbloku, z własną sumą
  kontrolną; dyski sprzed tej wersji montują się bez zmian. Trzecia mapa
  bitowa („świeże” bloki, których nie trzyma żadna migawka) rozstrzyga, co
  wolno zwolnić przy zmianie; przy montowaniu drzewa migawek są przechodzone
  przed bieżącym, a wspólne poddrzewa pomijane. Ścieżki `/.snapshots/n/…`
  prowadzą do migawek, tylko do odczytu.
- **Zamrożenie.** Zmiany są zapisywane w wolnych blokach, ale superblok
  nie jest aktualizowany; `thaw` zapisuje go, restart wraca do starego.
- **Przegląd dysku** (`scrub`): czyta każdy blok bieżącego stanu i migawek,
  podaje ścieżki plików z błędną sumą.
- **PBKDF2-HMAC-SHA256** i format zapieczętowanych danych (`crypto/seal.rs`):
  100 000 powtórzeń, sól 16 bajtów, kawałki po 64 KB szyfrowane
  ChaCha20-Poly1305, każdy związany z numerem, nagłówkiem i znacznikiem
  końca. Polecenia `seal`, `unseal`.
- **Sejf** (`vault`): jeden zapieczętowany plik `/etc/vault.sealed`;
  generator haseł bez przesunięcia rozkładu (odrzucanie nadmiarowych
  wartości).
- **Dziennik połączeń** (`net log`) i **wyłącznik sieci** (`net off`).
- **Zatwierdzanie programów:** program wbudowany uruchamiany z dysku tylko,
  gdy jego SHA-256 zgadza się z kopią w jądrze; pozostałe — gdy ich odcisk
  jest w `/etc/approved`. Wywołania systemowe odmawiają programom zapisu
  do `/bin`, `/etc/approved`, `/etc/trust`, `/etc/vault.sealed`, `/etc/seed`.
- `hash`, `dupes`; wprowadzanie hasła bez pokazywania go na ekranie.

### Sprawdzone w QEMU 8.2

`tools/check.sh`: 73 scenariusze (53 dotychczasowe i 20 nowych), m.in.:
stara wersja pliku czytelna z migawki; powrót do migawki przetrwał restart;
miejsce po skasowanym pliku wraca dopiero po usunięciu migawki; zamrożone
zmiany znikają po restarcie, a po `thaw` zostają; dysk po zamrożeniu
i restarcie przechodzi przegląd; uszkodzony bajt w obrazie dysku wskazany
z nazwą pliku; SHA-256 zgodne z wyliczonym poza systemem; plik 1 MB
zapieczętowany, skasowany i otwarty ma tę samą sumę; złe hasło niczego nie
otwiera; program niezatwierdzony i zmieniony po zatwierdzeniu nie rusza.
Autotest jądra: 25/25.

### Znane ograniczenia

- Do 15 migawek; brak migawek samoczynnych.
- Przy migawkach traci się wykrywanie bloku wskazanego dwukrotnie w obrębie
  jednego drzewa (wspólne bloki są wtedy czymś normalnym).
- Zamrożenie tylko na bieżącą sesję.
- Ochrona ścieżek systemowych jest wpisana w jądro na sztywno; właściwe
  uprawnienia przyjdą z kontami użytkowników.
- Zapis do `/bin` przez powłokę jądra nadal jest możliwy (powłoka jest
  częścią jądra i działa bez ograniczeń).
- Zapieczętowanie nie zamazuje oryginału; PBKDF2 na starym procesorze
  potrwa wyraźnie dłużej niż w emulatorze (nie mierzone).


## 0.9 — start przez UEFI (2026-12-28)

Cel: pierwszy krok z `docs/INTERNET.md` — system ma startować na komputerach
bez BIOS-u, takich jak docelowy laptop.

### Zrobione

- **Program startowy UEFI** (`uefi/`, Rust, bez bibliotek; ok. 7 KB):
  struktury firmware'u opisane ręcznie przez ich przesunięcia; odczyt
  `\KAIROS\KERNEL.BIN` i `\KAIROS\SYSTEM.KFS` z partycji FAT; wybór trybu
  obrazu GOP (największy do 1920×1200, inaczej bieżący); mapa pamięci
  przeliczona na format znany jądru; przejęcie komputera
  (ExitBootServices); kopia jądra pod 1 MB; zejście z trybu 64-bitowego
  do 32-bitowego chronionego przez małą trampolinę umieszczoną w osobnej
  stronie poniżej 4 GB; skok do jądra.
- **Rozmiar jądra w pamięci** zapisany na początku pliku jądra (znacznik
  „KEND”): program startowy sprawdza, czy firmware nie trzyma niczego tam,
  gdzie jądro ma stanąć, i odmawia startu z komunikatem, jeśli trzyma.
- **Struktura startowa „KBI2”:** górna połowa adresu obrazu, położenie
  obrazu systemu plików w pamięci, rodzaj firmware'u. Stary program
  startowy (BIOS) i jego krótsza struktura działają bez zmian.
- **Czcionka wbudowana** 8×16 (256 znaków strony kodowej 437) z
  `tools/font.py`; używana, gdy nie ma czcionki BIOS-u.
- **Dysk w pamięci:** sterownik dysku obsługuje obraz pozostawiony przez
  program startowy; KFS montuje go, gdy nie znajdzie prawdziwego dysku.
- Nowy rodzaj obszaru w mapie pamięci: dane programu startowego (nie do
  rozdania, ale mapowane).
- `tools/build.py` buduje `kairos-uefi.img` (tablica partycji z partycją
  EFI, FAT); `tools/test.py --uefi` uruchamia go pod OVMF na płycie q35.
- Przejście na kompilator Rust 1.100 (zmiana nazwy jednego pola w opisie
  celu kompilacji).

### Sprawdzone w QEMU 8.2 z firmware'em OVMF

Start z emulowanego pendrive'a przez kontroler xHCI firmware'u, procesor
64-bitowy: pulpit 1920×1200, autotest jądra 25/25, karta sieciowa i ping,
edycja i zapis w Notes, migawka plików w pamięci, start z 4 GB pamięci.
`tools/check.sh`: 79 scenariuszy (73 dotychczasowe i 6 przez UEFI).

Na prawdziwym komputerze z UEFI obraz nie był uruchamiany.

### Znane ograniczenia

- Pliki w pamięci: po wyłączeniu wszystko wraca do stanu z obrazu.
- Obraz ekranu powyżej 4 GB albo większy niż 1920×1200 nie zostanie
  pokazany; urządzenia z rejestrami powyżej 4 GB są niedostępne.
- Brak trybu tekstowego pod UEFI: bez obrazu z GOP zostaje tylko port
  szeregowy.
- Zegar systemowy nadal na układzie PIT, klawiatura nadal tylko PS/2.
- Program startowy nie jest podpisany: Secure Boot musi być wyłączony.
- Czcionka wbudowana jest zgrubna (rasteryzacja czcionki wektorowej);
  ramki z linii nie zawsze się stykają.


## 0.10 — USB i nowszy sprzęt (2026-12-28)

Cel: kroki 2, 3, 4 i 6 z `docs/INTERNET.md`, czyli wszystko, co da się
przygotować przed pierwszą próbą na laptopie.

### Zrobione

- **Stronicowanie w dwóch formatach** (klasyczny i PAE), jeden kod; okno
  obrazu 64 MB; zapis do pamięci obrazu z łączeniem (PAT).
- **Konsola i pulpit na gęstych ekranach:** powiększenie całkowite; ekran
  powyżej 4 GB pojawia się po włączeniu stronicowania, z tym, co wypisano
  wcześniej.
- **`apic.rs`:** sprawdzenie, czy zegar tyka, i trzy drogi ratunku.
- **Program startowy UEFI:** tryby do 3840×2400, tylko o proporcjach
  prawdziwego ekranu; trampolina w pamięci na kod; wyłączenie CET i PCID
  przed zejściem z trybu 64-bitowego.
- **`usb/`:** xHCI (pierścienie, konteksty, sloty, naprawa po odmowie),
  wyliczanie urządzeń, huby (także z tłumaczeniem prędkości), HID, sieć
  (RNDIS, ECM, NCM), pamięci masowe (SCSI w transporcie „bulk-only”).
- **Sieć:** karta może pojawić się i zniknąć w trakcie pracy.
- **Pliki na pendrivie:** partycja typu 4B; przed zapisem nagłówka systemu
  plików i po nim pendrive dostaje polecenie opróżnienia bufora.
- **Linie przerwań** mogą mieć po kilku właścicieli.
- **`tools/telephone.py`:** udawany telefon (protokół usbredir).

### Błędy znalezione po drodze

- NCM: odczyt dwóch pól parametrów z niewłaściwego miejsca. Autotest na
  własnych danych tego nie widział; wykrył to dopiero udawany telefon.
- Czekanie na wynik transferu w polu struktury trzymanej na wyłączność:
  kompilator słusznie założył, że nikt go nie zmieni. Wyniki są teraz poza
  strukturą, a kontroler jest przekazywany jawnie.
- Jedna wartość początkowa różna od zera przeniosła 40 KB siatki konsoli
  z pamięci zerowanej do pliku jądra.
- Program startowy wybierał w OVMF tryb 2048×2048 jako „największy”.
- Na 486 sprawdzanie zegara kończyło się za wcześnie (fałszywy alarm).

### Znane ograniczenia

- Nic z tego nie działało jeszcze na prawdziwym sprzęcie.
- Bez przerwań MSI: gdy firmware nie poda linii przerwania, USB jest
  odpytywane co 10 ms.
- HID tylko w prostym protokole; myszy i tablety, które go nie mają, nie
  zadziałają. Kółko myszy jest pomijane.
- Jedna karta sieciowa naraz.
- Ochrona DMA (VT-d) włączona przez firmware nie jest obsługiwana.


## 0.11 — okna, terminal, czat (2026-12-28)

Pierwsza wersja po uwagach z używania systemu, nie z planu.

### Pierwsze spotkania z prawdziwym Internetem

Z emulatora na Windowsie: `https://example.org/` (HTTP 200)
i `https://api.anthropic.com/` (HTTP 404, czyli szyfrowane połączenie
działa), a po wydaniu 0.11 także pierwsza rozmowa z prawdziwym modelem
(`claude-opus-5-6`) w oknie czatu.

### Zrobione

- **Terminal:** historia wierszy z suwakiem, kółkiem i Page Up; długi wiersz
  przechodzi do następnego rzędu, także przy pisaniu; po zmianie szerokości
  okna wszystko, z historią, układa się od nowa. Wiersz poleceń do 1000
  znaków (klucz API nie mieścił się w starym limicie).
- **Okna:** zmiana rozmiaru myszą, F11, przycisk i podwójne kliknięcie na
  cały pulpit. Programy zgłaszają, że umieją zmienić rozmiar (wywołania 21
  i 22); pozostałe są powiększane w całości.
- **Mysz:** kółko (PS/2 i USB).
- **Czat:** ustawienia w oknie, zapamiętywane; suwak.
- **Emulator:** obraz 1920×1080 przy co najmniej 120 MB pamięci, polecenie
  `screen`; własny, trwały dysk użytkownika i aktualizacja systemu w miejscu
  (kopie programów w `/bin` jądro odświeża samo, gdy zmieni się wersja);
  `wklej-do-kairosa.bat`.

### Znane ograniczenia

- Wiersze terminala łamią się na znaku, nie na słowie (czat łamie na
  słowach).
- Kółko myszy USB zakłada, że czwarty bajt raportu to kółko; prosty protokół
  tego nie gwarantuje.
- Bez pamięci na historię (poniżej ok. 3 MB wolnej) terminal ma stały
  rozmiar.


## 0.12 — czcionka i zapisywane rozmowy (2026-12-28)

### Zrobione

- **Czcionka:** znaki typograficzne i matematyczne, ramki, litery czeskie,
  słowackie, rumuńskie, węgierskie, skandynawskie; 54 własne emoji
  o szerokości dwóch znaków, w kolorze (`tools/font_extra.py`). Znaki, które
  tylko zmieniają sąsiadów (odcień skóry, warianty), nie zajmują miejsca.
  Nieznany znak to pusta ramka, a nie znak zapytania.
- **Polskie litery** pod Altem włączone domyślnie; działa też lewy Alt.
- **Czat:** rozmowy w `/home/chats`, lista (F5), nowa rozmowa (F6). Plik
  jest dopisywany, więc zawiera całość także wtedy, gdy najstarsze
  wiadomości wypadły już z pamięci programu.

### Błędy znalezione po drodze

- Windows zamienia prawy Alt na Ctrl i Alt naraz, więc „ć” było odbierane
  jako Ctrl+C.

### Znane ograniczenia

- Pismo chińskie, arabskie, cyrylica i reszta emoji: pusta ramka.
- Formatowanie Markdown (`**`, `#`) czat pokazuje tak, jak przyszło.
- Rozmowy nie są szyfrowane.
