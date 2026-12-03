# PivOS Screenshot

Nástroj na snímky obrazovky distribuce [PivOS](https://github.com/pivanek/PivOS), Rust +
GTK 4, pro labwc (Wayland). Popis pro uživatele v `README.md`. Stejná pravidla a uspořádání
jako sousední repozitář `pivos-settings`.

## Příkazy

```
cargo build --release
cargo test --release
tools/test-headless.sh   # testy s displejem + full/region v headless labwc (2 výstupy)
tools/build-repo.sh      # balíček + pacman repozitář v out/repo/ (bez wl-clipboard: --nodeps)
```

`cargo` je z rustup. `Cargo.lock` se commituje, balíček se staví s `--locked`.

## Struktura

- `src/main.rs`: příkazová řádka (`region` výchozí, `full`, `--delay`, `--no-copy`), uložení
  a kopie (`done`)
- `src/shot.rs`: bez GUI: složka a název souboru, grim, wl-copy, notify-send, přepočet
  výběru na pixely (jednotkové testy)
- `src/overlay.rs`: režim region: nejdřív grim každého výstupu, pak okno přes celý monitor
  se zmrazeným obrazem; ořez z textury (test s displejem)
- `data/`: launcher (fuzzel), `packaging/PKGBUILD`

## Pravidla

- Rozhraní, komentáře a hlášky anglicky; odpovědi v chatu česky.
- Paměť: proces končí hned po uložení, mezi snímky nic neběží. Vykreslování
  `GSK_RENDERER=cairo`.
- Testovat jen v headless labwc (`tools/test-headless.sh`), ne na uživatelově ploše.
  Tažení myší headless test neumí, ověřuje se ručně nebo ve VM.

## Pravidla pro asistenta

- Odpovídej česky, stručně a prakticky. Jasně říkej, co je ověřené a co ne.
- Commit a push jen na výslovnou žádost.
