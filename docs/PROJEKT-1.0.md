# Projekt: droga do wygodnego systemu (KairOS 1.0)

Stan na 2026-11-10 (po wersji 0.8). Ten dokument opisuje, czego brakuje, żeby
z KairOS-a dało się korzystać na co dzień, i jak te elementy mają działać.
To projekt — nic z poniższych rozdziałów 1–8 nie jest jeszcze napisane.

## 1. Użytkownicy i logowanie

- **Konta** w pliku `/etc/users`: nazwa, numer, katalog domowy, sól i skrót
  hasła. Skrót liczony przez PBKDF2-HMAC-SHA256 (elementy już są w jądrze)
  z dużą liczbą powtórzeń, żeby zgadywanie haseł było wolne.
- **Dwa rodzaje kont:** administrator (może zmieniać system) i zwykły
  użytkownik. Pierwsze konto zakłada instalator.
- **Ekran logowania** zamiast pulpitu po starcie: lista kont, pole hasła,
  wybór układu klawiatury, zegar. Po trzech błędnych próbach rosnąca
  przerwa.
- **Blokada ekranu** (skrót klawiszowy i po bezczynności) oraz wylogowanie;
  programy użytkownika są przy wylogowaniu zamykane.
- Terminal tekstowy (tryb bez grafiki) pyta o to samo: nazwa, hasło.

## 2. Uprawnienia

Założenie: prosto i szczelnie, bez dziedziczenia historii Uniksa.

- **Każdy plik ma właściciela** i jedno z trzech ustawień: prywatny (tylko
  właściciel), do odczytu dla wszystkich, wspólny. Zapisane w węźle KFS.
- **Pliki systemu** (`/bin`, `/etc`, `/etc/trust`) należą do systemu;
  zmienia je tylko administrator, po podaniu hasła.
- **Każdy program działa jako konkretny użytkownik** i widzi wyłącznie to,
  co ten użytkownik.
- **Pozwolenia programów**, niezależne od użytkownika: sieć, pliki poza
  własnym katalogiem danych, dźwięk, uruchamianie innych programów. Program
  deklaruje je w nagłówku, system pyta przy pierwszym uruchomieniu i pamięta
  odpowiedź. Program bez pozwolenia na sieć nie wyśle niczego, nawet jeśli
  ma błąd albo złe zamiary.
- **Sekrety** (klucz API): osobny magazyn, z którego wpis dostaje tylko
  program wskazany przez użytkownika. Koniec z kluczem w zwykłym pliku.
- **Szyfrowanie katalogu domowego** kluczem wyprowadzonym z hasła
  (ChaCha20-Poly1305 na poziomie bloków KFS): dysk wyjęty z komputera nic
  nie zdradza.

## 3. Pulpit

- Zmiana rozmiaru okien, maksymalizacja, przyciąganie do krawędzi.
- Kilka okien na program; okna dialogowe (otwórz/zapisz plik, pytanie
  o pozwolenie).
- Schowek (tekst), przeciąganie plików między oknami.
- Pasek: data i zegar, stan sieci, głośność, bateria, układ klawiatury.
- Powiadomienia (krótki komunikat w rogu) zamiast okien, które przerywają.
- Tapeta, motyw jasny/ciemny, skalowanie interfejsu (konieczne na ekranie
  4K: dzisiejsza czcionka 8×16 byłaby na nim nieczytelnie mała).
- Czcionki o zmiennej szerokości i pełny zestaw znaków (dziś: jedna
  czcionka o stałej szerokości z zestawem zachodnioeuropejskim).

## 4. Programy podstawowe

- **Ustawienia:** konta i hasła, klawiatura, data i strefa czasowa, sieć,
  dźwięk, ekran, zaufane urzędy certyfikacji, pozwolenia programów.
- **Pliki:** kopiowanie, przenoszenie, zmiana nazwy, kosz, właściwości.
- **Edytor tekstu** z zaznaczaniem, schowkiem, wyszukiwaniem, cofaniem.
- **Edytor dokumentów** (pogrubienia, nagłówki, listy) z własnym formatem
  pliku i eksportem do tekstu.
- **Przeglądarka obrazów**, **odtwarzacz dźwięku** (WAV; później format
  ze stratną kompresją), **kalkulator**, **zegar/budzik**.
- **Przeglądarka stron** w wersji podstawowej: HTML z tekstem, odsyłaczami
  i obrazami, bez JavaScriptu.
- **Terminal** jako zwykły program, nie część jądra.
- **Monitor systemu** z listą programów i możliwością ich zamykania.

## 5. Podstawy pod programy

- Uchwyty plików (otwórz, czytaj, pisz, zamknij) zamiast operacji na
  całych plikach; strumienie wejścia i wyjścia; łączenie programów.
- Pamięć przydzielana programom na żądanie (dziś: stały rozmiar).
- Gniazda sieciowe dla programów (dziś: tylko całe żądania HTTP).
- Dźwięk dla programów, z mieszaniem kilku źródeł.
- Wiele rdzeni procesora (dziś: jeden).
- Biblioteka programisty z dokumentacją — podstawa dla programów, które
  model będzie pisał wewnątrz systemu.

## 6. Zasilanie, czas, porządek

- Wyłączanie i ponowne uruchamianie przez ACPI; uśpienie; stan baterii;
  zamknięcie pokrywy.
- Strefy czasowe i czas letni; synchronizacja zegara z siecią.
- Dziennik systemowy (`/var/log`) z przeglądarką; zgłoszenia awarii
  programów zapisane do pliku zamiast tylko na ekran.
- Sprawdzanie i naprawa systemu plików na żądanie; migawki KFS
  („cofnij system do stanu sprzed godziny”).

## 7. Instalacja i aktualizacje

- **Instalator** z pendrive'a: wybór dysku lub partycji, założenie KFS,
  skopiowanie systemu, pierwsze konto, wpis startowy UEFI. Obok Windowsa,
  na osobnej partycji; nigdy bez wyraźnego potwierdzenia.
- **Aktualizacje** jako podpisany obraz: nowe jądro trafia obok starego,
  a przy nieudanym starcie wraca poprzednie.
- **Pakiety programów:** jeden plik z programem, opisem i listą pozwoleń,
  podpisany przez autora.

## 8. Model w systemie (cel całego przedsięwzięcia)

- Czat z dostępem do narzędzi: czytanie i zapisywanie plików w wyznaczonym
  katalogu, uruchamianie programów, podgląd wyniku.
- Kompilator albo interpreter działający w samym KairOS-ie, żeby program
  napisany przez model dało się zbudować i uruchomić bez drugiego komputera.
- Każde działanie modelu poza jego katalogiem roboczym wymaga zgody
  użytkownika; pełny zapis tego, co zrobił.

## Kolejność

| Wersja | Zakres |
|---|---|
| 0.7 | dźwięk (Intel HD Audio) — gotowe |
| 0.8 | migawki, zamrożenie, przegląd dysku, szyfrowanie plików, sejf, dziennik połączeń, zatwierdzanie programów — gotowe (`docs/FUNKCJE-20.md`) |
| 0.9 | start przez UEFI, własna czcionka, system plików w pamięci przy starcie z pendrive'a — gotowe |
| 0.10 | urządzenia powyżej 4 GB, skalowanie obrazu, drugi zegar; USB: xHCI, klawiatury i myszy, pendrive jako dysk, sieć przez USB — gotowe (NVMe odłożone: bez niego system nie dotknie dysku laptopa) |
| 0.11 | użytkownicy, ekran logowania, uprawnienia plików, pozwolenia programów, szyfrowanie katalogu domowego |
| 0.12 | uchwyty plików, pamięć na żądanie, gniazda i dźwięk dla programów; terminal jako program |
| 0.13 | pulpit: zmiana rozmiaru okien, schowek, okna dialogowe, pasek stanu; program Ustawienia; oś czasu plików |
| 0.14 | ACPI: wyłączanie, bateria; strefy czasowe; dziennik systemowy |
| 0.15 | instalator, aktualizacje, kopia zapasowa różnicowa |
| 1.0 | narzędzia dla modelu, interpreter w systemie |
| osobno | sterownik Iris Xe (drugi ekran), płytka dotykowa I2C, Wi-Fi AX211, Bluetooth, wiele rdzeni, przeglądarka stron, VPN |

Sprzęt docelowy i wynikające z niego priorytety: `docs/SPRZET-UX582ZW.md`.
