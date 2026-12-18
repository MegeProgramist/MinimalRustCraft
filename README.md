# Rust Minecraft core

Собственное ядро Minecraft-сервера на Rust для Java Edition 26.3 (протокол 777,
TCP 25565) и Bedrock Edition 1.26.70 (протокол 2259, UDP 19132). Ядро и
игровая логика — полностью на Rust, без JVM и Paper-плагинов; для приёма
Bedrock-игроков используется внешний мост Geyser Standalone (Java), который
подключается к Rust-серверу как обычный Java-клиент 26.3.

> **Правовая оговорка.** Minecraft, Minecraft: Java Edition, Minecraft:
> Bedrock Edition, а также все связанные с ними названия, логотипы, торговые
> марки, права, игровые ассеты и материалы принадлежат Mojang Studios /
> Mojang Synergies AB / Microsoft Corporation и их соответствующим законным
> владельцам. Этот проект — неофициальная независимая реализация серверной
> части на Rust: он не связан с Mojang или Microsoft, не одобрен и не
> спонсируется ими, не содержит и не распространяет jar-файлы, код или
> ассеты Minecraft.

## Текущий статус

Реализованы этапы **M1 и M2 (Java)**:

- каркас Cargo workspace и конфигурация `server.toml`;
- логирование `tracing`, уровни из конфига или `RUST_LOG`;
- корректная остановка по SIGINT/SIGTERM;
- Java M1: handshake + `status_request` → `status_response` (JSON с версией,
  протоколом, MOTD и числом игроков), `ping_request` → `pong_response`;
  неподдерживаемая версия получает структурированный `login_disconnect`;
- Java M2: offline-вход (`Login Start` → `Login Success`, offline UUID
  `OfflinePlayer:<name>`), configuration-фаза с `minecraft:core 26.3`
  known pack, 32 синхронизируемыми реестрами и полным набором vanilla-тегов
  26.3, `Login (play)`, синхронизация позиции с подтверждением телепорта,
  приём движения/поворотов, keep-alive, счётчик игроков, broadcast чата;
- **реальная процедурная генерация мира** (`crates/mc-world`, seed в
  `world.seed`): континенты, океаны с водой до уровня моря, пляжи, холмы и
  горы со снегом, 8 биомов (plains, forest, taiga, snowy_plains, desert,
  beach, ocean, windswept_hills), дубовые/берёзовые/еловые деревья,
  bedrock, чанки с несколькими палитрами блоков, heightmaps и небесным
  светом; чанки генерируются по требованию и кэшируются;
- **Java-мультиплеер**: игроки видят друг друга (спавн сущностей,
  `Player Info`, позиция/поворот/голова, удаление при выходе), ходьба
  стримит новые чанки и выгружает старые, общий чат;
- **gamemode**: `world.gamemode` в `server.toml` (`survival`/`creative`/
  `adventure`/`spectator`) задаёт режим при входе; в игре доступна команда
  `/gamemode <survival|creative|spectator|adventure>` (алиасы `s/c/a/sp`),
  сервер рассылает смену режима, способности и обновление таб-листа;
- **ломание блоков, дроп, подбор и установка**: в survival блок ломается по
  завершении копания, в creative — мгновенно; изменения хранятся поверх
  генератора в памяти и учитываются в чанках для новых игроков, всем игрокам
  рассылаются `Block Update` + `Block Changed Ack`, а выпавший предмет
  создаётся как item-сущность (`Add Entity` + `Set Entity Data`, видна всем
  онлайн-игрокам, включая Bedrock через Geyser). Предметы подбираются при
  приближении в hotbar/инвентарь (синхронизация слотов через
  `Set Container Content`/`Set Container Slot`) и исчезают у всех игроков;
  подобранный блок можно поставить из выбранного слота hotbar или offhand —
  установка рассылает `Block Update` всем и расходует предмет в survival
  (в creative не расходует; слоты creative-инвентаря тоже принимаются).
  Bedrock, вода и воздух не ломаются; в adventure/spectator ломание и
  установка запрещены. `Q` выбрасывает один предмет из выбранного слота
  (`Ctrl+Q` — весь стак): предмет появляется как item-сущность с задержкой
  подбора 2 секунды; выбранный предмет в руке (main hand, `Set Equipment`)
  синхронизируется для других игроков;
- **PvP**: удар по другому игроку (ЛКМ) наносит 2 урона с кулдауном 0.4 с
  (creative/spectator неуязвимы), рассылаются `Damage Event`/`Hurt Animation`/
  `Swing Animation`, владельцу — `Set Health`; при 0 HP отправляется
  `Combat Death` с сообщением, общий чат получает строку смерти, а по
  `Client Command` (Perform Respawn) игрок возрождается на спавне с 20 HP,
  инвентарём и заново отправленными чанками;
- Bedrock: реализован транспортный и login-слой 1.26.70:
  RakNet discovery (`Unconnected Ping/Pong`), полная надёжная RakNet-сессия
  (OpenConnection 1/2, ConnectionRequest/Accepted, NewIncomingConnection,
  датаграммы, ACK/NACK, reliable ordered, фрагментация, ретрансмиссия,
  connected ping/pong), batch-фрейминг Bedrock (`0xFE`, raw DEFLATE/0xFF,
  сжатие по порогу), шифрование AES-256-CTR + SHA-256 checksum, P-384
  ECDH handshake с ES384 JWT, разбор offline Login-цепочки, выдача
  `NetworkSettings`, `ServerToClientHandshake`, `PlayStatus(LoginSuccess)`,
  `ResourcePacksInfo` и `ResourcePackStack`; проверено end-to-end тестом с
  синтетическим Bedrock-клиентом.
- ограничения длины кадров/строк и таймауты на чтение/запись Java-пакетов;
- юнит-тесты протоколов и smoke-тесты M1/M2.

Ограничения текущего среза: Java-клиент должен быть ровно 26.3 (другие
версии и клиенты без data pack `minecraft:core 26.3` отклоняются); физика и
коллизии выполняются на клиенте, сервер принимает конечные координаты.
**Bedrock-игроки** заходят через Geyser Standalone (`geyser/config.yml`):
Geyser слушает 19132 (RakNet/NetherNet), переводит Bedrock в Java 26.3 и
подключается к нашему Rust-серверу на 25565. Встроенный Bedrock-листенер
Rust-ядра в `server.toml` выключен (`bedrock.enabled = false`), чтобы не
конфликтовать за порт 19132; его транспортный слой (RakNet/шифрование/логин)
остаётся в коде и покрыт тестами. Полное взаимодействие с инвентарём
(перетаскивание предметов/верстак), урон от предметов/брони и отбрасывание
в PvP, физика падения предметов/мобов, остальные команды и сохранение мира
на диск — следующие этапы (M4–M5).

## Сборка и запуск

Окружение без C-компилятора: сборка идёт статически под
`x86_64-unknown-linux-musl` через `rust-lld`, настройки лежат в
`.cargo/config.toml`. Нужен установленный target:

```sh
rustup target add x86_64-unknown-linux-musl
. "$HOME/.cargo/env"
cargo build --release
./target/x86_64-unknown-linux-musl/release/mc-server --config server.toml
```

Build-скрипты и proc-macro крейты — это host-исполняемые файлы, поэтому
`.cargo/config.toml` также направляет host-линковку на `tools/rust-lld` с
минимальными glibc startup-объектами из `tools/host-link` (взяты из
`libc6-dev` 2.44, LGPL; используются только для сборки, итоговый бинарник —
статический musl). На машине с обычным `cc` эти host-настройки можно убрать.
Пути к toolchain в `.cargo/config.toml` и `tools/rust-lld` предполагают
стандартное расположение `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu`;
при обновлении тулчейна их нужно поправить.

## Bedrock через Geyser Standalone

1. Установите Java 21+ (нужна только для Geyser; ядро остаётся Rust).
2. Один раз установите оригинальный Geyser Standalone скриптом из папки
   `geyser`:
   - Linux: `./geyser/install.sh`
   - Windows: `geyser\install.bat`
   (в исходниках репозитория `tools/setup-geyser.sh` — алиас на
   `geyser/install.sh`). Скрипт скачивает `geyser/geyser.jar` с официального
   `download.geysermc.org` и копирует `geyser/config.example.yml` в
   `geyser/config.yml`. Если скачивание недоступно, скачайте
   `Geyser-Standalone.jar` вручную и выполните
   `GEYSER_JAR=/path/to/Geyser-Standalone.jar ./geyser/install.sh` (на
   Windows задайте `GEYSER_JAR=C:\path\to\Geyser-Standalone.jar` и запустите
   `geyser\install.bat`).
3. Запустите `./run.sh` (на Windows — `run.bat`): скрипт поднимет
   Rust-сервер на 25565 и Geyser на 19132/19133 (RakNet + NetherNet). В
   `geyser/config.yml` прописаны `java.address: 127.0.0.1`,
   `java.port: 25565`, `auth-type: offline`. Если Java не найдена в `PATH`,
   задайте `GEYSER_JAVA=/path/to/java`. Пока Geyser не установлен, сервер
   работает только для Java-версии игры. В `server.toml` должно оставаться
   `[bedrock] enabled = false` (значение по умолчанию): встроенный
   Rust-листенер на UDP 19132 конфликтует с Geyser. Если `server.toml` был
   создан старой сборкой с `enabled = true`, исправьте это значение или
   удалите файл, чтобы он пересоздался.
4. В Bedrock Edition 1.26.70 добавьте сервер с адресом вашей машины и
   портом 19132 (по умолчанию). Geyser сам сходит на Java-порт 25565.

Java- и Bedrock-игроки оказываются на одном Rust-сервере в одном мире:
Geyser транслирует `Login`, `Player Info`, `Add Entity`, движение, чанки и
чат между Bedrock-клиентом и Rust-ядром. Если `geyser/geyser.jar` не
установлен, `./run.sh` просто запускает Rust-сервер только для Java.

При первом запуске отсутствующий `server.toml` создаётся со значениями по
умолчанию. Адрес и порт можно переопределить в конфиге. Для остановки:
Ctrl+C или `kill -TERM <pid>`.

При `server.bind = "0.0.0.0"` Java-листенер открывается как dual-stack
(`[::]:port` с `IPV6_V6ONLY=0`), поэтому клиенты, разрешающие `localhost` в
`::1`, и подключения по `127.0.0.1` работают одинаково. Если IPv6 в системе
недоступен, сервер автоматически откатывается на IPv4-only.

Проверка без Minecraft-клиента:

```sh
python3 scripts/smoke_m1.py --java-port 25565 --skip-bedrock  # --bedrock-port 19132 для встроенного листенера
python3 scripts/smoke_m2.py --port 25565 --view-distance 8
```

`smoke_m2.py` подключается двумя синтетическими клиентами 777, проходит
login и configuration, проверяет сгенерированные чанки (24 секции, палитры,
heightmaps, свет, блок под спавном), видимость и движение игроков друг для
друга, `/gamemode`, ломание блока с рассылкой `Block Update` и item-дропа
обоим игрокам, подбор предмета и его исчезновение у всех, установку блока
в survival (с расходом предмета) и creative (без расхода), синхронизацию
предмета в руке (`Set Equipment`) и выбрасывание через `Q`, PvP (урон,
здоровье, сообщение о смерти, возрождение), стриминг чанков при переходе
границы, broadcast чата, keep-alive, счётчик онлайна и отказы (неверный
протокол, отсутствие known pack).

Тесты:

```sh
cargo test --workspace
```

## Подтверждение EULA (eula.txt)

Перед первым запуском `run.sh` / `run.bat` создаёт рядом с сервером файл
`eula.txt` со значением `eula=false` и **отказывается запускать сервер**,
пока значение не изменено на `eula=true`. В файле указаны ссылки на
соглашения:

- Minecraft EULA (Mojang): https://www.minecraft.net/eula
- Условия использования Mojang: https://www.minecraft.net/en-us/terms
- Microsoft Services Agreement: https://www.microsoft.com/servicesagreement
- Microsoft Privacy Statement: https://privacy.microsoft.com/privacystatement

Прочитайте их, при необходимости подтвердите согласие и исправьте в
`eula.txt` строку `eula=false` на `eula=true`, после чего снова запустите
`run.sh` (Linux) или `run.bat` (Windows). Пока стоит `false`, скрипт
завершается с ошибкой и сервер не стартует.

## Данные vanilla 26.3

Таблицы реестров/тегов и канонические ID блоков лежат в сгенерированном
файле `crates/mc-proto-java/src/vanilla_data.rs`. Он получен скриптом
`tools/gen-java-26.3-data.py` из отчётов официального data generator 26.3 и
стандартного data pack (имена записей и теги; код vanilla не копируется).
Скрипт нужен только при обновлении версии; для обычной сборки достаточно
checked-in файла.

## Конфигурация

```toml
[server]
bind = "0.0.0.0"
port = 25565
motd = "Rust core 26.3"
max_players = 20
online_mode = false # true отклоняется: поддерживается только offline-режим

[bedrock]
enabled = false # встроенный Rust-листенер выключен: UDP 19132 занимает Geyser
bind = "0.0.0.0"
port = 19132
motd = "Rust core 1.26.70"
max_players = 20

[world]
name = "world"
gamemode = "survival" # survival | creative | adventure | spectator
view_distance = 8
seed = 0 # seed процедурной генерации мира

[logging]
level = "info"
```

Неизвестные ключи считаются ошибкой конфигурации. `RUST_LOG` имеет приоритет
над `logging.level`.

## Структура

- `crates/mc-core` — конфигурация, константы версий/протоколов, offline UUID.
- `crates/mc-world` — каноническая модель блоков/чанков и процедурная
  генерация мира (шум, биомы, рельеф, вода, деревья).
- `crates/mc-proto-java` — VarInt, строки, кадры, пакеты Java 26.3
  (status/login/configuration/play) и таблицы vanilla 26.3.
- `crates/mc-proto-bedrock` — RakNet offline-пакеты Bedrock.
- `crates/mc-server` — листенеры, состояние, игроки, Java-сессии, кодирование
  чанков/сущностей, логирование, запуск.
- `scripts/` — smoke-тесты M1/M2 без Minecraft-клиента.
- `tools/` — генератор таблиц Java 26.3 и host-link для сборки.
- `docs/` — архитектурные заметки и ссылки на спецификации.

## Релизы и готовые сборки

GitHub Actions workflow `.github/workflows/release.yml` собирает релиз при
пуше в `main`, по тегу `v*` или вручную и публикует в
[Releases](https://github.com/MegeProgramist/MinimalRustCraft/releases):

- `mc-server-<tag>-linux-x86_64.zip` — Linux-бинарник `mc-server`, скрипт
  запуска `run.sh`, скрипты установки Geyser в папке `geyser/`
  (`install.sh`, `install.bat`, `config.example.yml`), документация и
  лицензии;
- `mc-server-<tag>-windows-x86_64.zip` — Windows-бинарник `mc-server.exe`,
  скрипт запуска `run.bat`, скрипты установки Geyser в папке `geyser/`,
  документация и лицензии;
- `SHA256SUMS` — контрольные суммы архивов.

Оригинальный Geyser Standalone в архив не входит. Установите его один раз
скриптом из папки `geyser` — он скачает официальный Geyser с
`download.geysermc.org` в `geyser/geyser.jar` и подготовит
`geyser/config.yml`:

- Linux: `./geyser/install.sh`
- Windows: `geyser\install.bat`

После установки `run.sh` (Linux) и `run.bat` (Windows) запускают Rust-сервер
и Geyser вместе: Java-клиенты подключаются на порт 25565, Bedrock-клиенты —
на 19132/19133 через Geyser. Пока Geyser не установлен, скрипт запуска пишет
в терминале напоминание и запускает сервер только для Java-версии игры.
При каждом запуске `run.sh`/`run.bat` также выводят уведомление о том, что
проект неофициальный и не связан с Mojang/Microsoft, и что при необходимости
пользователь должен подтвердить и соблюдать Minecraft EULA и политики
Mojang/Microsoft.
Для Geyser нужна установленная **Java 21+** (в `PATH` или
`GEYSER_JAVA=/path/to/java`). `server.toml` создаётся автоматически при
первом запуске.

## Лицензия и правовые уведомления

- Исходный код проекта распространяется по лицензии **MIT** — см.
  [`LICENSE`](LICENSE).
- Правовые уведомления, дисклеймер по Mojang/Microsoft, информация о
  GeyserMC и LGPL-компонентах — в [`NOTICE.md`](NOTICE.md).
- Полные тексты лицензий сторонних Rust-крейтов — в
  [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) и каталоге
  [`licenses/`](licenses/).
- Все права на Minecraft и связанные с ним материалы принадлежат Mojang
  Studios / Mojang Synergies AB / Microsoft Corporation и их законным
  владельцам. Проект неофициальный, не связан с Mojang/Microsoft и не
  содержит jar-файлов/ассетов Minecraft.
- Geyser Standalone (лицензия MIT, GeyserMC) в git-репозиторий и релизные
  архивы не входит; его jar скачивается скриптом `geyser/install.sh` /
  `geyser/install.bat` с официального сайта GeyserMC. Текст лицензии Geyser
  включён в репозиторий и архивы.

## Документация и источники

- `docs/architecture.md` — границы ядра, план этапов, транспорт Bedrock.
- `docs/protocol-notes.md` — реализованные форматы и ссылки на первичные
  спецификации (Minecraft Wiki для Java, официальный репозиторий Mojang
  `bedrock-protocol-docs` для Bedrock).
