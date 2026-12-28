# KairOS

Własny system operacyjny na komputery PC (x86), pisany od zera: własny
bootloader, własne jądro, żadnego kodu z Linuksa, BSD ani Windowsa.

Bieżąca wersja: **0.12 „Frania”** (2026-12-28).

**Natywna obsługa Claude'a:** okno czatu jest częścią systemu i łączy się
z API Anthropic bezpośrednio, przez własny TLS 1.3 i własny stos TCP/IP — bez
przeglądarki, bez pośrednika i bez cudzych bibliotek.

Autor: **Mateusz Fatek**. Licencja: MIT (plik `LICENSE`).

Sam system jest w całości po angielsku — polecenia, komunikaty i komentarze
w kodzie. Po polsku jest tylko ta dokumentacja.

> **In English.** KairOS has **native Claude support**: a built-in chat window
> talks to the Anthropic API directly, over the system's own TLS 1.3 and TCP/IP,
> with no browser, proxy or third-party library in between. KairOS is a hobby operating system for x86 PCs written from
> scratch by Mateusz Fatek: its own boot loader, a Rust kernel with
> preemptive multitasking and protected user programs, a windowed desktop,
> a TCP/IP stack, TLS 1.3 with its own cryptography, an Intel HD Audio driver
> and a chat window for language models over their web APIs. It has its own
> file system, KFS: copy-on-write, a checksum on every block, instant
> snapshots. No code from Linux, BSD or Windows, and no third-party
> libraries. Low-level by design: Rust without the standard library plus
> a little assembly, talking to the hardware directly. Small: about 23,000
> lines; the kernel with its fourteen built-in programs is about 485 KB and
> runs in 8 MB of memory. Nothing runs in the background, nothing is sent
> anywhere unasked. Everything inside the system is in English; the
> documentation below is in Polish. So far it has been run only in the QEMU
> emulator (with BIOS and with UEFI firmware), never on real hardware.
> A ready-to-boot disk image is in
> `obrazy/`; `docs/demo-0.7.mp4` is a short walkthrough.

![Rozmowa z Claude'em w oknie czatu KairOS-a](docs/chat-claude.png)

*Pierwsza rozmowa z Claude'em z wnętrza KairOS-a, 28 grudnia 2026 (wersja
0.11, w emulatorze). Znaki zapytania w miejscu emoji zniknęły w wersji 0.12.*

![Pulpit KairOS](docs/screen-apps.png)

## Czym KairOS jest

To kompletny, mały system operacyjny napisany od pierwszego bajtu sektora
startowego: nie dystrybucja Linuksa, nie nakładka na cudzy system i nie klon
żadnego z istniejących.

- **Wszystko własne.** Bootloader, jądro, sterowniki, system plików, stos
  sieciowy, TLS, kryptografia, pulpit i programy powstały w tym projekcie.
  Jedyne zapożyczenie to lista publicznych urzędów certyfikacji (`NOTICE.md`).
- **Własny system plików, KFS.** Niczego nie nadpisuje w miejscu
  (copy-on-write), każdy blok ma sumę kontrolną, a migawka całego dysku
  powstaje w ułamku sekundy i nic nie kosztuje. Nie jest zgodny z FAT, NTFS
  ani ext — i nie próbuje być.
- **Własne formaty.** Protokół startu, format programów (KXP) i wywołania
  systemowe są zaprojektowane dla tego systemu, nie odziedziczone.
- **Niskopoziomowy.** Rust bez biblioteki standardowej plus niezbędne
  minimum asemblera; jądro rozmawia ze sprzętem bezpośrednio, bez warstw
  pośrednich i bez cudzych bibliotek.
- **Bez balastu.** Nie ma usług w tle, telemetrii, sklepu, kont w chmurze,
  reklam ani aktualizacji, o które nikt nie prosił. Po starcie działa to,
  co widać w poleceniu `threads` — kilka wątków. Do sieci system nie wysyła
  niczego sam z siebie, a każde żądanie programu trafia do dziennika (`net log`).
- **Mały.** Około 23 tysięcy wierszy kodu. Jądro razem z czternastoma
  wbudowanymi programami to ok. 485 KB; cały obraz dysku ma 16 MB, z czego
  większość jest pusta. Wystarcza mu procesor klasy Pentium i 8 MB pamięci.
- **Prywatny z założenia.** Sumy kontrolne danych, szyfrowanie plików,
  sejf na hasła, wyłącznik sieci i uruchamianie tylko zatwierdzonych
  programów są częścią systemu, a nie dodatkami (`docs/FUNKCJE-20.md`).

Czym nie jest: systemem do codziennej pracy. Działa dotąd wyłącznie
w emulatorze QEMU, nie uruchomi programów z Windowsa ani Linuksa, nie ma
przeglądarki ani Wi-Fi. Jego szybkości na prawdziwym sprzęcie nikt jeszcze
nie mierzył. Pełna lista braków: „Znane ograniczenia” niżej.

## Co potrafi wersja 0.12

- startuje z dysku lub pendrive'a przez własny dwuetapowy bootloader (BIOS)
  albo przez własny program startowy UEFI (nowsze komputery),
- chroni pamięć: stronicowanie, osobna przestrzeń adresowa dla każdego programu,
- wykonuje wiele wątków naraz, z wywłaszczaniem co 20 ms,
- uruchamia programy użytkownika w pierścieniu 3; błąd programu kończy tylko
  ten program, system działa dalej,
- ma pulpit obsługiwany myszą, samą klawiaturą albo jednym i drugim:
  menu, pasek zadań, przesuwane okna, legenda klawiszy na dole ekranu,
- ma własny system plików na dysku: pliki przetrwają restart, a każdy odczyt
  jest sprawdzany sumą kontrolną,
- ma sieć: własny stos TCP/IP, adres z DHCP, nazwy przez DNS, pobieranie
  i wysyłanie plików po HTTP (karty Intel e1000 i Realtek RTL8139,
  przejściówki USB i telefony udostępniające Internet po kablu),
- obsługuje USB (xHCI): klawiatury, myszy, huby, pendrive'y i sieć,
  z podłączaniem w trakcie pracy,
- wyświetla obraz do 3840×2400 i powiększa go na gęstych ekranach,
- ma połączenia szyfrowane: własny TLS 1.3 z własną kryptografią i ze
  sprawdzaniem certyfikatu serwera (`https://`),
- pilnuje danych: migawki całego dysku, zamrożenie sesji, przegląd dysku,
  szyfrowanie plików hasłem, sejf na hasła, dziennik połączeń sieciowych,
  uruchamianie tylko zatwierdzonych programów (`docs/FUNKCJE-20.md`),
- ma dźwięk: sterownik Intel HD Audio, odtwarzanie plików WAV,
- ma natywną obsługę Claude'a: wbudowane okno czatu, które rozmawia z API
  Anthropic (albo z dowolnym serwerem w formacie OpenAI),
- ma aplikacje okienkowe działające poza jądrem: edytor tekstu, menedżer
  plików, kalkulator, Paint, saper, zegar,
- ma terminal z powłoką (`help` pokazuje polecenia) i monitor systemu,
- przy awarii jądra pokazuje czytelny ekran, także po przepełnieniu stosu.

Jądro razem z programami to ok. 485 KB. Wymagania: procesor klasy Pentium
lub nowszy, 8 MB RAM (wygodnie od 32 MB).

## Uruchamianie

Gotowe obrazy leżą w folderze `obrazy/`:

| Plik | Do czego |
|---|---|
| `kairos-0.12-frania.img` | obraz podstawowy (pulpit) |
| `kairos-0.12-frania-text.img` | wariant awaryjny, zawsze tryb tekstowy 80x25 |
| `kairos-0.12-frania-uefi.img` | dla komputerów z samym UEFI (bez trybu Legacy); pliki na drugiej partycji pendrive'a |

### W emulatorze (bez ryzyka, na zwykłym Windowsie)

1. Zainstaluj QEMU: <https://www.qemu.org/download/#windows>.
2. Uruchom `uruchom-w-qemu.bat` z głównego folderu projektu.
3. Kliknij w okno emulatora, żeby przejął mysz (Ctrl+Alt+G ją zwalnia).

Przy pierwszym uruchomieniu powstaje `obrazy\moj-kairos.img` — Twój własny
dysk. Pliki i ustawienia (także klucz API) zostają na nim na stałe; nowa
wersja systemu wymienia tylko sam system. Żeby zacząć od zera, skasuj ten
plik. Git go pomija; nikomu go nie dawaj, jeśli jest na nim klucz.

- Okno emulatora można rozciągać; Ctrl+Alt+F włącza pełny ekran.
- Obraz ma 1920×1080. Inny rozmiar: `screen 2560x1440` i `reboot`.
- `wklej-do-kairosa.bat` wpisuje schowek Windowsa do aktywnego okna
  KairOS-a.

### Na prawdziwym komputerze

1. Wgraj `kairos-0.12-frania.img` na pendrive programem Rufus (tryb „obraz DD”)
   albo balenaEtcher. **Pendrive zostanie w całości nadpisany.**
2. W ustawieniach BIOS-u komputera testowego włącz start z USB w trybie
   Legacy/CSM (nie czysty UEFI) oraz „USB Legacy Support” dla klawiatury i myszy.
3. Uruchom komputer z pendrive'a.

Komputer bez trybu Legacy (większość od ok. 2020 r.): wgraj tak samo
`kairos-0.12-frania-uefi.img`, w ustawieniach UEFI wyłącz Secure Boot
i uruchom z pendrive'a. Dokładna instrukcja, z tabelą „co widać — co to
znaczy”: `docs/PROBA-NA-LAPTOPIE.md`.

Przytrzymanie klawisza Shift podczas startu wymusza tryb tekstowy —
przydatne, gdy ekran po starcie zostaje czarny.

KairOS zapisuje wyłącznie we własnym systemie plików, i tylko wtedy, gdy
znajdzie go na dysku IDE albo na pendrivie (kontroler xHCI). Innych dysków
nie dotyka. Gdy pendrive'a nie dosięga, pracuje na kopii plików w pamięci
(start przez UEFI) albo z samymi programami wbudowanymi (start przez BIOS).

## Obsługa pulpitu

| Klawisz | Co robi |
|---|---|
| F1 | menu (strzałki wybierają, Enter otwiera, Esc zamyka) |
| F2 | następne okno |
| F4 | zamknij okno (razem z programem) |
| F11 | okno na cały pulpit i z powrotem |
| Alt + strzałki | przesuń okno |
| Page Up, Page Down, Home | przewijanie terminala i czatu |
| F12 | wskaźnik z klawiatury: strzałki ruszają kursorem (Shift zwalnia), Spacja = lewy przycisk, F = prawy; przytrzymana Spacja przeciąga |

Myszą: rozmiar okna zmienia się, ciągnąc jego prawą lub dolną krawędź
(terminal, Chat, Notes); podwójne kliknięcie paska tytułu albo przycisk obok
krzyżyka powiększa okno na cały pulpit (programy o stałym rozmiarze są wtedy
powiększane w całości). Kółko i suwak przewijają. Okna otwiera się z menu „KairOS”, przełącza na pasku u góry, przesuwa
za pasek tytułu, zamyka krzyżykiem. Klawisze trafiają do aktywnego okna.
Legenda klawiszy jest zawsze widoczna na dole ekranu.

| Program | Mysz | Klawiatura |
|---|---|---|
| Notes | kliknięcie ustawia kursor | pisanie, strzałki, F5 zapisuje |
| Files | kliknięcie wybiera, drugie otwiera | strzałki, Enter, Backspace (w górę), `d` usuwa, `n` nowy folder |
| Calculator | przyciski | cyfry, `+ - * /`, Enter, Backspace, Esc |
| Paint | rysowanie z wciśniętym przyciskiem, przycisk Save | `1`–`8` kolor, `[` `]` pędzel, `c` czyści, `s` zapisuje |
| Mines | lewy odkrywa, prawy stawia flagę | strzałki, Spacja, `f`, `n` nowa gra |
| Clock | — | — |

## Polecenia terminala

| Polecenie | Co robi |
|---|---|
| `help` | lista poleceń |
| `system`, `memory`, `threads` | stan systemu |
| `ls`, `cat`, `write`, `mkdir`, `rm`, `cp` | pliki |
| `disk`, `disk grow` | rozmiar i wolne miejsce; rozciągnięcie systemu plików na cały dysk |
| `mkfile <plik> <MB>`, `sum <plik>` | plik testowy o zadanym rozmiarze; rozmiar i suma CRC-32 pliku |
| `programs` | lista programów (wbudowane i z dysku) |
| `notes /home/plik.txt` | edytor z podanym plikiem |
| `hello`, `counter` | zwykłe programy tekstowe |
| `files`, `calc`, `paint`, `mines`, `clock` | programy okienkowe (także z menu) |
| `bg counter` | program w tle |
| `spin`, potem Ctrl+C | program, który sam nie odda procesora |
| `poke`, `peek`, `priv`, `deep` | programy atakujące system — każdy zostaje zatrzymany |
| `snapshot`, `snapshot list`, `snapshot restore n`, `snapshot drop n` | migawka wszystkich plików; lista; powrót; usunięcie. Stare wersje: `/.snapshots/n/…` |
| `freeze`, `thaw` | nic nie zostaje po restarcie, dopóki nie odmrozisz |
| `scrub` | sprawdzenie każdego bloku dysku z jego sumą kontrolną |
| `hash <plik>`, `dupes [katalog]` | odcisk SHA-256; pliki o identycznej zawartości |
| `seal <plik>`, `unseal <plik>.sealed` | zaszyfrowanie pliku hasłem; odszyfrowanie |
| `vault`, `vault add/new/show/remove <nazwa>` | sejf na hasła i klucze |
| `approve <program>` | zgoda na uruchamianie programu spoza systemu |
| `net log`, `net off`, `net on` | co wyszło do sieci; odcięcie całego ruchu |
| `net` | karta sieciowa, adres, sąsiedzi; `net dhcp`, `net static …`, `net dns …` |
| `ping <host>`, `resolve <nazwa>` | czy host odpowiada; adres dla nazwy |
| `fetch <url> [plik]` | pobranie dokumentu po HTTP lub HTTPS: na ekran albo do pliku |
| `trust` | lista urzędów certyfikacji, którym system ufa |
| `append <plik> <tekst>` | dopisanie wiersza na końcu pliku |
| `chat` | okno rozmowy z modelem (także z menu) |
| `post <url> <plik>` | wysłanie pliku po HTTP |
| `sound`, `volume <0-100>` | karta dźwiękowa i jej wyjścia; głośność (domyślnie 30%) |
| `beep [Hz] [ms]`, `play <plik.wav>` | ton próbny; odtworzenie pliku WAV (16 bitów, 44,1 lub 48 kHz) |
| `usb` | urządzenia USB; `usb net rndis`, `ncm`, `ecm`, `auto`: jak rozmawiać z telefonem lub przejściówką |
| `pci` | lista urządzeń na magistrali PCI (przyda się przy doborze laptopa) |
| `keys us` | wyłącza polskie litery pod Altem (`keys pl` włącza; tak jest domyślnie) |
| `test` | autotest jądra |
| `panic stack` | celowa awaria jądra |

## Duże pliki i większy dysk

Plik może mieć do ok. 500 GB; ograniczeniem jest dysk, nie system plików.
Obraz ma tylko 16 MB, żeby szybko się budował i kopiował. Na większym
nośniku system plików powiększa się poleceniem `disk grow` — bez utraty
danych, w ułamku sekundy.

W emulatorze większy dysk robi się, wydłużając plik obrazu, np. do 2 GB:

```
qemu-img resize -f raw obrazy\kairos-0.12-frania.img 2G
```

a potem w terminalu KairOS-a: `disk grow`.

## Sieć

W emulatorze sieć działa od razu: QEMU daje systemowi kartę Intel e1000
i wypuszcza go do Internetu przez Windowsa. Po kilku sekundach od startu
`net` pokaże adres 10.0.2.15, a `fetch https://example.org/` powinien pobrać
stronę (sprawdzone 2026-12-28).

Na prawdziwym komputerze potrzebna jest karta przewodowa Intel z rodziny
8254x (e1000) albo Realtek RTL8139 i kabel do routera, przejściówka
Ethernet na USB, albo telefon z Androidem na kablu z włączonym
udostępnianiem Internetu przez USB. Wi-Fi nie ma.

### Połączenia szyfrowane

`https://` działa przez własną implementację TLS 1.3. System sprawdza, czy
certyfikat serwera jest wystawiony na tę nazwę, czy jest ważny w dniu
połączenia (według zegara komputera) i czy łańcuch podpisów prowadzi do
jednego z urzędów w `/etc/trust` (116 urzędów z listy Mozilli; pokazuje je
`trust`). Jeśli którykolwiek warunek nie jest spełniony, połączenia nie ma.

Obsługiwany jest jeden zestaw: wymiana kluczy X25519, szyfr
ChaCha20-Poly1305, certyfikaty z kluczami ECDSA (P-256, P-384) lub RSA
(2048–4096 bitów). Serwer, który nie zna TLS 1.3 albo tego szyfru, zostanie
odrzucony z komunikatem, który to mówi.

## Czat z modelem

Menu → Chat (albo `chat` w terminalu). Za pierwszym razem otwiera się strona
ustawień: usługa, model, klucz API, adres. Enter zapisuje; ustawienia
zostają na stałe i wraca się do nich klawiszem F3. Na ekranie widać tylko
początek i koniec klucza.

Rozmowy zostają: każda jest plikiem w `/home/chats`. F5 pokazuje ich listę
(Enter otwiera i pozwala rozmawiać dalej, dwa razy Delete usuwa), F6 zaczyna
nową. Pliki nie są szyfrowane; zapisywanie wyłącza się w ustawieniach.

Czcionka ma polskie, czeskie, słowackie, rumuńskie i zachodnie litery, znaki
typograficzne i matematyczne oraz ok. 50 własnych, kolorowych emoji.

Długiego klucza nie trzeba przepisywać. W emulatorze: skopiuj go w Windowsie,
w oknie czatu wybierz pole „API key” i kliknij dwukrotnie
`wklej-do-kairosa.bat`.

Klucz API bierze się z konsoli dewelopera Anthropic (console.anthropic.com);
jest rozliczany osobno od abonamentu aplikacji Claude. Strzałki w lewo
i w prawo w polu „Model” podsuwają typowe nazwy; można wpisać inną.

Dla innego serwera, który mówi formatem OpenAI (np. Hugging Face albo własny
serwer w sieci lokalnej), przełącz pole „Service” i wpisz adres kończący się
na `/v1/chat/completions`.

Ustawienia leżą w `/etc/chat.conf`. Dwa można dopisać tylko tam: `max_tokens=…` (domyślnie 1024) i `system=…` (instrukcja dla
modelu). W oknie: Enter wysyła, strzałki w górę i w dół przewijają rozmowę.

Co trzeba wiedzieć:

- Klucz zapisany w systemie trafia do pliku obrazu (lub na pendrive).
  Takiego obrazu nie wolno nikomu dawać ani wysyłać do repozytorium.
- Klucz leży w pliku otwartym tekstem i każdy program w systemie może go
  przeczytać (uprawnień do plików jeszcze nie ma).
- Odpowiedź pojawia się w całości, nie słowo po słowie; w czasie czekania
  okno nie reaguje.
- Zegar komputera musi pokazywać właściwą datę, inaczej certyfikat serwera
  zostanie uznany za nieważny.
- Sprawdzone z prawdziwym API Anthropic 2026-12-28, w emulatorze (model
  `claude-opus-5-6`). Format OpenAI: tylko z serwerem testowym.
- KairOS to niezależny projekt hobbystyczny, niezwiązany z firmą Anthropic.

## Dokumenty

- `docs/INTERNET.md` — kroki do Internetu na prawdziwym laptopie (UEFI, USB,
  sieć przez telefon, Wi-Fi) i ich stan.
- `docs/PROBA-NA-LAPTOPIE.md` — pierwsza próba na komputerze z UEFI.
- `docs/FUNKCJE-20.md` — dwadzieścia funkcji wyróżniających system: dziesięć
  zrobionych, dziesięć zaprojektowanych.
- `docs/PROJEKT-1.0.md` — projekt kolejnych elementów systemu (logowanie,
  uprawnienia, pulpit, programy, instalator) i kolejność wersji.
- `docs/SPRZET-UX582ZW.md` — czego wymaga docelowy laptop i w jakiej
  kolejności to powstanie.
- `docs/ZALOZENIA.md`, `docs/DZIENNIK.md` — założenia i dziennik prac.
- `sprawdz-sprzet.bat` — zapisuje listę urządzeń Windowsa do `sprzet.txt`.

## Znane ograniczenia

- Przy starcie przez UEFI trzeba wyłączyć Secure Boot (brak podpisu).
- BIOS musi obsługiwać odczyt LBA i mapę pamięci E820 (praktycznie każdy po 1998 r.).
- Jądro używa najwyżej 1 GB pamięci.
- USB tylko przez kontroler xHCI (komputery od ok. 2012 r.); na starszych
  klawiatura i mysz USB działają przez emulację PS/2 w BIOS-ie.
- Dyski: kontroler IDE i pamięci USB; bez SATA/AHCI i NVMe.
- iPhone nie udostępni Internetu (własny protokół Apple).
- Każdy program widzi wszystkie pliki (uprawnień jeszcze nie ma).
- Obraz ma 16 MB, z czego 14 MB na pliki; na większym dysku `disk grow`
  rozciąga system plików na całość (patrz wyżej).
- Jedno okno na program; rozmiar zmieniają terminal, Chat i Notes.
- Dźwięk: tylko odtwarzanie, jedno źródło naraz, bez nagrywania. Sterownik
  nie zna poszczególnych kodeków; na laptopach głośniki wbudowane mogą
  milczeć, dopóki nie dojdzie obsługa konkretnego modelu.
- Sieć: dwie rodziny kart przewodowych i sieć po USB, bez Wi-Fi, tylko IPv4. TCP
  działa jako klient; nie przyjmuje połączeń.
- TLS: tylko wersja 1.3 i tylko szyfr ChaCha20-Poly1305 (bez AES-GCM), bez
  sprawdzania odwołań certyfikatów. Sprawdzony z serwerem testowym (OpenSSL)
  i, w emulatorze, z dwoma prawdziwymi serwerami w Internecie.
- Liczby losowe na procesorach bez instrukcji RDRAND pochodzą z pomiarów
  czasu przerwań i z ziarna zapisanego na dysku; to słabsze źródło niż
  sprzętowy generator.
- System nie był jeszcze uruchamiany na prawdziwym sprzęcie, tylko w emulatorze.

## Struktura projektu

```
boot/stage1.asm     sektor rozruchowy (512 B): wczytuje etap 2
boot/stage2.asm     etap 2: A20, mapa pamięci, jądro, czcionka, tryb graficzny
kernel/src/         jądro (Rust, bez biblioteki standardowej)
  main.rs             sekwencja startu
  boot.rs             punkt wejścia, dane od bootloadera
  interrupts.rs       GDT, TSS, IDT, PIC, wyjątki
  memory.rs           mapa pamięci, ramki 4 KB
  paging.rs           pamięć wirtualna, przestrzenie adresowe
  heap.rs             sterta jądra
  sched.rs            wątki i planista
  process.rs          ładowanie programów, wejście do pierścienia 3
  syscall.rs          wywołania systemowe
  programs.rs         programy wbudowane w obraz
  console.rs          konsola (ekran, tryb tekstowy albo okno)
  font.rs             czcionka i dorabianie liter z akcentami
  gfx.rs              bufor pozaekranowy, rysowanie, kursor myszy
  wm.rs               pulpit i menedżer okien
  uwin.rs             okna programów użytkownika
  ata.rs              dyski IDE; obraz w pamięci i miejsca na pendrive'ach
  apic.rs             zegar i przerwania na nowszych komputerach
  usb/                kontroler xHCI, klawiatury, myszy, sieć, pendrive'y
  fs.rs               system plików KFS
  power.rs            restart
  keyboard.rs, mouse.rs, serial.rs, timer.rs, rtc.rs, cpu.rs, input.rs
  status.rs           pasek stanu (tryb bez pulpitu)
  shell.rs            powłoka
uefi/               program startowy dla komputerów z UEFI
user/               programy użytkownika i ich biblioteka (pierścień 3)
  src/lib.rs          wywołania systemowe, start programu
  src/gui.rs          okna, rysowanie, zdarzenia
  src/fs.rs           pliki
  src/bin/            programy: tekstowe i okienkowe
tools/build.py      buduje obraz dysku razem z systemem plików
tools/test.py       uruchamia obraz w QEMU: polecenia, klawiatura, mysz, zrzuty
tools/check.sh      pełny przegląd (ponad 100 scenariuszy)
tools/telephone.py  udawany telefon udostępniający Internet, do testów
docs/               założenia, dziennik prac, zrzuty ekranu
obrazy/             gotowe obrazy do uruchomienia
archiwum/           migawki źródeł
```

## Budowanie

Potrzebne: Rust (stabilny 1.100 ze źródłami biblioteki standardowej), NASM,
binutils (`objcopy`), Python 3; dla obrazu UEFI także mtools; do testów
QEMU i firmware OVMF.

```
python3 tools/build.py            # -> build/kairos.img i build/kairos-uefi.img
python3 tools/test.py system test # start w QEMU + polecenia
python3 tools/test.py --uefi --image build/kairos-uefi.img --mem 256 system
sh tools/check.sh                 # pełny przegląd
```

Jądro i programy kompilują się pod własny cel `kernel/i586-kairos.json`
(Pentium, bez instrukcji SSE), więc biblioteka `core` jest budowana ze
źródeł (`-Zbuild-std`). Na stabilnym kompilatorze wymaga to zmiennej
`RUSTC_BOOTSTRAP=1` — skrypt ustawia ją sam. Źródła biblioteki muszą leżeć
w `$(rustc --print sysroot)/lib/rustlib/src/rust/library`; gdy `rustup
component add rust-src` nie jest dostępne, wystarczy katalog `library/`
z repozytorium rust-lang/rust w wersji zgodnej z `rustc -vV` (commit-hash).

Gotowy plik jądra nie zawiera nazw funkcji, symboli ani ścieżek z maszyny
budującej. Opcja `--debug` skryptu dodaje do komunikatów paniki plik i numer
wiersza — tylko na czas szukania błędów.
