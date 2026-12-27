# One-time modular migration — repository installation

**Не загружать полный snapshot в старый ZIP auto-applier.** Сохраняем Git history, GitHub Secrets, настройки Cloudflare и MacBook. Не включаем миграцию базы или deploy автоматически.

## For repository maintainer
1. Сделать резервную копию / tag текущего main. Проверить, что нет ожидающих старых накопительных ZIP и изменений после отправленного `spector-backend-main 3.zip`. Если есть — остановиться, дать интегратору свежий ZIP.
2. Распаковать новый полный ZIP вне клонированного репозитория. Каталог `spector-backend-modular-baseline-v1/` — источник, путь ниже заменить реальным. В отдельном чистом Git checkout (main3) создать ветку `integration/modular-v1`. Не удалять старый main и не force-push.
3. В корне старого checkout выполнить:
   ```sh
   git checkout -b integration/modular-v1
   python3 /path/to/spector-backend-modular-baseline-v1/platform/tools/install_modular_snapshot.py "$PWD"
   python3 /path/to/spector-backend-modular-baseline-v1/platform/tools/install_modular_snapshot.py "$PWD" --apply
   git add -A
   git diff --cached --stat
   cargo check --locked --workspace --all-targets
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   cargo test --locked -p spector-simulation --example marketplace_price_ablation
   (cd labs/spector-mobility-lab && npm run check)
   python3 platform/tests/test_modular_update.py
   git commit -m "Spector modular architecture 1.0"
   git push -u origin integration/modular-v1
   ```
   Installer checks clean state, exact tracked inventory and every source hash. Does not push or deploy; removes only verified obsolete tracked paths, never local secrets. Any mismatch must be reconciled rather than forced.
4. Review PR and ensure shared change set is authorized; include **both updated workflows**. On GitHub run CI with disposable databases, including main backend and separate `spector_lab_test`. Merge only after verification. Set branch protection appropriate to direct ZIP upload workflow or replace it with a reviewed PR strategy. If push permission restricted, no force/rebase. No databases/migrations were executed in the supplied environment. After merge, run existing deploy workflow manually with `verify_only=true`; authorize actual sandbox deployment separately.
5. Send the same full snapshot and prompt to both other dev chats (Core and Maps); use future Git snapshots after each integration, not the pre-migration archive.

Native app APIs and binary crate names unchanged. Existing actual .env secrets and main database remain outside source package. Lab private backend must use dedicated `spector_lab` DB and loopback only; use SQL in `labs/spector-lab/db`, do not run in main DB. The migration moves primary DB SQL files without modifying existing migration bytes, and incorporates pending Core migrations 0013–0018; apply only via existing authorized deployment migration flow after disposable DB tests.
