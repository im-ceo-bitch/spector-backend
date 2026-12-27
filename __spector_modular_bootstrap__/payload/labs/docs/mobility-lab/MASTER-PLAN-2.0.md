# Spector Mobility Lab — Master Development Plan 2.0
**26 декабря 2026 · Marketplace Intelligence expansion · план последующей разработки**

## 1. Решение и границы продукта

Mobility Lab становится контролируемой лабораторией транспортной экономики города (closed-loop market digital twin). Цель — проверять, как реальные решения Mobility Core меняют спрос, доступность транспорта, расходы водителя и вклад оператора в покрытие затрат, не просто сколько заявок алгоритм назначил. Продукт предназначен для демонстрации и последующего авторизованного пилота саудовским операторам, не для запуска реальных перевозок. Профессиональная демонстрация требует воспроизводимости, возможности проигрыша Spector и объяснения причин; не гарантируем улучшение каждого показателя.

План 2.0 расширяет утверждённый план 1.0. LAB-01–06 не переписываем и не переименовываем. Добавляем пять этапов LAB-M01–M05 между LAB-06 и полномасштабным LAB-07. Последовательность **LAB-01–06 → LAB-M01–05 → LAB-07–12**, всего 17 крупных этапов. Базовый профиль ресурсов и ограничения LAB-07 проверяем с начала M01, самый большой стресс-прогон после готовности обратных связей. Уже выполненные LAB-01–06 — основание, но не доказательство работоспособности новых механизмов.

### Что подтверждено исходниками, а что нет

Проверенные архивы: базовый backend main 2, LAB-01–06, CORE-07, MAPS-06. Исходный план 1.0 сохраняется отдельным историческим документом.

| Возможность | Состояние и действие |
|---|---|
| Rust simulation | `spector-simulation`: `engine.rs`, `twin.rs`, `spatial.rs`, `benchmark.rs`, `commercial.rs`. Существуют ограниченная поездочная симуляция, дискретные состояния машин, поток OD, app/street mix, FIFO аэропорта, начальные offline, случайные отказы/отмены, коммерческий ledger. |
| LAB-02/03/04 | Синтетические пресеты, неизменяемая история exogenous demand по фазам, локальные/прикреплённые матрицы; пока **нет** эндогенной эластичности спроса, выхода/ухода водителей по заработку, динамической перестановки свободного флота по рекомендации и рыночной обратной связи. |
| LAB-05 | Пара greedy vs Spector objective; paired seeds, workload/OD hashes, статистика, stress arms. Не выдавать за сравнение marketplace policies. |
| LAB-06 | `CommercialPlan` / `HorizonLedger` / `CommercialPolicy`: фактические в модели завершения, клиппинг к горизонту, пустой пробег, валовая цена/модельный вклад. Нет полной модели вознаграждения конкретного водителя, распределения стимулов, net/online-hour. |
| CORE-05 | `spector_dispatch::evaluate_batch`, capacity-aware queue/assignment adapter. Матрицы и кандидаты parity fixtures; оценка полного live commit отдельно. |
| CORE-06 | `spector-demand/src/positioning.rs`: `PositioningPolicy`, `forecast`, `snapshot`, coverage, protected zones, economics, advisory positioning. Реальные агрегаты должны быть переданы через согласованный in-memory/time adapter, без online production DB; нельзя выдавать advisory за фактическое перемещение. |
| CORE-07 | `spector_pricing::calculate`, `issue`, `price_scenario`, v2 scope/snap checks, tariff/version/terms, statement, settlement observation. Цены рассчитываются единым ядром в halala. Нет автономного surge/персонализированных цен. V2 требует доказательства маршрута и области; legacy matrix simulator explicitly rejects v2 terms. Не обходить запрет. |
| Marketplace Intelligence Engine | Новая ветка Core должна реализовать versioned market-decision contract, ограничения цены, бонусов, категорий, сигналов, risk/recovery, объяснение, dry-run. В восстановленных архивах её реализации нет; не имитируем её в Lab. |

В ранее выполненном LAB-06 на стандартном синтетическом сценарии Riyadh/RUH static workload были 358 завершений в обеих стратегиях (из 816 возможностей, 40 машин), модельный вклад 758,43 SAR при условных расходах. В отдельном controlled-contention fixture были отрицательные и положительные парные дельты. Это **не** показатели действующего таксопарка и не доказательство marketplace эффекта.

## 2. Архитектура, ownership и границы

```
Saudi Synthetic Scenario + common exogenous event tape (Lab)
                        ↓ simulation clock
         Market state + passenger/driver agents (Lab)
                        ↓
       Core contracts: demand / marketplace decision / pricing
           / dispatch / fleet / airport / trip lifecycle
                        ↑                     ↓
         Maps: pinned graph/ETA/pickup     policy decision
                        ↓
            Apply valid simulated actions (Lab)
                        ↓
       Ledger → snapshots → paired evidence → web/replay
```

- **Core/Marketplace** — прогнозы, matching/dispatch, тарифы/проверка quote, правила принятия рыночных решений, incentive allocation, rebalancing, fleet eligibility и trip lifecycle. Единственная бизнес-логика принятия решений принадлежит Core. Режим Lab использует тот же Rust code path на виртуальных входах. Core предоставляет официальный versioned adapter, а не дублирующие REST вызовы в цикле каждого агента.
- **Maps** — граф, дорожные времена, traffic, pickup/access evidence, карты и аэропортовые ограничения. Lab не считает альтернативную маршрутную логику и не указывает официальные access rules без доказательств.
- **Lab** — виртуальные часы, сценарии, seeded stochastic agent response, очередь событий, имитация выполнения безопасных действий, учёт, reference comparators, статистика, evidence, web. Поведенческий отклик — явная гипотеза, не алгоритм Spector и не его независимая валидация. Модельные решения водителей и пассажиров не заменяют реальные регулируемые обязанности оператора.
- Существующее расположение: `crates/spector-simulation/`, `crates/spector-lab/` (отдельный jobs/registry/API), `spector-mobility-lab/`, `docs/mobility-lab/`, `examples/simulation/`. Новые simulation modules внутри текущего crate, без нового движка или отдельного backend. Не создавать лишние сервисы, платные платформы, дублирующие pricing/dispatch crates и сторонние live API. Не менять прежние отчёты: новый market report_kind/schema только для новых запусков.
- Rust для расчётов; повторно используем уже доступные serde, sha2, rand/rand_chacha, Tokio/Axum, SQLx. Event queue с устойчивым порядком и fixed-point арифметикой; ограниченный parallelism после профилирования. JavaScript лишь показывает подтверждённые результаты, не вычисляет цены и не выбирает машины.
- Lab state в изолированном sandbox, без production keys, PSP, реальных driver/passenger ID, writes в production. Никакой автоматической смены sandbox → production. Разрешённые partner inputs — агрегированные, с отдельной авторизацией и privacy policy. На личном Mac только публичные карты и синтетические данные.

## 3. Модель рынка и временные причинные связи

Оперативная сетка: зоны (ID Maps/явно assumed), классы сервиса (из Core; доступные альтернативы), каналы app/street/airport. Агенты: пассажирская возможность поездки (stable opportunity_id), водитель, машина, очередь, предложение, незавершённое обязательство; distinguish opportunity, запрос котировки, принятый заказ, выполненная поездка. Время — виртуальное UTC ms, календарь и локальные часы Asia/Riyadh, порядок (tick, event priority, stable ID), watermark и deterministic tie-break.

### Спрос и пассажир

1. Exogenous schedule: базовая матрица OD × категория × канал × интервал, latent opportunities до показа цены. Варианты часа/района, всплески, закрытия, погода/дорожные условия только как обозначенный scenario input. Не генерировать реальную статистику из вымысла.
2. Passenger profiles (synthetic): budget/WTP, urgency/patience, class preference, willingness to switch/leave. Цена — реальная котировка Core с полным breakdown, доступность/ETA — Maps + Core, не прогноз будущих результатов. Вне доступной категории — отказ или альтернативная категория, одна покупка на opportunity. Сравнение с outside option, а не обязательный заказ. Стабильные независимые draw domains (eligibility, choice, patience, cancellation). Как первая гипотеза — bounded monotone piecewise probability curves (согласовать calibration); переходы между классами нормализованы, не считают same demand дважды. Более сложный discrete choice только после проверки чувствительности.
3. Различать отказ от цены/ETA до запроса, отказ от предложения, отмену после принятия, no-supply/no-route, pickup failure, no-show, completion, active-at-horizon. Повтор через лимитированный retry в той же opportunity; expired quote требует новой котировки. Не путать cancellation с lost demand. Подтверждённая цена immutable; отмена/штраф согласно Core, не по произвольной формуле.
4. Сезонные параметры кластерами, не отдельными выдуманными индивидуальными предпочтениями; low/base/high elasticity, sensitivity и adverse scenarios. Ни одна гипотеза не подбирается на тех же seed, по которым заявляем эффект.

### Водитель, флот, перемещения

- Пул водительских профилей (категория/skill/shift window, затраты, target net/hour, propensity to enter/leave/accept/reposition, cooldown, максимальная длительность смены, planned breaks); машины и водители уникально связаны при активной смене. Сначала shift start/end и расписание = exogenous eligibility; затем endogenous выбор между разрешёнными слотами по сглаженному ожидаемому net/hour, bonus, idle time, pickup/empty km и усталости/ограничениям. Реакция с лагом и hysteresis; ни мгновенного спавна, ни бесконечной смены.
- Состояния off-shift → online idle → offering → pickup → occupied; relocation, break, airport queue, unavailable, draining (finish trip before shift exit). Не teleport: выезд из исходной зоны по real/assumed route, до прибытия машина не доступна в обеих зонах; отнести время, пробег, расход, bonus к одному водителю. Завершение/отмена корректно освобождают lease. Core fleet/dispatch eligibility не обходить.
- Оценка ожидаемой прибыли — через approved incentives и наблюдаемую историю до tick, не через будущую фактическую прибыль данной ветки. Считать earned/accrued driver share, бонусы, driver-borne vehicle/energy/time-independent costs, tolls только если input подтверждён, lease/fixed costs распределены по объявленному основанию. Для каждого driver отдельно online/available/engaged seconds. Driver net/online-hour = net after allocated driver-borne costs / actual online time, null при нулевом знаменателе. Дополнительно aggregate ratio и медиана/p10/p90 индивидуальных net/hour, не считать supplier contribution зарплатой водителя. Раздельная экономика supplier/operator и платформы.
- Positioning: production-independent adapter Core forecast, deficit/constraints/advice; Lab учитывает согласие водителя, дорожный путь, cooldown, staging, arrival и расходы. Ограничение relocation churn, reserve/queue fairness. Компенсация relocation/простой — только объявленные условия.
- Street hail: ближайшая/разрешённая уличная заявка согласно Core, без app surge, если не разрешено контрактом. Airport FIFO/priority/eligibility: стойки, зоны staging и arrivals, очередь по stable arrival order, service classes, удержание и выход из очереди; не teleport. Для app и street один общий автомобильный пул; таксометр/фиксированный тариф моделируется по утверждённым/синтетическим правилам без ложного meter evidence.

### Рыночный цикл и восстановление

В момент t: завершения/arrivals/shift changes и истёкшие предложения → наблюдаемое состояние до новых решений → карта/ETA + Core demand snapshot → Core Marketplace decision → проверка Core pricing/constraints → quote/offer/dispatch → ответ агентов → scheduled travel/shift actions → ledger → t+1. Порядок фаз, lag, quote TTL, history windows версионируются; если tie, сначала освобождение автомобиля, затем новая допустимая заявка. Контроллер не видит будущих opportunities/шоков. core outputs и действительные действия отдельно; no-op/error/missing input → safe fallback согласно Core, с reason code.

Три независимых lever: price adjustment, incentive budget/targeting only by zone/class/window (не по персональной чувствительности/признакам), repositioning. Hysteresis, cooldown, caps, allowed service channels, minimum dwell, cost ceiling, approval scope, stale/insufficient evidence, protected zones, fallback fixed/no advice, kill switch. Динамический фактор меняется только на новые разрешённые quote. Реальная KSA eligibility/caps/approval согласуются оператором отдельно; не утверждать юридическое соответствие. Отслеживать overshoot, volatility, served demand drop, availability shift, expenditure, time-to-recovery и persistence. Никакого обещания, что рынок всегда возвращается к балансу: если не восстановился до horizon, right-censored/not-recovered.

## 4. Воспроизводимая программа экспериментов

Три **основных** arm, одна и та же версия Core dispatch, Maps/ETA, lifecycle, quote/tax/ledger, классы/ограничения, baseline tariff, начальный fleet/driver profiles, exogenous opportunity tape, event shocks, policy-independent random draws, time horizon:

| Arm | Что разрешено менять |
|---|---|
| STATIC | Neutral approved factor, NO dynamic bonuses/advice; заранее оговорённые baseline incentives/shift schedule одинаковы для всех. |
| RULE | Простая публично заданная rule policy (например deficit band, bounded step factor, cooldown, hysteresis и cap, одинаковые gates); правило baseline объявлено до прогонов и передаёт feedback в **тот же Core pricing contract**; не рассчитывает собственную цену. Если автоизменение не разрешено Core, arm блокируется, а не подделывает тариф. |
| SPECTOR | Реальный versioned Marketplace policy в Core: совместная ограниченная ценовая/bonus/positioning стратегия с тем же контрактом. Запуск только при доступном контракте, пройденных parity fixtures и сохранённом доказательстве вызова/решения. Не переименовывать существующий dispatch optimizer в Marketplace. |

RULE против STATIC isolates demand imbalance pricing; SPECTOR против обоих отражает совместную стратегию. Отдельные pre-registered ablations: same dispatcher with/without each lever; greedy vs Core dispatch отдельно; нулевой спрос/нулевой online supply; no-price-response/no-driver-response как негативный контроль; одинаковые бюджеты для сравниваемых arms при соответствующем lever comparison. Эксперимент не доказывает причинного эффекта в действующей экономике; causal interpretation only inside declared simulation.

### Common Random Numbers
Фиксируем manifest: schema, scenario/map/tariff/driver/rider/calibration versions+hashes, Core build/git SHA, policy versions, seeds, tape hash, costs, bounds, virtual clock, declared metrics, budget and stop criteria. Stable stateless draws keyed by (seed, domain, opportunity/driver ID, attempt, time index), не потреблять единый RNG при ветвлении. Независимые seeds (по умолчанию 5 для smoke, ≥20 для финальной оценки, число/power обосновать по variance/pilot; не заменять невыгодные seed). Шоки одинаковы; **фактически принятый спрос, available fleet, trajectories и цены вправе разойтись**; одинаковыми должны быть exogenous opportunities и исходные случайные условия, а не outcomes. Compute one run per arm per seed on fresh state; независимые сбросы; invariants and data classification. Отчёт хранит парные дельты, mean/median, percentile, CI с declared method (paired seed-level bootstrap/t при достаточных assumptions; не treat каждый trip независимым seed); sample size, missing/failed, ties, worst-case, robust sensitivity, negative cases. Повтор на той же сборке/seed идентичен без wallclock timing fields; hash отчёта. Время/CPU benchmark отдельный nondeterministic receipt.

### KPI словарь (версия, формулы, единицы, null)

| KPI | Определение / обязательные разрезы |
|---|---|
| Fulfillment | completed / exogenous eligible opportunities и completed / submitted unique requests отдельно; numerator distinct opportunities; p50/p95 pickup wait among boarded, time request→board; show no-service wait (censored) separately. |
| Cancellation | pre-quote drop/refused (price/ETA), post-request cancel/unique requests, driver rejects/offers, no supply/eligible, abandoned airport queue, active at horizon. Не скрывать compositional changes. |
| Wait/service | wait quantiles, SLA/eligible requests, queue wait p50/p95 and served, fairness by zone/class/channel/hour. |
| Empty movement | actual modeled empty pickup+relocation+return; total km; empty/total, empty km/completed (null if 0 completed). No double count. |
| Rider price | gross quoted distribution and paid-model gross of completed journeys; p50/p95/SAR, same OD/class/time matched basket and affordability conversion, differentiate changing trip mix. VAT not revenue. |
| Driver earnings | earned net halala / online-hour, distribution by driver; driver bonus and driver-borne costs separately; fleet operator allocation not equivalent. Also wait, hours, risk/volatility. |
| Operator | actual modelled net revenue minus driver payouts/bonuses (if included in allocation not subtract twice), fleet/platform/remuneration costs with documented payer; split platform/supplier contribution plus combined; margin ratio only positive revenue; total and per opportunity/completed; gross bookings not profit. |
| Equilibrium | per zone/class queue, requests/supply ratio or unavailable when supply=0, served arrivals vs capacity, time-to-recover after shock (N consecutive intervals within preregistered thresholds), overshoot, price volatility, driver churn, incentives spend, cross-zone externalities. Not recovered = null + censored duration. |
| Guardrails | max price vs configured cap, protected-class/airport exclusions, valid quotes, TTL, lease/eligibility, incentive budget, missing data/fallback, policy decisions accepted/rejected, accounting identities, run resource envelope. |

All money in integer halala; fractions use safe fixed-point denominators with explicit undefined, no rounding early, LAB-06 ledger reused/extended with payer and bonuses. Unit costs/supply curves calibrated only from permitted aggregate evidence; synthetic range label visible in every view and export. Include passenger/driver/operator trade-off table, Pareto fronts and constraints, no single cherry-picked uplift.

## 5. Saudi Arabia: scenario catalogue and acceptance cases

Each dataset signed/hashed, Saudi timezone, named region; versioned demand/OD, classes, shock and channel proportions. All event magnitudes and behavior coefficients are synthetic until operator-validated. No unauthorized data, claims of actual Hajj volumes, official zone boundaries, airline movement, legal prices or licensed access.

- **Riyadh city**: morning/evening commute, office/residential imbalance, event egress, change in wait/price, driver entry lag, relocation and spillover to adjacent zones. Low/normal/high demand and sensitivity.
- **RUH airport**: synthetic arrival waves, restricted staging/terminal groups, queue replenishment, app and street/airport shared fleet, curb capacity, fairness and safe fallback. Only verified Maps artifact locations; assumed scenarios labeled separately.
- **Jeddah–Makkah/JED; Makkah/Madinah/MED**: corridor outbound/return and empty-return cost, simulated Ramadan/Umrah/Hajj loads with operator-approved modeling constraints someday, staged pickup and eligibility; no actual restrictions/flows fabricated.
- **Dammam/Khobar/DMM**: commute and inter-zone class competition; regional map availability as separate gate. Do not claim coverage from Riyadh graph.
- **Shock and recovery**: event-peak impulse, traffic delay/route closure, driver supply drop/shift-end, elevated cancellation, budget exhaustion, stale data, unavailable Core policy, missing/unauthorized route. Test recovery thresholds and right-censoring. Unknown data does not imply zero demand or free supply.
- **Scale**: replay same small manifest for deterministic gates; then larger logical opportunities 1k/10k/100k/1m at supported resolution. Separately load-test HTTP concurrency; never market logical simulations as simultaneous users.

## 6. Roadmap, work packages and acceptance gates

| Block | Outcome and pass gate |
|---|---|
| LAB-01 Foundation | Retain jobs, config, persistence, progress/cancel/recovery. Regression and existing endpoint compatibility. |
| LAB-02 Saudi Scenario | Retain presets/manifest and assumed data. Extend versioned zone/class/channel latent opportunity tape in M01–02. |
| LAB-03 Digital Twin | Retain existing hybrid lifecycle/FIFO. Preserve historical report semantics; expand detailed agent lifecycle in M03. |
| LAB-04 Spatial & Traffic | Retain pinned artifacts and assumed fallback labels; per-ride snap/access/ETA option for Core v2, no automatic fallback. |
| LAB-05 Comparison | Retain real paired dispatch comparisons; separate marketplace arms, do not relabel. |
| LAB-06 Commercial | Retain horizon ledger, integer halala, cost sensitivity and old reports. Extend payer-aware ledger in M03–M05. |
| **LAB-M01 — Marketplace Contracts, Experiment Protocol & Baseline Ablation** | Freeze a versioned experiment design and capability map, exact overlay merges, deterministic two-factor pricing baseline ablation via current Core calculator and twin. Prototype isolated CLI includes static and fixed-factor results only, SPECTOR Marketplace status blocked. Full gate: Core/Maps/Lab versions, no duplicate pricing; parity tests on existing contract, deterministic replay and conservation. Coordinate with Core on final schemas before wiring endpoints. |
| **LAB-M02 — Dynamic Demand & Passenger Choice** | Scenario tape ID, zone/class/time/channel, rider choice curves and exit/switch/retry, price/ETA quote and expiry, bounded cancellation. Same exogenous tape across arms, no duplicate opportunities, monotone conditional test, fixed-price/no-elasticity negative controls, reproducible seed, no future leakage, validation across assumptions. Wire into synthetic world, not Core pricing. |
| **LAB-M03 — Adaptive Driver Supply & Fleet Economics** | Shift entry/exit, break/drain, time-dependent driver response, online earnings, payer-specific cost & bonus ledger and permissions, airport queue, street, class eligibility and geographic moves. Invariants exclusive driver/session/vehicle, no double count, gross=net+tax, supplier+platform=net, incentive conservation, denominators/active-at-horizon, recovery/cancel. |
| **LAB-M04 — Closed-Loop Marketplace & Spatial Rebalancing** | Real Core Marketplace adapter for new quote decision, Core positioning and dispatch + Maps route eligibility; effective-time control, async virtual travel, constraints and lag, scarce supply shock/recovery. RULE and SPECTOR gated by versioned Core policy. Distinct decision vs execution, no hidden fallback, atomic market snapshot; no oscillation under balanced fixture requiring no-op, bounded shock response and right-censored recovery. Full parity of adapter contract against Core, no unsupported v2 quote, tests of stale, protected, cap, budget, queue, absent policy. |
| **LAB-M05 — Saudi Marketplace Comparative Experiments** | Preregister at least STATIC/RULE/SPECTOR, identical exogenous tapes, multiple seeds, driver/rider/operator KPI distributions, ablations, uncertainty, all Saudi presets with correct provenance, nonpositive results retained. Run all three only if Core available, otherwise report precisely blocked cases; evaluate Arabic/English reports and pricing/earnings/cancellation endpoints, no invented values. |
| LAB-07 Scale, Reliability & Stress | Expanded cost: candidates/driver events, state snapshots, queued jobs/traces; 1k/10k/100k/1m opportunities as resource permits. Actual Intel 8GB Mac measurements (RSS, swap, CPU, wall time, warm/cold, abort/restart, checkpoints; safe resource profile) and separately HTTP. Publish actual verified maximum for each resolution, no OOM claim beyond tested input. |
| LAB-08 Web Experience & Saudi Digital Twin | Original EN/AR RTL command center, zone × category heatmaps and timeline, supply online/idle/occupied, demand vs fulfilled, price/bonus/relocation overlays, three-arm compare, rider/driver/operator economics, queue view, filters and drilldown; small aggregated snapshots and map from Maps, no millions DOM objects. Each functional screen backed by real run/replay; accessible responsive and visual browser checks. Endogenous dynamics labeled synthetic. |
| LAB-09 Evidence & Reproducibility | Immutable run manifests, hash of event tape, per-seed receipts, differences/CI, decisions/reasons/constraints, scenario/data versions, CSV/JSON/print PDF report (AR/EN), nulls/missing failures, methodology and reproducibility command; separate real resource results. |
| LAB-10 Enterprise Sandbox & Access | Private scoped runs, authenticated roles, quotas, audit, tenant separation, safe resource limits, static guest replay; no production access/real orders/payments. Load/security negative tests; controlled public cache. |
| LAB-11 Executive & Investor Demo | Guided scenario gallery: visible city shock, response of three policies, outcome + trade-offs, driver/rider/operator impact. Honest evidence and assumptions; precomputed replay available without Mac. Technical handoff and partner pilot acceptance template, not sales claim of measured operator profit. |
| LAB-12 Integration & Commercial Release | Exact merged Core/Maps/Market/Lab source, locked Rust builds/lint/tests, browser and physical Intel Mac + Cloudflare tests, security, deployment/rollback/runbook, versioned pilot qualification gates. Release demo only after all relevant gates; production and license/real pilots independently agreed. |

## 7. Contract to agree with the Marketplace Core branch

Conceptual payloads (not assertions that endpoints already exist; final types owned jointly with Core, no Lab copy of decision structs):

- MarketSnapshot(version, scenario/data IDs, virtual timestamp, as_of, zone/class/channel, observed demand count including non-served, queue lengths/ages, eligible/supply/shift state, predicted demand & quality, price caps+approved tariff refs/quote validity, traffic/map/airport/access version, driver expected costs and incentive budget, protected policy). Inputs limited to available history as_of; no identity/person-level pricing.
- MarketDecision(version, policy/build ref, input hash, effective_from/expires_at, action IDs, zone/class/channel keyed requested factor or no-price-change, incentive envelope+eligibility, positioning advice with target and approval, safe/no-op reason, guardrail+budget receipts, confidence/coverage). Response is not fare/earnings, no hidden settlement. Core validates effective scope, protected state, quote eligibility and price limits and calculates actual quote; Lab checks mode and applies only simulated allowed actions. Deterministic dry-run pure/in-memory adapter, no network/DB in event loop. Stale/missing/unsupported typed errors; do not silently use greedy/fixed under SPECTOR label.
- Core pricing adapter for v2 needs actual requested/snapped endpoints, route ETA and trust, class/market/time and configured terms; v1 legacy assumption remains separate. Do not downgrade. Dispatch uses same candidate/feasible matcher; state transitions through shared rules or parity-checked simulation adapter. Forecast consumes permitted synthetic history, coverage not automatically full. Validation fixtures shared between Core and Lab; replay exact same snapshot yields same decision/report. Gate for marketplace policy version before three-arm experiment.
- Immutable synthetic tariff snapshot per factor/time; no changes to accepted trip. Separate operator-approved rates/caps/tax treatment/settlement from model inputs. New Marketplace tariff behavior must be explicitly versioned in Core, not by altering a validated immutable policy under same ID/version.

## 8. Deployment, resources and evidence

Existing hybrid strategy remains: static public replay via Cloudflare, private Lab job execution / local dedicated PostgreSQL on Mac, protected Tunnel/HTTPS; no mandatory VPS, Containers or Supabase. Free quota/Access configuration must be checked separately before deployment; static cache only immutable data. 8 GB device: initial one heavy job, streaming bounded state/events, bounded admission with configurable maximum zones/classes/agents/ticks/seeds/arms/queue+trace, stop check and persistent checkpoint/terminal reason. Avoid retaining per-agent trace for 1m opportunities; summary+bounded deterministic sample; separate high fidelity from coarse aggregate, do not report identical semantics. Target 1m only when measured; degrade with explicit limit instead of approximation unmarked. Memory and time target to set based on actual baseline, not promise. A public user cannot launch unbounded jobs. Compute and storage private loopback, no public DB. Read-only report export independently of Mac availability.

Data provenance levels: assumed/synthetic model, pinned-map synthetic, independently verified actual instrumented resource benchmark, authorized partner replay/pilot. A pinned road graph does not turn synthetic demand or driver earnings into operational statistics. Never combine distinct provenance without label. Report real seed and hashes, full costs/constraints, failure/no-effect, honest uncertainty. Commercial performance claims require authorized measured operator experiment; obtain contractual/legal and data access separately.

## 9. Delivery and integration safety

New cumulative M01 foundation overlay keeps LAB-01–06. Source audit identified collision in `spector-simulation/src/model.rs`: CORE-07 v2 tariff guard + LAB-06 ledger must both survive. Three Core/Maps shared files also overlap; apply only reviewed exact compatible hashes or manual three-way reconciliation. Lockfile must retain MAPS-06 and Lab entry. ZIP is root-relative, no auto-deployment. Source-only work requires `cargo check/test --locked` on exact combined tree, test new example and UI; no claimed execution until actually run. Release evidence identifies exact upstream archive hashes and whether verification ran. Follow separate Core/Maps updates and never blindly apply stale overlays after newer revisions.

First lab step: ship experiment protocol, isolated **static-vs-fixed-factor ablation** with two existing dispatch policies and identical workload seeds (not the full three-way experiment), explicitly block intelligent arm. In current environment Rust compilation/execution may need the user's CI/toolchain; record actual tests rather than invented economics. Deliver a complete full loop in M02–M05, then validate scale and presentation in LAB-07–12.

### Acceptance decision
Do not market Spector Marketplace Intelligence as complete until all M01–M05 gates and LAB-12 integration pass. Require separate commercial/operator pilot authorization for actual operational claims. The goal is demonstrate meaningful, reproducible positive outcomes where they occur, while also disclosing costs, fairness trade-offs and results where the strategy is neutral or worse.
