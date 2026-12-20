# Заметки о протоколах

Краткие рабочие заметки по форматам, которые уже используются в коде.
Первичные источники:

- Java 26.3, protocol 777: <https://minecraft.wiki/w/Java_Edition_protocol/Packets>
  (сверено с `version.json` из `paper-26.3-277.jar`: протокол 777).
- Bedrock 1.26.70, protocol 2259: официальные JSON-схемы и release
  `v1.26.70` репозитория <https://github.com/Mojang/bedrock-protocol-docs>.
  Схемы использованы только как справочник при проектировании собственных
  кодеков и в репозиторий не копируются.
- Java-данные 26.3 (реестры, теги, ID block states): отчёты официального
  vanilla data generator `--reports` (blocks.json, registries.json) и
  стандартный data pack 26.3; сгенерированные таблицы сверены с реальными
  configuration-пакетами vanilla-сервера 26.3. В репозиторий попадают только
  числовые ID и имена реестров/тегов (`vanilla_data.rs`).

## Java: кадрирование

До включения сжатия каждый пакет в TCP-потоке:

```
VarInt  length          # длина body, не включая сам length
Byte[]  body[length]    # VarInt packet_id + поля пакета
```

VarInt — до 5 байт, little-endian группы по 7 бит, старший бит — продолжение;
значение трактуется как signed 32-bit. Отрицательная длина запрещена.
Текущий лимит сервера — 2 MiB на кадр; превышение отклоняется до чтения body.
Сжатие (zlib) в игре пока не включается.

Строка: `VarInt byte_length` + UTF-8. При чтении проверяется UTF-8, предел
символов и предел байт (`max_chars * 4`) до выделения памяти.

## Java: реализованные пакеты

### Handshaking, serverbound

`intention`, id `0x00`:

| Поле | Тип |
| --- | --- |
| Protocol Version | VarInt |
| Server Address | String(255) |
| Server Port | Unsigned Short (BE) |
| Intent | VarInt: 1 Status, 2 Login, 3 Transfer |

### Status

| Направление | Имя | ID | Поля |
| --- | --- | --- | --- |
| C→S | `status_request` | 0 | нет |
| S→C | `status_response` | 0 | JSON String (≤32767) |
| C→S | `ping_request` | 1 | Long (BE) |
| S→C | `pong_response` | 1 | Long (BE), эхо запроса |

`status_response` содержит:

```json
{
  "version": {"name": "26.3", "protocol": 777},
  "players": {"max": 20, "online": 0, "sample": []},
  "description": {"text": "MOTD"}
}
```

Сервер принимает handshake с любым protocol version для status (клиент сам
сравнит версии), но отвечает своими 777/26.3.

### Login

| Направление | Имя | ID | Поля |
| --- | --- | --- | --- |
| C→S | `hello` (Login Start) | 0 | Name String(16), Player UUID (16 байт) |
| S→C | `login_disconnect` | 0 | Reason — JSON Text Component (строка) |
| S→C | `login_finished` (Login Success) | 2 | Profile: UUID, Name, properties (пусто), Session UUID |
| C→S | `login_acknowledged` | 3 | нет полей |

Offline UUID: `MD5("OfflinePlayer:" + name)` с version=3 и RFC 4122 variant
(как `UUID.nameUUIDFromBytes` в vanilla). Сервер принимает только protocol
777, проверяет лимит `max_players`; имя из Login Start может быть пустым или
содержать символы Bedrock-ника (Geyser): для Java-мира оно санитизируется до
`[A-Za-z0-9_]` (до 16 символов), а пустое заменяется на уникальное
`PlayerXXXX`. Отказ отправляется как `login_disconnect` с JSON
`{"text":"..."}`. Сжатие не включается.

### Configuration (26.3)

Сразу после `login_acknowledged` сервер отправляет:

1. `custom_payload` (0x01): `minecraft:brand` → строка "Rust core";
2. `update_enabled_features` (0x0D): `["minecraft:vanilla"]`;
3. `select_known_packs` (0x0F): `("minecraft", "core", "26.3")`.

Клиент присылает `client_information` (0x00), `select_known_packs` (0x07,
Prefixed Array ≤64 из namespace/id/version) и прочие пакеты, которые сервер
игнорирует. Если клиент подтвердил `minecraft:core 26.3`, сервер отправляет
32 пакета `registry_data` (0x07) без NBT (только имена записей в порядке,
задающем ID), затем `update_tags` (0x0E) и `finish_configuration` (0x03).
Клиент отвечает `finish_configuration` ack (0x03, без полей) → play.
Если data pack не подтверждён, отправляется `disconnect` (0x02) с Text
Component (NBT) и соединение закрывается.

Особенности 26.3, важные для совместимости:

- **Text Component** в configuration/play пакетах — это анонимный network
  NBT (без имени корневого тега). Простой текст кодируется как TAG_String:
  `08` + `u16` длина байт + UTF-8. JSON-строки остаются только в status и
  login disconnect.
- В `update_tags` входят 15 реестров и 773 тега (19 662 ID); список ID
  ссылается либо на индекс записи синхронизируемого реестра, либо на
  protocol_id встроенного реестра (block/item/entity_type/...).
- Синхронизируется 32 реестра (432 записи), включая `decorated_pot_pattern`
  и `worldgen/block_state_provider`.

### Play (26.3)

Порядок входа, который отправляет сервер: `login` (0x32),
`declare_commands` (0x10: root → literal `gamemode` → argument `mode`
`brigadier:string` SINGLE_WORD), `change_difficulty` (0x0A),
`player_abilities` (0x41), `set_held_slot`
(0x6B), `set_container_content` (0x12: window 0, state ID 1, 46 пустых
слотов + пустой carried), `update_attributes` (0x86), `player_position`
(0x49, teleport ID 1),
`player_info_update` (0x47), `set_time` (0x73), `set_default_spawn_position`
(0x63), `game_event` (0x0D = 13 start waiting for chunks, 0x27),
`ticking_state` (0x82), `ticking_step` (0x83), `set_chunk_cache_center`
(0x60), `set_chunk_cache_radius` (0x61), `set_simulation_distance` (0x71),
`set_health` (0x6A), `set_experience` (0x69), затем один chunk batch:
`chunk_batch_start` (0x0C), `(2·view_distance+1)²` пакетов
`level_chunk_with_light` (0x2E), `chunk_batch_finished` (0x0B).

Сервер принимает: `accept_teleportation` (0x00, teleport ID + эхо
x/y/z/yaw/pitch), `move_player_pos` (0x1E), `move_player_pos_rot` (0x1F),
`move_player_rot` (0x20), `move_player_status_only` (0x21),
`chunk_batch_received` (0x0B), `client_command` (0x0C), `client_tick_end`
(0x0D), `client_information` (0x0E), `container_click` (0x12), `keep_alive`
(0x1C), `ping_request` (0x26), `player_abilities` (0x28), `player_action` (0x29),
`player_command` (0x2A), `player_input` (0x2B), `player_loaded` (0x2C),
`pong` (0x2D), `set_carried_item` (0x36),
`set_creative_mode_slot` (0x39), `use_item_on` (0x42), `use_item` (0x43),
`attack` (0x01), `punch` (0x2E), `chat` (0x09), `chat_command` (0x07) и
`chat_command_signed` (0x08, читается только текст команды);
неизвестные пакеты логируются и игнорируются. Keep-alive отправляется
каждые 10 с, таймаут ответа 15 с. Чат рассылается как `system_chat` (0x7C):
Text Component (NBT String Tag) + overlay=false.

### Чанки и освещение (26.3)

Мир генерируется процедурно (`mc-world`): 24 секции (Y −64…319), bedrock на
−64, рельеф из fBm-шума (континенты, холмы/горы до ~170, океаны с водой до
Y=62, пляжи, 8 биомов, дуб/берёза/ель). Все блоки секции кодируются
палитровым контейнером: BPE=0 для однородной секции (VarInt глобального
ID), иначе косвенная палитра BPE 4…8 (префиксный массив ID + long-массив
без префикса длины, упаковка LSB-first, без пересечения long). Биомы —
контейнер из 64 записей (4×4×4), сейчас всегда single-valued (`BPE=0`,
VarInt индекса биома). Block entities пусты.

- Heightmaps: типы 1, 5, 4; 9 бит на колонку (значение = Y − (−64) + 1),
  7 значений на long, 37 long.
- Блоки в секции: `block_count` (short), `fluid_count` (short), контейнер
  блоков, контейнер биомов.
- Light Data 26.3: четыре `BitSet` кодируются как **byte array**
  (`VarInt` длина + little-endian байты `BitSet.toByteArray()`), а не как
  массив long. Бит 0 — секция под миром, бит s+1 — секция s (0…23), бит 25 —
  над миром. `sky_mask` содержит секции с массивом 2048 байт (смешанное
  освещение), `empty_sky_mask` — полностью тёмные секции; полностью
  освещённые секции можно не указывать (клиент по умолчанию считает их
  светлыми 15). `block_mask` пуст, `empty_block_mask` = 26 бит (`ff ff ff 03`).
  Скай-свет считается по колонкам: 15 выше верхнего непрозрачного блока
  (листва и вода прозрачны), 0 ниже. Порядок нибблов: x быстрее z, y
  медленнее; чётный индекс — младший ниббл.

### Видимость игроков (Java)

- `Player Info Update` (0x47) с маской `0xFF` (Add Player, Initialize Chat
  без данных, Game Mode, Listed, Latency, Display Name отсутствует,
  Priority 0, Hat true) добавляет игрока в таб-лист.
- `Add Entity` (0x01): Entity ID VarInt, UUID, Type VarInt (159 —
  `minecraft:player`), X/Y/Z double, Velocity LpVec3 (0x00), Pitch/Yaw/
  HeadYaw Angle (byte = `floor(deg·256/360)`), Data VarInt 0.
- `Entity Position Sync` (0x23): entity ID, path type 0 (linear), X/Y/Z
  double, Yaw/Pitch float, On Ground bool. Для поворота головы отдельно
  `Rotate Head` (0x55): entity ID + Angle.
- `Remove Entities` (0x4E) и `Player Info Remove` (0x46) — при выходе.
- `Set Center Chunk` (0x60) + `Forget Level Chunk` (0x26, порядок полей Z,
  затем X) + новый chunk batch при переходе игрока в другой чанк.

### Ломание блоков и дроп (Java)

- Serverbound `player_action` (0x29): Status VarInt, Location Position (i64),
  Face byte, Sequence VarInt. Status в 26.3: `0` = Start Destroy Block,
  `1` = Change Destroy Direction, `2` = Abort Destroy Block, `3` = Stop Destroy
  Block, `4` = Drop All Items (`Ctrl+Q`), `5` = Drop Item (`Q`), `6` = Release
  Use Item, `7` = Swap Item With Offhand, `8` = Stab. Creative ломает блок на
  `0`, survival — на `3`; `1` и `2` блок не ломают.
- Сервер проверяет расстояние (≤8 блоков от позиции игрока), запрещает
  air/water/bedrock; успешное ломание меняет override блока на air,
  инвалидирует кэш чанка и рассылает всем Java-сессиям `Block Update` (0x08:
  Position, Block State VarInt=0). Для block action (`0`–`3`) с ненулевым
  sequence отправляется `Block Changed Ack` (0x04: sequence VarInt); при
  отказе клиенту-инициатору возвращается `Block Update` с исходным состоянием.
- Дроп: `Add Entity` (0x01) с Type 72 (`minecraft:item`), позицией центра
  блока и UUID, затем `Set Entity Data` (0x65): Entity ID, metadata index 8
  (Item), serializer ID 7 (`ItemStack`), Slot (`count`, `item_id`,
  `+components=0`, `-components=0`), terminator `0xFF`. Item ID берутся из
  `minecraft:item` 26.3 (`vanilla_data.rs`), например stone→cobblestone (62),
  grass_block→dirt (55), oak_log→oak_log (163).

### Инвентарь, подбор предметов и установка блоков (Java)

- Окно игрока — window ID 0, 46 слотов: 0 — крафт-выход, 1–4 — сетка 2×2,
  5–8 — броня, 9–35 — основной инвентарь, 36–44 — hotbar, 45 — offhand.
  `Set Container Content` (0x12): Window ID VarInt, State ID VarInt,
  Prefixed Array слотов, Carried Item Slot. `Set Container Slot` (0x14):
  Window ID, State ID, Slot Short, Slot Data.
- Slot Data 26.3 (структурные компоненты): Item Count VarInt (0 = пусто);
  если >0: Item ID VarInt, число добавляемых компонентов VarInt (у нас 0),
  число удаляемых компонентов VarInt (0). Для готовых блоков компонентов нет.
- `Set Carried Item` (0x36): Slot Short 0–8 — сервер запоминает выбранный
  слот hotbar. `Set Creative Mode Slot` (0x39): Slot Short, Slot Data —
  creative-клиент кладёт предмет в слот 0–45; `slot = -1` означает выброс
  предмета из creative-инвентаря (сервер спавнит item-сущность с задержкой
  подбора 2 с, сам инвентарь не меняется). Стеки с ненулевыми components не
  поддерживаются.
- `Click Container` (0x12, serverbound): Window ID VarInt, State ID VarInt,
  Slot Short, Button Byte, Mode VarInt, Prefixed Array(128) изменённых слотов
  (`Slot Short` + `Hashed Slot`) и `Hashed Slot` предмета на курсоре.
  `Hashed Slot`: `has_item` Bool; если true — Item ID VarInt, Count VarInt,
  Prefixed Array добавленных компонентов (`data_component_type` VarInt +
  CRC32C Int) и Prefixed Array ID удалённых компонентов. Сервер разбирает
  заголовок и корректно пропускает hashed-слоты; обрабатывается window 0,
  mode 4 (клавиша выброса): button 0 — выбросить 1 предмет из слота 0–45,
  button 1 (`Ctrl+Q`) — весь стак. Остальные режимы/окна/слоты пока
  игнорируются.
- `Use Item On` (0x42): Hand VarInt (0 main, 1 offhand), Location Position,
  Face VarInt (0:-Y, 1:+Y, 2:-Z, 3:+Z, 4:-X, 5:+X), Cursor X/Y/Z Float,
  Inside Block Bool, World Border Hit Bool, Sequence VarInt. Целевой блок =
  Location + смещение Face; установка разрешена в air/water, если кликнут
  не air/water, цель в пределах 6 блоков, не пересекает AABB игрока, а
  предмет из выбранного слота отображается в канонический блок
  (`placeable_block_for_item`). Сервер меняет `World`, рассылает
  `Block Update` всем Java-сессиям, в survival уменьшает count на 1 и шлёт
  `Set Container Slot`, в creative не расходует; sequence подтверждается
  `Block Changed Ack` (0x04). При отказе инициатору шлётся `Block Update`
  с текущим состоянием цели.
- Дроп хранится в `ServerState` (entity ID, UUID, item_id, count, позиция,
  время спавна). Подбор выполняется тиком сессии раз в 100 мс: предмет
  старше 500 мс и в радиусе 2.5 блоков (сначала ближайший, при наличии места
  в инвентаре) атомарно удаляется из реестра, всем рассылается
  `Remove Entities` (0x4E), а владельцу — `Set Container Slot` для
  изменившихся слотов (существующие стеки того же item_id пополняются до 64,
  затем занимаются пустые слоты hotbar 36–44, потом 9–35). Новым игрокам при
  входе отправляются `Add Entity`/`Set Entity Data` всех текущих дропов.

### Мобы (Java)

- Состояние мобов живёт в памяти `mc-server/src/mobs.rs` (`MobManager` в
  `ServerState`), авторитетный тик — 20 TPS (50 мс). При отсутствии
  онлайн-игроков все мобы удаляются. Спавн идёт раз в
  `mobs.spawn_interval_secs` в кольце 20–30 блоков от случайного игрока, на
  твёрдой поверхности (трава, земля, песок, снег, камень, гравий, песчаник),
  без проверки освещения; животные появляются в любое время суток, зомби —
  только ночью (тики 13000–22999 из 24000). Лимиты — `mobs.max_animals`
  (мирные виды) и `mobs.max_zombies`. Время суток стартует с `world.time`
  (по умолчанию 1000) и идёт 20 тиков/с; `Set Time` (0x73) отправляется при
  входе/респавне и раз в секунду (каждые 20 тиков) с часами overworld
  (0, текущее время суток, 0.0, rate 1.0) и `the_end` (1, 1000, 0.0, 1.0).
- ID типов сущностей (`vanilla_data.rs`, реестр `entity_type`): курица 26,
  корова 30, свинья 101, овца 114, зомби 154. Мобы рассылаются как
  `Add Entity` (0x01) с UUID и нулевой скоростью, движение/поворот —
  `Entity Position Sync` (0x23) + `Rotate Head` (0x55) только тем игрокам,
  у которых моб в радиусе 64 блоков; при выходе из радиуса, смерти или
  деспавне (нет игрока ближе 96 блоков) — `Remove Entities` (0x4E). После
  респавна видимость игрока сбрасывается, и мобы присылаются заново.
- Атака игрока по мобу: `Attack` (0x01) в радиусе 5 блоков и с тем же
  кулдауном 0.4 с; урон 2.0. Всем Java-сессиям шлются `Damage Event` (0x19,
  `minecraft:player_attack` = 34) и `Hurt Animation` (0x2B). Выживший моб
  получает горизонтальный импульс отталкивания от атакующего (начальная
  скорость 10 блоков/с, затухание 0.75 за тик, остановка у твёрдых блоков и
  воды) и движется по нему на сервере, рассылая `Entity Position Sync`. При
  0 HP моб удаляется, а из его позиции спавнятся item-сущности с задержкой
  подбора 500 мс: корова — говядина (1260) и кожа (1133), свинья — свинина
  (1097), овца — белая шерсть (250), курица — перо (1063) и сырая курица
  (1262), зомби — гнилая плоть (1264). ID предметов взяты из
  `minecraft:item`.
- Животные бродят в радиусе ~7 блоков от точки спавна, обходят воду и
  прыгают через препятствия; зомби преследуют ближайшего игрока в
  `survival`/`adventure` в радиусе 32 блоков, бьют раз в секунду на 3.0
  урона (`Damage Event` с `minecraft:mob_attack` = 28, cause/direct = ID
  зомби + 1, `Swing Animation` 0x7B, `Hurt Animation`, `Set Health`),
  creative/spectator-игроки не выбираются целью и не получают урон.
  Гравитация и столкновения мобов считаются через `World::block_at` с
  ограниченным кэшем колонок (`World::base_column`).

### Выбрасывание, предмет в руке и PvP (Java)

- Выбрасывание: `Player Action` (0x29) status `4` = Drop All Items
  (`Ctrl+Q`), `5` = Drop Item (`Q`) — берётся выбранный слот hotbar (main
  hand). Также работает `Click Container` (0x12) mode 4 для любого слота
  0–45 окна 0
  (в открытом инвентаре) и `Set Creative Mode Slot` (0x39) с `slot = -1` в
  creative. Из слота удаляется весь стак или 1 предмет, владельцу шлётся
  `Set Container Slot` (0x14), а item-сущность спавнится в 0.7 блока перед
  игроком по yaw с задержкой подбора 2 с (блочный дроп — 0.5 с).
- `Set Equipment` (0x68): Entity ID VarInt, затем записи `byte slot | (0x80
  если есть продолжение)` + Slot Data; слот 0 — main hand. Сервер шлёт его
  остальным игрокам при смене выбранного слота (`Set Carried Item` 0x36),
  подборе/расходе/выбросе предмета, изменении слота в creative; новичку при
  входе отправляется экипировка уже онлайн игроков.
- PvP: `Attack` (serverbound 0x01, Entity ID VarInt) принимается для игрока в
  радиусе 5 блоков (spectator не атакует, creative/spectator цели
  неуязвимы), урон 2.0 с кулдауном 0.4 с. Здоровье хранится на сервере
  (20 HP, `Set Health` 0x6A владельцу). Пакеты:
  - `Damage Event` (0x19): Entity ID, Source Type ID VarInt (`damage_type`
    `minecraft:player_attack` = 34), Source Cause/Direct = entity ID + 1
    (0 — отсутствует), Prefixed Optional позиции (bool false у нас).
  - `Hurt Animation` (0x2B): Entity ID, Yaw Float.
  - `Swing Animation` (0x7B): Entity ID, Hand VarInt (0 main), Animation Type
    VarInt (1 = Whack), Duration VarInt (6); `Punch` (serverbound 0x2E, без
    полей) и успешный `Attack` рассылаются остальным с дедупликацией 100 мс.
  - `Combat Death` (0x45): Player ID VarInt, Message Text Component (NBT
    TAG_String); дополнительно рассылается системное сообщение чата.
  - `Respawn` (0x54): Dimension Type VarInt (0 overworld), Dimension Name
    Identifier, Hashed seed Long, Game mode VarInt, Previous Game mode VarInt
    (0 = нет), Is Debug Bool, Is Flat Bool, Has death location Bool (false),
    Portal cooldown VarInt, Sea level VarInt, Data kept Byte (0). После него
    сервер шлёт `Set Player Position` на спавн, default spawn, difficulty,
    experience, health 20, abilities, выбранный слот, содержимое инвентаря,
    время и новый chunk batch.
- `Client Command` (0x0C) action `0` = Perform respawn; сервер обрабатывает
  его только при здоровье ≤ 0.

### Block states 26.3

Канонические ID default-состояний: air=0, stone=1, grass_block=9,
dirt=10, bedrock=88, water=89, lava=105, sand=121, gravel=127,
cobblestone=14, oak_planks=15, glass=661, short_grass=2363.
`minecraft:plains` — индекс 41 в `worldgen/biome`, `overworld` — индекс 0 в
`dimension_type`.

## Bedrock: RakNet offline discovery

UDP, big-endian. Магия RakNet:

```
00 ff ff 00 fe fe fe fe fd fd fd fd 12 34 56 78
```

`Unconnected Ping`, id `0x01`, ровно 33 байта:

```
u8   id = 0x01
u64  time (client uptime ms)
u8[16] magic
u64  client_guid
```

`Unconnected Pong`, id `0x1c`:

```
u8   id = 0x1c
u64  ping_time (эхо time из запроса)
u64  server_guid
u8[16] magic
u16  motd_len (BE)
u8[] motd (UTF-8, <= 65535 байт)
```

Строка MOTD — поля через `;` с завершающей `;`:

```
MCPE;<motd1>;<protocol>;<version>;<online>;<max>;<server_id>;<motd2>;<gamemode>;<numeric>;<port_v4>;<port_v6>;
```

Для 1.26.70: `protocol=2259`, `version=1.26.70`; `server_id` совпадает с
`server_guid` из pong. Символы `;`, CR/LF и NUL в пользовательских полях
заменяются пробелом. `port_v4`/`port_v6` — фактический локальный UDP-порт
листенера.

## Bedrock 1.26.70 (protocol 2259): транспорт и login

- RakNet: offline handshake (0x05→0x06, 0x07→0x08), ConnectionRequest
  (0x09) → ConnectionRequestAccepted (0x10, 20 системных адресов),
  NewIncomingConnection (0x13), датаграммы `0x84 | seq(u24 LE)` с кадрами
  (reliability 3 = reliable ordered, message/order индексы u24 LE, split
  count/id/index BE), ACK `0xC0` / NACK `0xA0` (count u16 BE + записи
  range/single), MTU до 1492, ретрансмиссия каждые 250 мс.
- Батч Bedrock в RakNet payload: первый байт `0xFE`; при включённом сжатии
  далее маркер `0x00` (raw DEFLATE, без zlib-заголовка) или `0xFF`
  (несжатый, если батч меньше порога), затем записи `varuint32 length +
  packet`. Заголовок пакета — VarUInt (id в младших 10 битах).
- Шифрование (после ServerToClientHandshake): AES-256-CTR, ключ =
  `SHA-256(salt || ECDH_X(P-384))`, IV = `key[0..12] || 00 00 00 02`,
  непрерывный поток на направление; к данным после `0xFE` добавляется
  8-байтовый checksum `SHA-256(counter_le_u64 || data || key)[0..8]`,
  затем весь блок (без `0xFE`) XOR-ится потоком. Счётчики свои для каждого
  направления.
- ServerToClientHandshake JWT: header `{"alg":"ES384","x5u":
  base64(DER SPKI)}`, payload `{"salt": base64(16 байт)}`, подпись ES384
  (r||s 48+48 байт), base64url без padding. Клиентский публичный ключ
  извлекается из Login-цепочки (`cpk` OIDC-токена, `identityPublicKey`
  или `x5u` первого JWT); подписи в offline-режиме не проверяются.
- Login: `int32 BE protocol`, строка `ConnectionRequest` (внутри:
  `int32 LE chain_len`, JSON цепочки, `int32 LE raw_len`, JWT client data).
- Пакеты: RequestNetworkSettings (193, BE int32) → NetworkSettings (143,
  threshold u16 LE, algorithm u16 LE=0, throttle поля, u8 SCTP recovery) →
  Login (1) → ServerToClientHandshake (3) → ClientToServerHandshake (4) →
  PlayStatus (2, LoginSuccess=0, BE int32) → ResourcePacksInfo (6) →
  ResourcePackClientResponse (8) → ResourcePackStack (7) → ответ клиента.
  Поля и порядок взяты из официальных JSON-схем Mojang 1.26.70 (2259).

Следующие пакеты RakNet (Open Connection Request 1/2, Connection Request,
New Incoming Connection, Connected Ping/Pong, надёжность/ACK) реализованы
в `mc-proto-bedrock/src/session.rs`; discovery — в `raknet.rs`.
