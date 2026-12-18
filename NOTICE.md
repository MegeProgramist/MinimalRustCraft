# Правовые уведомления и лицензии

Проект **MinimalRustCraft** — неофициальное серверное ядро для Minecraft,
написанное с нуля на Rust.

## Лицензия самого проекта

Исходный код этого репозитория распространяется по лицензии **MIT**
(`Copyright (c) 2026 MegeProgramist`). Полный текст — в файле
[`LICENSE`](LICENSE).

## Mojang / Microsoft / Minecraft

- Проект **не является официальным продуктом Minecraft**, не одобрен
  Mojang Studios, Mojang Synergies AB или Microsoft Corporation и никак с
  ними не связан.
- Minecraft, Java Edition, Bedrock Edition и связанные названия, логотипы и
  торговые марки принадлежат их соответствующим владельцам (Mojang /
  Microsoft).
- В репозиторий **не включены** jar-файлы Minecraft, Paper/vanilla-сервера,
  клиентские или серверные классы Mojang, ресурсы/ассеты игры (текстуры,
  звуки, данные ресурспаков), декомпилированный код или иные материалы
  Mojang.
- `crates/mc-proto-java/src/vanilla_data.rs` содержит только числовые
  идентификаторы и имена реестров/тегов протокола, полученные скриптом
  `tools/gen-java-26.3-data.py` из официальных отчётов data generator и
  стандартного data pack; это протокольные факты, а не код или ассеты
  Mojang.
- Для подключения к серверу и использования игры необходима собственная
  лицензионная копия Minecraft. Проект не помогает обходить лицензионные
  ограничения и не содержит средств обхода аутентификации Mojang.

## Geyser Standalone (GeyserMC)

- **Geyser Standalone** — отдельный сторонний проект команды GeyserMC:
  <https://github.com/GeyserMC/Geyser>.
- Geyser распространяется по лицензии **MIT**; текст лицензии и уведомление
  об авторских правах GeyserMC находятся в
  [`licenses/Geyser-LICENSE.txt`](licenses/Geyser-LICENSE.txt).
- Бинарник `geyser.jar` **не входит** в git-репозиторий. Скрипт
  `tools/setup-geyser.sh` скачивает его с официального релиза GeyserMC, а
  workflow сборки релиза (`.github/workflows/release.yml`) скачивает его при
  сборке релизных архивов и включает в архивы вместе с текстом лицензии MIT
  (`licenses/Geyser-LICENSE.txt`) и настоящим уведомлением. Это разрешено
  лицензией Geyser (MIT) при сохранении текста лицензии и copyright-уведомления.
- `run.sh`/`run.bat` запускают Geyser как отдельный внешний
  Java-процесс-мост; для его работы пользователю нужна установленная Java 21+.
- В репозитории нет кода Geyser; Rust-ядро не зависит от Geyser для
  Java-клиентов и работает самостоятельно. GeyserMC не является автором,
  спонсором или партнёром этого проекта.

## Сторонние Rust-крейты

Ядро статически линкует сторонние Rust-крейты (tokio, serde, p384, flate2,
socket2, tracing, uuid и их транзитивные зависимости). Список всех
зависимостей и полные тексты их лицензий/уведомлений об авторских правах
собраны в [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md); стандартные
тексты лицензий также лежат в каталоге [`licenses/`](licenses/):

- `licenses/MIT.txt`
- `licenses/Apache-2.0.txt`
- `licenses/Apache-2.0-WITH-LLVM-exception.txt`
- `licenses/BSD-3-Clause.txt`
- `licenses/0BSD.txt`
- `licenses/Unlicense.txt`
- `licenses/Zlib.txt`
- `licenses/Unicode-3.0.txt`
- `licenses/LGPL-2.1-or-later.txt`

Файл `THIRD_PARTY_LICENSES.md` включает лицензионные файлы, поставляемые
самими крейтами (включая конкретные copyright-уведомления). При обновлении
`Cargo.lock` список следует пересобрать.

## Host-link helpers (glibc, LGPL)

Файлы в `tools/host-link/` (`crt1.o`, `crti.o`, `crtn.o`,
`libc_nonshared.a`, `libdl.a`, `libpthread.a`, `librt.a`, `libutil.a`,
линкерные скрипты `libc.so`, `libm.so`, `libgcc_s.so`) взяты из Debian
`libc6-dev` (glibc, лицензия **LGPL-2.1-or-later**) и используются только
как вспомогательные объекты для линковки host build-script'ов/процедурных
макросов на машине без C-компилятора. Итоговый релизный бинарник собирается
для `x86_64-unknown-linux-musl` со статической musl и не линкуется с glibc.
Текст LGPL-2.1 — в
[`licenses/LGPL-2.1-or-later.txt`](licenses/LGPL-2.1-or-later.txt);
подробности — в [`tools/host-link/README.md`](tools/host-link/README.md).

## Отказ от гарантий

Программное обеспечение предоставляется «как есть», без каких-либо гарантий,
явных или подразумеваемых. Авторы не несут ответственности за использование
сервера, несовместимость с клиентами, блокировки аккаунтов, нарушение правил
сторонних сервисов или иной ущерб. Перед публичным использованием сервера
ознакомьтесь с лицензионными соглашениями Minecraft, Mojang/Microsoft и
GeyserMC.
