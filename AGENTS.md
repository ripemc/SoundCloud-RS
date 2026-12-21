# AGENTS.md — техническая карта SoundCloud RS 0.1.1

Этот файл — единая техническая точка входа для разработчиков и AI-агентов. В нём описано текущее состояние версии **0.1.1**: архитектура, функционал, инварианты, сборка, тесты и правила сопровождения. Пользовательское описание возможностей находится в `README.md`, патчноуты — в `CHANGELOG.md`, политика безопасности — в `SECURITY.md`.

## Разработка 0.1.1

Ветка `feature/0.1.1` локальная. Не публиковать, не создавать тег или релиз без отдельного указания. В тестах использовать временный SC_DATA_DIR с warp=false, bypass=false. Сохранить настройки сборки по умолчанию.
- `src/update.rs` читает GitHub Releases без учётных данных SoundCloud. При выборе WARP нужен активный туннель. Для загрузчика запрещён автоматический переход на прямое подключение. Запрос проверки при старте и каждые 6 часов.
- `src/app/updates.rs` отвечает за уведомления и перенос очереди через одноразовый файл DPAPI. При ошибке запуска восстанавливаем EXE. После успешного запуска старый файл удаляет новый процесс. При аварии до восстановления очереди проверить файл .sc-*.old рядом с EXE.
- Будущая ручная упаковка на доверенной машине в PowerShell 7 через `./package.ps1 -SignUpdate`. Загрузчику нужны версионный portable.exe и соответствующий portable.exe.sig в стабильном релизе с тегом vX.Y.Z. Описание релиза показывается как текст. Версия 0.1.0 ещё не умеет обновляться.
- Публичный ключ в assets/update-p256.pub. Закрытый ключ создан однократно scripts/sign-update.ps1 и зашифрован DPAPI в %LOCALAPPDATA%/SoundCloudRS-Signing. Не копировать в checkout, CI, логи и релизы. Утрата ключа или профиля Windows потребует ручной переустановки с новым ключом. Не запускать -Initialize повторно.
- Проверка local_update_swap заменяет только одноразовую копию тестового EXE с именем swap-test.exe в изолированном профиле с маркером isolated-test. Не запускать в обычном каталоге приложения.

## 1. Кратко о проекте

- **SoundCloud RS** — неофициальный нативный десктопный клиент SoundCloud для Windows на Rust.
- Интерфейс: `egui` 0.37 + собственный цикл окна на `winit`/`egui-winit`; рендереры Direct3D 11 (по умолчанию), OpenGL/Glow (резерв) и Vulkan 1.3 (опция).
- Звук: `rodio` + декодеры; прогрессивный MP3, при необходимости HLS (MP3 / AAC fMP4), дисковый кэш.
- Сеть: `reqwest` + Tokio; локальный loopback-прокси для DPI-совместимости, встроенный Cloudflare WARP (`wgproxyrs`), проверка ключевых узлов.
- Вход: встроенное окно WebView2, вставка токена, экспериментальный внешний OAuth с пользовательской регистрацией `SC_OAUTH_CONFIG`.
- Секреты (сессия, WARP, быстрый снимок лайков) шифруются Windows DPAPI; телеметрии нет.
- Платформа: Windows x64, Rust edition 2024, один исполняемый файл `soundcloud-rs.exe`.
- Текущая версия в `Cargo.toml`: **0.1.1**.

## 2. Быстрые команды

Все команды запускаются из корня репозитория.

```powershell
# Сборка (build.cmd подключает окружение MSVC Build Tools)
.\build.cmd build
.\build.cmd build --release

# Обязательные тесты
.\build.cmd test --release

# Диагностика без GUI
.\target\release\soundcloud-rs.exe --smoke          # API, client_id, поиск, поток
.\target\release\soundcloud-rs.exe --net-check      # ключевые узлы через фактический путь приложения
.\target\release\soundcloud-rs.exe --warp-check     # регистрация/скан/туннель/HTTP через WARP
.\target\release\soundcloud-rs.exe --route settings # открыть экран: home, home-popular, home-recs, home-for-you, search, likes, playlists, my-tracks, queue, settings, login, search:<q>, artists:<q>, playlist:<id>, track:<id>, user:<id>
.\target\release\soundcloud-rs.exe --open-login
.\target\release\soundcloud-rs.exe --login-test     # внешний OAuth; нужен SC_OAUTH_CONFIG
.\target\release\soundcloud-rs.exe --import-token <файл>
.\target\release\soundcloud-rs.exe --ff-cookie-test # отдельная импортная диагностика Firefox

# Принудительный выбор рендерера
.\target\release\soundcloud-rs.exe --d3d11
.\target\release\soundcloud-rs.exe --glow
.\target\release\soundcloud-rs.exe --vulkan

# Упаковка в release/
.\package.ps1

# Обновление версии и патчноута
.\scripts\bump-version.ps1 patch -Commit -Tag
```

Полезные переменные окружения:

- `SC_DATA_DIR=<папка>` — отдельная папка данных, минуя `storage.txt` и первый диалог. Использовать для изолированных тестов.
- `SC_OAUTH_CONFIG=<путь>` — личный JSON-файл регистрации OAuth вне репозитория (см. раздел «Вход»).
- `SC_ANON=1`, `SC_WARP=1` — режимы `--smoke` без сессии / с WARP.
- `SC_SKIP_GL_WARM=1` — отключить предварительный прогрев кэша шейдеров NVIDIA OpenGL.

## 3. Требования к сборке

- Windows 10/11 x64, MSVC Build Tools 2022, Rust stable (edition 2024).
- Windows SDK с `fxc.exe`: `build.rs` компилирует `assets/player.hlsl` в `OUT_DIR/vs.cso` и `ps.cso`.
- `build.rs` также компилирует `assets/player.wgsl` в SPIR-V через `naga` (для Vulkan).
- `build.cmd` вызывает `vcvars64.bat`. Без MSVC и `fxc.exe` сборка невозможна.
- Зависимости перечислены в `Cargo.toml`; release-профиль использует `lto = "thin"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`.

## 4. Структура репозитория

### Корень

- `Cargo.toml`, `Cargo.lock` — зависимости, версия, feature-флаги (`playback-bench`, `vulkan-default`, `vulkan-mailbox`).
- `build.rs` — компиляция шейдеров (`fxc`, `naga`), Windows-ресурсы, версия/`SC_BUILD_ID`.
- `build.cmd` — запуск Cargo в окружении MSVC.
- `package.ps1` — сборка `release/SoundCloudRS/`, portable exe, zip, `version.txt`.
- `scripts/bump-version.ps1` — изменение версии, `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, опционально коммит и тег.
- `assets/` — шрифты Golos Text/Inter/Phosphor, иконки, `player.hlsl`, `player.wgsl`, `player.manifest`.
- `tools/` — диагностические и измерительные скрипты (память, рендереры, прокрутка, воспроизведение, `test-like-target.cjs`).
- `README.md`, `AGENTS.md`, `CHANGELOG.md`, `SECURITY.md`, `LICENSE`.

### `src/`

| Файл | Ответственность |
|---|---|
| `main.rs` | Точка входа, CLI-флаги, выбор рендерера и fallback, прогрев кэша шейдеров NVIDIA, запуск GUI/диагностики |
| `native.rs` | Нативный цикл окна `winit`: ввод, фокус, расписание кадров, фоновая отрисовка, сворачивание, D3D 11 suspend/resume |
| `d3d.rs` | Рендерер Direct3D 11: swap chain, буферы геометрии, текстуры, snapshot/resume |
| `vulkan.rs` | Альтернативный рендерер Vulkan 1.3 (dynamic rendering), swapchain, синхронизация, SPIR-V |
| `window_style.rs` | Оформление окна Windows: снятие системной рамки/тени, скругление углов DWM |
| `theme.rs`, `theme/system_fonts.rs` | Цвета, шрифты, стили egui; ленивое подключение системных шрифтов через `skrifa` |
| `icons.rs` | Пиктограммы Phosphor |
| `model.rs` | Модели `Track`, `User`, `Playlist`, `Me`, коллекции, даты, выбор обложек |
| `images.rs` | Асинхронный кэш изображений, лимиты, повторы, фоновая выгрузка холодных текстур, получение тона обложки |
| `api.rs` | HTTP-клиент SoundCloud: поиск, коллекции, лайки, плейлисты, источники аудио, подтверждение входа, `FastLikeSession` |
| `client_id.rs` | Получение и обновление публичного `client_id` SoundCloud |
| `backend.rs` | Tokio-воркер: фоновые задачи, загрузки, события в UI, отмена устаревших запросов |
| `playlist.rs` | Проверка владельца/состава плейлиста, запись `POST/PUT`, обложка JPEG/PNG |
| `audio.rs` | `AudioEngine` на `rodio`: ленивое открытие устройства, play/pause/seek/volume, освобождение устройства |
| `hls.rs` | Загрузка и сборка HLS-сегментов с откатом незавершённых частей |
| `dislikes.rs` | Локальные дизлайки, штрафы похожих треков, ранжирование |
| `paths.rs` | Папки данных, `storage.txt`, `settings.json`, кэш, миграция, атомарная запись |
| `secure.rs` | Windows DPAPI protect/unprotect |
| `auth.rs` | Модель сессии, PKCE/OAuth-обмен, refresh, запуск login-helper, разбор токена |
| `browser_login.rs` | Экспериментальный OAuth через внешний браузер и loopback callback |
| `login_helper.rs` | Встроенное WebView2-окно входа (`--login-helper`) |
| `firefox.rs` | Отдельная CLI-диагностика импорта cookie Firefox |
| `like_window.rs` | `LikeView`: скрытый WebView2 для лайков, проверка состояния, обработка проверок DataDome |
| `like_window/follow.rs` | `FollowView`: подписка/отписка через штатную кнопку страницы артиста |
| `like_window/target.js` | Определение кнопки лайка именно для выбранного трека на странице SoundCloud |
| `datadome.rs` | Валидация URL/параметров интерактивной проверки DataDome и расчёт координат ввода |
| `netcheck.rs` | Проверка 11 ключевых узлов SoundCloud/DataDome/CDN через фактический путь |
| `bypass.rs` | Локальный loopback HTTP CONNECT-прокси для сетевой совместимости DPI |
| `warp.rs` | Встроенный Cloudflare WARP: регистрация, маски, точки входа, статус |
| `clipboard.rs` | Win32-буфер обмена и опрос физического Ctrl+V |
| `shell.rs` | Поиск браузеров и открытие URL (только разрешённые OAuth-адреса) |
| `smtc.rs` | Windows System Media Transport Controls |
| `taskbar.rs` | Taskbar Thumbnail Toolbar: иконки, состояние, очередь команд, subclass WndProc |
| `bench.rs` | Инструментированные замеры памяти/событий только при feature `playback-bench` |

### `src/app/`

| Файл | Ответственность |
|---|---|
| `mod.rs` | Состояние `App`, маршруты, навигация, логика, `run_logic`/`draw`, хоткеи, настройки |
| `events.rs` | Обработка фоновых событий, контроль поколения запросов и актуальности ответов |
| `playback.rs` | Выбор и запуск треков, очередь, shuffle/repeat, отмена устаревших запросов радио |
| `rank.rs` | Ранжирование и дедупликация смешанной поисковой выдачи |
| `ui.rs` | Общая компоновка, верхняя панель, окно, общие элементы, слайдер громкости |
| `ui/home.rs` | Главная: карточки, лента, раскладка, секции |
| `ui/showcase.rs` | Карточка «Для тебя», цветовой переход, стрелки/точки, превью плейлистов |
| `ui/search.rs` | Вкладка «Все» и отдельные вкладки поиска |
| `ui/artist.rs` | Профиль артиста, альбомы, карусели, раскрытие списков |
| `ui/subscriptions.rs` | Панель подписок и новые релизы |
| `ui/playlists.rs` | Библиотека плейлистов и страница плейлиста |
| `ui/editor.rs` | Создание/редактирование плейлиста, выбор обложки, порядок треков |
| `ui/tracks.rs` | Строки треков, действия при наведении, контекстное меню |
| `ui/player.rs` | Нижняя панель плеера и шкала позиции |
| `ui/queue.rs` | Окно очереди |
| `ui/dialogs.rs` | Окна входа, настроек, проверки сети |

## 5. Поток данных и архитектура

Общий путь действия: кадр окна → `app/ui*.rs` → команда в `backend.rs` → запрос через `api.rs`/`playlist.rs` → событие в `app/events.rs` → обновление состояния `App` → следующий кадр. Воспроизведение проходит через `app/playback.rs` и `audio.rs`; загрузка изображений — через `images.rs` и `backend.rs`.

Правила:

- Сетевые вызовы не блокируют UI-поток: они выполняются в Tokio-рантайме `Backend`, результат приходит событием.
- В `app/events.rs` проверяются поколение запроса, идентификатор страницы/сессии и актуальность маршрута; устаревшие ответы не должны перезаписывать новое состояние.
- Для списков и очередей используются общие снимки данных (`Rc<Vec<...>>`/клонированные снимки), чтобы не копировать большие списки на каждом кадре.
- В `app/playback.rs` запросы радио отменяются/инвалидируются при смене трека и очистке очереди.

### Рендеринг и окно

- `main.rs` создаёт `ViewportBuilder`, затем при обычном запуске вызывает `native::run`. При ошибке D3D 11/Vulkan без явного флага приложение перезапускает себя с `--glow` (или `--d3d11`, если включён `vulkan-default`).
- `native.rs` использует один `egui_winit::State` и `Host` с `Player`. В `render`:
  - при скрытом/свёрнутом окне или в фоне выполняется только logic-pass;
  - при неактивном окне и отсутствии pointer-активности UI-проход ограничивается одним кадром в секунду (`background_deadline`);
  - при сворачивании дольше 30 секунд D3D 11 делает снимок текстур и освобождает painter/device; при возврате painter пересоздаётся, снимок и атлас шрифтов загружаются заново.
- D3D 11 — основной путь. Vulkan включается флагом `--vulkan` или feature `vulkan-default`; Vulkan требует поддержку Vulkan 1.3 и dynamic rendering. OpenGL/Glow — резервный путь через `eframe`.
- Окно безрамочное, перетаскивание и изменение размера реализованы в `draw_window_chrome`/`native.rs`; системная рамка и 1px-тень отключены в `window_style.rs`, скругление углов задаётся через DWM `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`.

### Главная и UI

- Широкая раскладка главной включается при `avail_w >= 1040 && avail_w >= avail_h * 1.2`; иначе карточки перестраиваются в один столбец (как в профиле артиста), а карусель плейлистов меняет число колонок.
- «Мне нравится» показывает треки в два столбика (при очень узкой ширине — в один), имеет `ScrollArea` с ограничением высоты и кнопку «Показать более» (увеличивает видимое число и при необходимости запрашивает следующую страницу `likes`).
- Карточки разделов открываются кликом по заголовку/свободному месту; промежутки между треками не являются зоной открытия раздела.
- «Для тебя» использует рекомендации по лайкам (несколько понравившихся треков), карусель и плавный цветовой переход (`showcase.rs`).
- Поиск (`search.rs` + `rank.rs`) загружает треки, артистов и плейлисты одновременно; вкладка «Все» строит смешанную выдачу с приоритетом точных совпадений и без дублей.
- Плейлисты редактируются в `ui/editor.rs`; запись и проверки выполняет `playlist.rs`:
  - только свои плейлисты (`owner == user.id`);
  - контроль полного состава и порядка (`original` против серверного списка — защита от параллельного изменения);
  - заголовок 1–100 символов, `public/private`;
  - обложка: чтение до 10 МБ + 1 байт, декодирование с лимитами 6000×6000 / 64 МБ, квадратный кроп 800–1200 px, JPEG quality 90.
- Горячие клавиши: настраиваемый перезапуск (по умолчанию `Ctrl+R`) и `Space` — пауза/воспроизведение (не срабатывает в полях ввода, модалках, редакторе панелей и при открытой очереди).

### Плеер и аудио

- `AudioEngine` открывает аудиоустройство при первом воспроизведении (`play_file`), освобождает при `release()`/очистке очереди.
- Громкость: `VOLUME_MIN = 0.0` (полный mute), `VOLUME_MAX = 1.0`. `volume_slider` использует шкалу 0–100: основная часть 5–100, при `≤5` плавно расширяется влево в зону 0–0.05; крайнее левое положение = `0`, счётчик показывает `0`, иконка динамика перечёркнута. Старые сохранённые значения `≤ 0.0005` мигрируют в `0`. Тесты — `app::ui::volume_tests`.
- Прогресс и повтор: `app/playback.rs` обрабатывает конец трека, repeat/shuffle, seek, очистку очереди; при временной сетевой ошибке загрузка аудио повторяется один раз. HLS пишется частями с откатом незавершённых сегментов.
- SMTC и Taskbar обновляются из `App::logic`; кнопки taskbar работают в свёрнутом окне, не активируя его.

### Лайки и подписки

Техническое описание текущей реализации:

- `LikeView` (`like_window.rs`) создаёт отдельный incognito-WebView2, скрытый вне экрана, с отключённым звуком (`--mute-audio`, блокировка `HTMLMediaElement.play`, `AudioContext.resume`). Страница трека SoundCloud получает обычную веб-сессию через cookie `oauth_token` для `.soundcloud.com`; токен не передаётся в JS, URL и логи.
- Перед кликом `target.js` проверяет, что найденная кнопка относится к запрошенному треку (origin/path/ID страницы, футер плеера или основная кнопка вне списков/рекомендаций), и что её состояние отличается от желаемого.
- Оптимизатор `WebResourceRequested` убирает медиа/декоративные ресурсы и сторонние хосты; для страниц проверки DataDome стили/изображения не блокируются. Успех фиксируется по HTTP 2xx для `PUT`/`DELETE /users/{id}/track_likes/{track}` в `WebResourceResponseReceived` и подтверждается ответом `/me/track_likes/ids`.
- Ответы 403 от DataDome обрабатываются в том же WebView2: скрытый interstitial, обновление `ddSession_datadome`, при необходимости — штатный обработчик интерактивной проверки (`datadome.rs`, WebView2 CDP) или ручное окно. `datadome.rs` валидирует допустимые HTTPS-хосты/пути проверки и рассчитывает параметры ввода; внешние сервисы не используются. Мост принимает результат только с доверенных хостов проверки, валидирует `datadome` cookie и ставит её для `.soundcloud.com`; сырые cookie/токены не логируются.
- Быстрый путь: после успешного `PUT`/`DELETE` в WebView2 `LikeView` сохраняет снимок браузерной сессии (`FastLikeSession`: XHR-заголовки, URL-параметры, cookie `api-v2.soundcloud.com`, `x-datadome-clientid`, `updated_at`; OAuth-токен не хранится). Снимок шифруется DPAPI в `<data>/fast_like.bin` (magic `SCFL` + JSON) и загружается при старте. `Backend::like` сначала проверяет фактическое состояние (`has_like`), затем пробует `try_fast_like` через `reqwest`; при 2xx обновляет cookie `datadome` из `x-set-cookie` и подтверждает состояние, при ошибке/401/403 очищает снимок и откатывается на WebView2.
- `FollowView` (`like_window/follow.rs`) аналогично открывает страницу артиста в скрытом WebView2 и нажимает штатную `.sc-button-follow.sc-button-primary` только при несовпадении состояния; прямой API подписки не используется. После успеха обновляются `following_ids`/`subscriptions`.
- Живые операции с аккаунтом выполнять только с явного согласования и в отдельном `SC_DATA_DIR`, не оставляя изменений в аккаунте.

### Вход и сессия

- `Session` (`auth.rs`) хранится в `session.bin` (magic `SCR1` + DPAPI-шифрованный JSON), поля: `access_token`, `paired` (legacy), `browser_client`, `refresh_token`, `expires_at`, `user`. `zeroize` очищает токены в памяти.
- `refresh_session` использует `refresh_token`, если `expires_at - 90 <= now`; для OAuth-сессии с `browser_client` требуется `SC_OAUTH_CONFIG` с тем же `client_id` и `client_secret`.
- Встроенный вход: `auth::run_login_helper` запускает этот же exe с `--login-helper --url <authorize-url> --out <json>`, окно WebView2 перехватывает OAuth callback и возвращает код/state; обмен кода идёт с PKCE. Проверка profile — через `ApiClient::verify_login` (`GET /me` внутреннего API и сверка ID с публичным API).
- Внешний OAuth (`browser_login.rs`): `SC_OAUTH_CONFIG` — JSON с `client_id`, `client_secret`, `redirect_uri`. Разрешён только `http://127.0.0.1:<1024..65535>/callback`; state 32 байта, PKCE S256, локальный TCP-сервер принимает только корректный `GET /callback?...`, таймаут 600 с. После обмена проверяются публичный `/me` и внутренний `/me`, ID должны совпасть. Файл с секретом не входит в репозиторий и не должен распространяться вместе с приложением.
- Вставка токена (`session_from_input`/`parse_token_input`) принимает raw `oauth_token`, JSON или фрагмент Cookie; после проверки сохраняется в DPAPI.

### Сеть

- `ApiClient` использует `reqwest` (native-tls), timeout 45 с, connect timeout 12 с. При `settings.bypass` поднимается локальный loopback-прокси (`bypass.rs`), при `settings.warp` — `WarpManager` (`warp.rs`); запросы идут через выбранный путь. WARP — userspace WireGuard + smoltcp, без TUN-драйвера и прав администратора.
- Прокси/API разрешают только доверенные хосты SoundCloud/CDN и хосты проверки DataDome; редиректы проверяются (`is_trusted_host`). `bounded_body` ограничивает размер ответов.
- Обложки: зеркала `i1..i4.sndcdn.com` при недоступности основного хоста; кэш изображений ограничивает число одновременных загрузок, размер кэша и число неудачных URL.
- `netcheck.rs` проверяет 11 ключевых адресов через фактический путь приложения и отображает статус/задержку; при старте может открыть окно проверки подключения.
- `--route` и диагностические флаги не требуют GUI; для проверок без сети задавайте `warp=false`, `bypass=false` и отдельный `SC_DATA_DIR`.

### Память и производительность

- Принудительная периодическая очистка working set (`SetProcessWorkingSetSize`/`EmptyWorkingSet`) **не используется** и не должна возвращаться: она вызывает page faults и рывки. `memory.rs` из прежней архитектуры удалён.
- Вместо этого:
  - ограниченные кэши изображений (`images.rs`: `MAX_PENDING`, `MAX_TEXTURES`, `MAX_FAILURES`, выгрузка холодных текстур в фоне);
  - D3D 11 suspend после 30 с сворачивания с восстановлением текстур;
  - ограничение фоновой отрисовки до 1 кадра/с;
  - ограниченные параллельные загрузки и объёмы данных;
  - `AudioEngine` освобождает устройство при простое/очистке очереди.
- Для замеров использовать `tools/measure-memory.ps1`, `tools/working-set.py`, `tools/compare-renderers.py`, `tools/compare-ui.ps1`; feature `playback-bench` включает семплирование памяти только для инструментированных сборок (`bench.rs`).

### Данные и пути

- Указатель папки данных: `%LOCALAPPDATA%\SoundCloudRS\storage.txt`; по умолчанию `C:\SoundCloud`; переопределение — `SC_DATA_DIR`.
- В папке данных: `settings.json`, `session.bin`, `fast_like.bin`, `warp.bin`, `dislikes.json`, `cache/audio/`, `cache/images/`, `webview/` (профиль входа), временный `login-result.<nonce>.json`; `device-id` — остаток прежнего входа, не используется.
- `settings.json`: `top_height`, `player_height`, `volume`, `cache_limit_mb`, `client_id`, `client_id_at`, `start_page`, `bypass`, `warp`, `restart_hotkey`. Значения ограничиваются при загрузке; запись атомарная (`paths::atomic_write`).

## 6. Тесты и проверки

- Основной обязательный набор: `.\build.cmd test --release` (число тестов см. в отчёте Cargo, отдельные интеграционные тесты помечены `#[ignore]`).
- Тесты модульные, лежат рядом с кодом под `#[cfg(test)]`: `api`, `app` (события, воспроизведение, рейтинг, горячие клавиши, слайдер громкости), `native`, `memory`-политика (через `bench`/измерения), `images`, `playlist`, `netcheck`, `like_window` (`target.js` — отдельно `node tools/test-like-target.cjs`), `paths`, `dislikes`, `warp` и др.
- Для UI-проверок и замеров есть `tools/compare-ui.ps1`, `tools/scroll.ps1`, `tools/sample-playback.ps1`, `tools/replay.ps1`.
- Тесты и живые проверки не должны изменять реальный аккаунт без явного разрешения. Для тестового профиля используйте временный `SC_DATA_DIR`, `warp=false`, `bypass=false`; не запускайте автоматические тесты с пользовательской папкой `C:\SoundCloud`.

## 7. Версии и релиз

Схема версий:

- **0.1.0** — первый публичный релиз (реализованный функционал описан в `README.md` и здесь).
- **0.1.1+** — патч-релизы: исправления и небольшие улучшения без крупных изменений; патчноуты в `CHANGELOG.md`.
- При обновлении Cargo.lock сверить THIRD_PARTY_LICENSES.md с cargo metadata для x86_64-pc-windows-msvc и лицензиями шрифтов.

Порядок выпуска:

1. Обновить версию, Cargo.lock, документацию и CHANGELOG.md.
2. Запустить `cargo fmt --check`, `node tools/test-like-target.cjs` и `.\scripts\public-build.ps1 test` с временным SC_DATA_DIR, warp=false и bypass=false. Проверки реального аккаунта требуют отдельного согласования.
3. Проверить индекс, закоммитить и выполнить `.\package.ps1` из чистой рабочей копии. Обычная сборка через build.cmd может содержать локальные пути. Публичная сборка использует remap-path-prefix для всего графа зависимостей.
4. Проверить version.txt, содержимое архива, SHA256SUMS.txt и запуск EXE. scripts/check-public.ps1 ищет известные пути, ключи и приватные файлы. Проверка эвристическая, перед выпуском просмотреть файлы вручную.
5. Поставить аннотированный тег vX.Y.Z. Публиковать только версионный EXE, ZIP и SHA256SUMS.txt после отдельного решения владельца. В Windows CI нет шага публикации.

## 8. Инварианты и правила для изменений

- Не добавлять телеметрию, аналитику, crash reporting и внешние сервисы проверки; не логировать токены, cookie, заголовки авторизации и содержимое `fast_like.bin`/`session.bin`/`warp.bin`.
- Не коммитить `SC_OAUTH_CONFIG`, `client_secret`, пользовательские данные, кэш, `target/`, `release/` и временные профили.
- Сохранять единый portable exe и Windows-only архитектуру; не добавлять внешние sidecar-процессы для лайков/входа.
- Сохранять стек рендеринга: Direct3D 11 по умолчанию, OpenGL/Glow как резерв, Vulkan как опция; при изменении шейдеров обновлять `assets/player.hlsl` и `assets/player.wgsl` и проверять сборку `fxc.exe`/`naga`.
- Не возвращать принудительный trim working set; снижать память только ограничением кэшей, освобождением GPU/аудио-ресурсов и фоновой отрисовкой.
- Не ослаблять проверки `playlist.rs` (владелец, полный состав, порядок, размеры/лимиты обложки), `browser_login.rs` (loopback, state, PKCE, сверка ID), `api.rs` (доверенные хосты, размеры ответов).
- В лайках/подписках сохранять штатный сценарий WebView2, проверку соответствия кнопки треку, подтверждение по HTTP и `/me/track_likes/ids`, ограничение внешних проверок доверенными хостами; описывать работу технически и нейтрально.
- При добавлении сетевых запросов к SoundCloud помнить о loopback-прокси и списке доверенных хостов; для новых доверенных хостов обновлять `is_trusted_host`.
- После изменений обновлять `AGENTS.md` и `CHANGELOG.md`; не восстанавливать старую историю версий из прежней нумерации.
