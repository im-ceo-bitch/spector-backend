# Spector Modular Development Standard 1.0
**27 December 2026 · authoritative development topology · sandbox-first**

## Единственный источник истины
Базовый снапшот: актуальный `spector-backend-main 3.zip` (содержал MAPS-17), дополненный проверенными исходниками CORE-07.1 и LAB-01–06 + LAB-M01 foundation. Не применять старые ZIP поверх этого снапшота. Один Git-репозиторий, один Cargo Workspace, один lockfile, прежние имена Rust-пакетов и сетевые контракты. Отдельные папки — границы изменения исходников, **не** независимые сервисы или три базы данных. Sandbox не переключается автоматически в production.

| Владелец | Разрешённая область | Состав |
|---|---|---|
| Core | `core/**` | demand, dispatch, fleet, trip, pricing, enterprise, mobility; domain fixtures/docs/tools |
| Maps | `maps/**` | map-data, road-graph, routing, route-matrix, geocoding, maps-delivery, telemetry, traffic, ETA; maps fixtures/docs/tools |
| Lab | `labs/**` | simulation, lab worker/API/database schema, Mobility Lab web, synthetic scenarios, reports, scripts |
| Platform (согласованная интеграция, не самостоятельный продукт) | `platform/**`, корневые конфигурации, `.github/**`, оставшиеся `docs/` `scripts/` `examples/` `ops/` | общие типы spector-core, API, mobile, config, storage, server, SQL migrations, tooling, CI/CD; Cargo.toml, Cargo.lock |

Если модулю нужен новый общий контракт, API handler, SQL-миграция основного backend, новая зависимость в Cargo.lock, интеграция сервера, настройка инфраструктуры — передать **Integration Request**: цель, текущая версия, изменяемые контракты, предлагаемая точная правка, миграция/compatibility, тесты, риск/rollback. Не включать такие изменения в собственный ZIP. Отдельное согласованное интеграционное изменение через обычную Git-ветку/PR. Общие Rust crates не копировать и не форкать. Существующие зависимости Core/Maps/Lab читаются через Workspace; запрет на запись в чужой каталог не запрещает импорт.

## Workflow одного крупного блока

1. Всегда получить **новый** общесистемный snapshot или checkout main после предыдущей интеграции. Зафиксировать base commit; при работе только с ZIP — создать локальный Git baseline commit после распаковки полного снапшота, без пропуска файлов.
2. Работать только внутри соответствующей папки. В одной локальной ветке с чистой исходной версией. Не переносить старые пути `crates/`, не повторять код соседнего направления.
3. Использовать Rust-toolchain 1.100.1 и текущий lockfile. Команды из корня: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`; для Lab отдельно `cargo test --locked -p spector-simulation --example marketplace_price_ablation` и `(cd labs/spector-mobility-lab && npm run check)`. Не форматировать чужие файлы: если formatter изменил вне owner, вернуть чужие пути к исходной версии и открыть запрос интеграции.
4. Запаковать только изменения относительно исходной версии. Название строго `spector-backend-update-core-<block>.zip`, `spector-backend-update-maps-<block>.zip`, `spector-backend-update-labs-<block>.zip`. Не путать полную копию репозитория, старые cumulative overlays и новые пакеты.
5. Запуск доверенного упаковщика из корня (output **вне** репозитория):
   ```sh
   python3 platform/tools/modular_update.py pack --owner maps --base BASE_COMMIT --out ../spector-backend-update-maps-18.zip
   python3 platform/tools/modular_update.py apply ../spector-backend-update-maps-18.zip
   ```
   Dry-run проверяет manifest и SHA-256. В пакетах: `update-manifest.json` + только файлы операций create/update/delete внутри owner. delete содержит before hash и after=null, не содержит payload. Для update before=SHA-256 исходных байт и after=SHA-256 новых байт. Добавление before=null. Переименование как delete+create. ZIP не меняет права доступа; новый скрипт запускать через Python/Bash. Версионные/смысловые несовместимости выявляют тесты; hash не заменяет API review.
6. GitHub Actions (после **ручной установки миграции**): сохранить ZIP в корень main как раньше, только на доверенном закрытом репозитории. Все ZIP проходят preflight в чистом checkout. Если legacy, path scope, payload hash, before hash, symlink, alias или несовместимость — **весь пакет отклоняется**. Тесты до commit. Публикация без force/rebase; если main изменился, повторить на актуальном main, не обходить проверки. Неосуществлённый ZIP остаётся видимым, удалять/заменять только после разбирательства. Рекомендуется защита main и обзор интеграционных PR; ZIP-guard не ограничивает прямые Git-записи с правами администратора. Полный deploy запускается отдельным прежним workflow после успешного apply; на MacBook только sandbox, с явным флагом включения. GitHub и Cloudflare не изменены этой поставкой.
7. Регрессии: в отчёте отдельно успешные команды, ignored тесты с причиной, незапущенные test cases, результаты sandbox. Никаких утверждений о фактическом миллионе пользователей, реальных коммерческих KPI или production readiness без доказательств.

## Миграция старой структуры
Полный ZIP — единственная исходная копия для трёх чатов; **его нельзя загрузить как auto-apply ZIP**. Он включает новые YAML, а legacy workflow специально защищал `.github/` и не удалял старые пути. Смотри `platform/docs/MIGRATION.md`. `platform/contracts/modular-migration-manifest.json` содержит проверенные SHA старого дерева и нового снапшота. `platform/archive/pre-modular-update-tools/` хранит прежние merge/guard scripts только как исторические артефакты — не запускать. Старые файлы доказательств и записи manifest в domain docs сохраняют первоначальные пути/хэши и являются историческими; это не современная инструкция поставки. Актуальная схема — здесь. Карта переноса находится в `platform/contracts/path-migration.json`.

## Параллельная разработка: дальнейшие блоки
- **Core**: продолжить CORE-07.2 / Marketplace (fresh scoped market decisions, pricing policies и guardrails). Saudi policy отдельно от универсальных Maps. Не подменять закрытую петлю фиксированным множителем. Для общих API/SQL добиваться согласованного integration PR.
- **Maps**: продолжить по MAPS Master Plan 2.0 (MAPS-17 уже в базе; прежде следующий этап аудита/проверок по поручению основателя), KSA priority и Tashkent field-test strategy. Фактические route/ETA evidence vs synthetic separated. Карта и region contracts не дублируются в Core или Lab.
- **Lab**: продолжить LAB-M02 после интеграционной приёмки (M01 open-loop ablation сохранён; RULE_DYNAMIC и MARKETPLACE ещё blocked). Использовать только действительное Core/Maps, synthetic environment не выдавать за реальные коммерческие KPI. Сохранить sandbox и отдельную Lab database.

**Ограничение:** структура предотвращает автоматические пересечения записей и обнаруживает устаревший исходник, но не исключает семантические конфликты контрактов, прямые изменения owner-файлов вручную или новые зависимости. Для них обязателен CI и согласованная интеграция.
